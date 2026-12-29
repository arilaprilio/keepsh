use std::{
    io::{ErrorKind, Write},
    thread,
    time::{Duration, Instant},
};

use gtk4::gdk::{Key, ModifierType};
use log::debug;

use crate::{
    helpers::TmuxError,
    keyboard::{gtk_key_to_tmux, Direction, KeyboardAction},
    ssh::{encode_tmux_hex_chunks, escape_tmux_double_quoted},
    tmux_api::TmuxCommand,
};

use super::TmuxAPI;

const WRITE_RETRY_TIMEOUT: Duration = Duration::from_secs(3);

fn write_all_nonblocking(stream: &mut dyn Write, mut data: &[u8]) -> Result<(), TmuxError> {
    let deadline = Instant::now() + WRITE_RETRY_TIMEOUT;
    while !data.is_empty() {
        match stream.write(data) {
            Ok(0) => {
                return Err(TmuxError::SshClosed);
            }
            Ok(n) => {
                data = &data[n..];
            }
            Err(err)
                if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::Interrupted =>
            {
                if Instant::now() >= deadline {
                    return Err(TmuxError::WriteFailed(
                        "timed out waiting to write to tmux".into(),
                    ));
                }
                thread::sleep(Duration::from_millis(2));
            }
            Err(err) => {
                return Err(TmuxError::WriteFailed(err.to_string()));
            }
        }
    }
    Ok(())
}

/// Builds the tmux control-mode `new-window` command for creating a new persistent tab.
/// Avoids `-t %pane` because tmux `new-window` rejects pane targets; `#{pane_current_path}`
/// resolves automatically from the active pane in the current session.
pub fn build_new_remote_tab_command(
    inherit_cwd: bool,
    fallback_startup_dir: Option<&str>,
) -> String {
    let cwd_arg = if inherit_cwd {
        String::from(" -c \"#{pane_current_path}\"")
    } else if let Some(dir) = fallback_startup_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        format!(" -c \"{}\"", escape_tmux_double_quoted(dir))
    } else {
        String::new()
    };

    format!(
        "new-window{} -P -F \"#{{window_id}} #{{window_layout}} #{{window_visible_layout}} #{{window_flags}} #{{window_name}}\"",
        cwd_arg
    )
}

impl TmuxAPI {
    #[inline]
    pub(crate) fn send_event(&self, event: TmuxCommand, cmd: &str) -> Result<(), TmuxError> {
        self.command_queue
            .send_blocking(event)
            .map_err(|_| TmuxError::EventChannelClosed)?;

        debug!("Sending tmux command: {}", cmd);
        let mut stdin_stream = self.stdin_stream.borrow_mut();
        write_all_nonblocking(&mut **stdin_stream, cmd.as_bytes())?;
        write_all_nonblocking(&mut **stdin_stream, b"\n")?;
        let _ = stdin_stream.flush();

        Ok(())
    }

    pub fn get_initial_layout(&self) -> Result<(), TmuxError> {
        let cmd = "list-windows -F \"#{window_id} #{window_layout} #{window_visible_layout} #{window_flags} #{window_name}\"";
        self.send_event(TmuxCommand::InitialLayout, cmd)
    }

    pub fn sync_windows(&self) -> Result<(), TmuxError> {
        let cmd = "list-windows -F \"#{window_id} #{window_layout} #{window_visible_layout} #{window_flags} #{window_name}\"";
        self.send_event(TmuxCommand::SyncWindows, cmd)
    }

    pub fn get_initial_output(&self, pane_id: u32) -> Result<(), TmuxError> {
        let event = TmuxCommand::InitialOutput(pane_id);
        let cmd = format!("capture-pane -J -p -t %{} -eC -S - -E -", pane_id);
        self.send_event(event, &cmd)
    }

    pub fn change_size(&self, cols: i32, rows: i32) -> Result<(), TmuxError> {
        if cols <= 0 || rows <= 0 {
            return Ok(());
        }
        if self.window_size.get() == (cols, rows) {
            return Ok(());
        }
        self.window_size.replace((cols, rows));

        let event = TmuxCommand::ChangeSize(cols, rows);
        let cmd = format!("refresh-client -C {},{}", cols, rows);
        self.send_event(event, &cmd)
    }

    pub fn send_keypress(
        &self,
        pane_id: u32,
        keycode: u32,
        keyval: Key,
        state: ModifierType,
    ) -> Result<(), TmuxError> {
        let mut cmd = format!("send-keys -t %{} -H", pane_id);
        if !gtk_key_to_tmux(&mut cmd, keycode, keyval, state) {
            return Ok(());
        }
        self.send_event(TmuxCommand::Keypress, &cmd)
    }

    /// Sends clipboard text safely using `send-keys -H` hex chunks, preventing tmux command injection.
    pub fn send_quoted_text(
        &self,
        pane_id: u32,
        text: &str,
        bracketed_paste: bool,
    ) -> Result<(), TmuxError> {
        if text.is_empty() {
            return Ok(());
        }
        // Normalize CRLF/LF to CR for terminal paste semantics.
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        let mut payload = Vec::with_capacity(normalized.len() + 16);
        if bracketed_paste {
            payload.extend_from_slice(b"\x1b[200~");
        }
        payload.extend_from_slice(normalized.as_bytes());
        if bracketed_paste {
            payload.extend_from_slice(b"\x1b[201~");
        }

        for chunk in encode_tmux_hex_chunks(&payload, 128) {
            let cmd = format!("send-keys -t %{} -H {}", pane_id, chunk);
            self.send_event(TmuxCommand::ClipboardPaste, &cmd)?;
        }
        Ok(())
    }

    pub fn new_remote_tab(
        &self,
        inherit_cwd: bool,
        fallback_startup_dir: Option<&str>,
    ) -> Result<(), TmuxError> {
        let cmd = build_new_remote_tab_command(inherit_cwd, fallback_startup_dir);
        self.send_event(TmuxCommand::TabNew, &cmd)
    }

    /// Creates an empty shell window with a preserved tab title (never replays shell commands).
    pub fn create_named_tab(&self, name: &str, startup_dir: Option<&str>) -> Result<(), TmuxError> {
        let escaped_name = escape_tmux_double_quoted(name);
        let dir_arg = startup_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|d| format!(" -c \"{}\"", escape_tmux_double_quoted(d)))
            .unwrap_or_default();

        let cmd = format!(
            "new-window -n \"{}\"{} -P -F \"#{{window_id}} #{{window_layout}} #{{window_visible_layout}} #{{window_flags}} #{{window_name}}\"",
            escaped_name, dir_arg
        );
        self.send_event(TmuxCommand::TabNew, &cmd)
    }

    pub fn close_tab_by_id(&self, tab_id: u32) -> Result<(), TmuxError> {
        let cmd = format!("kill-window -t @{}", tab_id);
        self.send_event(TmuxCommand::TabClose, &cmd)
    }

    pub fn detach_client(&self) -> Result<(), TmuxError> {
        self.send_event(TmuxCommand::Detach, "detach-client")
    }

    pub fn kill_current_session(&self) -> Result<(), TmuxError> {
        let cmd = format!(
            "kill-session -t \"{}\"",
            escape_tmux_double_quoted(&self.session_name)
        );
        self.send_event(TmuxCommand::KillSession, &cmd)
    }

    pub fn send_keybinding(
        &self,
        action: KeyboardAction,
        pane_id: u32,
        inherit_cwd: bool,
        startup_dir: Option<&str>,
    ) -> Result<(), TmuxError> {
        match action {
            KeyboardAction::PaneSplit(horizontal) => {
                let cwd = if inherit_cwd {
                    " -c \"#{pane_current_path}\""
                } else {
                    ""
                };
                let cmd = format!(
                    "split-window {} -t %{}{}",
                    if horizontal { "-v" } else { "-h" },
                    pane_id,
                    cwd,
                );
                self.send_event(TmuxCommand::PaneSplit(horizontal), &cmd)
            }
            KeyboardAction::PaneClose => {
                let cmd = format!("kill-pane -t %{}", pane_id);
                self.send_event(TmuxCommand::PaneClose(pane_id), &cmd)
            }
            KeyboardAction::TabNew => self.new_remote_tab(inherit_cwd, startup_dir),
            KeyboardAction::TabClose => self.send_event(TmuxCommand::TabClose, "kill-window"),
            KeyboardAction::MoveFocus(direction) => {
                let flag = match direction {
                    Direction::Down => "-D",
                    Direction::Left => "-L",
                    Direction::Right => "-R",
                    Direction::Up => "-U",
                };
                let cmd = format!("select-pane -t %{} {}", pane_id, flag);
                self.send_event(TmuxCommand::PaneMoveFocus(direction), &cmd)
            }
            KeyboardAction::ToggleZoom => {
                let cmd = format!("resize-pane -Z -t %{}", pane_id);
                self.send_event(TmuxCommand::PaneZoom(pane_id), &cmd)
            }
            KeyboardAction::OpenEditorCwd => {
                let cmd = format!(
                    "list-panes -t %{} -F \"path: #{{pane_id}} #{{pane_current_path}}\"",
                    pane_id
                );
                self.send_event(TmuxCommand::PaneCurrentPath(pane_id), &cmd)
            }
            KeyboardAction::ClearScrollback => {
                let cmd = format!("clear-history -t %{}", pane_id);
                self.send_event(TmuxCommand::ClearScrollback(pane_id), &cmd)
            }
            _ => Ok(()),
        }
    }

    pub fn select_tab(&self, tab_id: u32) -> Result<(), TmuxError> {
        let cmd = format!("select-window -t @{}", tab_id);
        self.send_event(TmuxCommand::TabSelect(tab_id), &cmd)
    }

    pub fn select_terminal(&self, term_id: u32) -> Result<(), TmuxError> {
        let cmd = format!("select-pane -t %{}", term_id);
        self.send_event(TmuxCommand::PaneSelect(term_id), &cmd)
    }

    pub fn update_resize_future(&self, new: bool) -> bool {
        self.resize_future.replace(new)
    }

    pub fn rename_tab(&self, tab_id: u32, name: &str) -> Result<(), TmuxError> {
        let safe = escape_tmux_double_quoted(name);
        if safe.is_empty() {
            return Ok(());
        }
        let cmd = format!("rename-window -t @{} -- \"{}\"", tab_id, safe);
        self.send_event(TmuxCommand::TabRename(tab_id), &cmd)
    }

    pub fn resize_pane(
        &self,
        term_id: u32,
        direction: Direction,
        amount: u32,
    ) -> Result<(), TmuxError> {
        if amount == 0 {
            return Ok(());
        }
        let dir = match direction {
            Direction::Down => "D",
            Direction::Left => "L",
            Direction::Up => "U",
            Direction::Right => "R",
        };
        let cmd = format!("resize-pane -{} -t %{} {}", dir, term_id, amount);
        self.send_event(TmuxCommand::PaneResize(term_id), &cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_remote_tab_command_never_passes_pane_target() {
        let cmd_inherit = build_new_remote_tab_command(true, None);
        assert!(cmd_inherit.starts_with("new-window "));
        assert!(cmd_inherit.contains("-c \"#{pane_current_path}\""));
        assert!(!cmd_inherit.contains(" -t %"));

        let cmd_dir = build_new_remote_tab_command(false, Some("/srv/app"));
        assert!(cmd_dir.contains("-c \"/srv/app\""));
        assert!(!cmd_dir.contains(" -t %"));

        let cmd_default = build_new_remote_tab_command(false, None);
        assert!(cmd_default.starts_with("new-window -P -F "));
    }
}
