use std::cell::{Cell, RefCell};
use std::io::{ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use enumflags2::{bitflags, BitFlags};
use glib::JoinHandle;
use gtk4::gio::spawn_blocking;
use gtk4::Orientation;
use log::{debug, warn};
use ssh2::{DisconnectCode, Session};
use vmap::io::{Ring, SeqWrite};

use crate::helpers::{IvyError, TmuxError};
use crate::keyboard::Direction;
use crate::profiles::TMUX_SOCKET_NAME;
use crate::ssh::{posix_single_quote, validate_tmux_identifier, SSHData, SSH_TOKEN};
use crate::tmux_widgets::IvyTmuxWindow;

pub mod parse_layout;
pub mod receive;
mod send;

pub use send::build_new_remote_tab_command;

use receive::tmux_parse_data;

pub struct TmuxAPI {
    pub(crate) session_name: String,
    ssh_session: Option<Session>,
    pub(crate) stdin_stream: RefCell<Box<dyn Write>>,
    pub(crate) command_queue: Sender<TmuxCommand>,
    pub(crate) window_size: Cell<(i32, i32)>,
    pub(crate) resize_future: Cell<bool>,
    receive_future: JoinHandle<()>,
    stop_flag: Arc<AtomicBool>,
}

impl Drop for TmuxAPI {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.receive_future.abort();
        if let Some(ssh_session) = &self.ssh_session {
            if let Err(err) =
                ssh_session.disconnect(Some(DisconnectCode::ByApplication), "Keepsh detached", None)
            {
                debug!("SSH disconnect during drop: {}", err);
            }
        }
    }
}

#[derive(Debug)]
pub struct LayoutSync {
    pub tab_id: u32,
    pub layout: Vec<TmuxPane>,
    pub visible_layout: Vec<TmuxPane>,
    pub flags: BitFlags<LayoutFlags>,
    pub name: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug)]
pub enum TmuxCommand {
    Init,
    Ignored,
    InitialLayout,
    SyncWindows,
    Keypress,
    TabNew,
    TabClose,
    TabSelect(u32),
    TabRename(u32),
    PaneSplit(bool),
    PaneClose(u32),
    PaneSelect(u32),
    PaneCurrentPath(u32),
    PaneMoveFocus(Direction),
    PaneZoom(u32),
    PaneResize(u32),
    ChangeSize(i32, i32),
    InitialOutput(u32),
    ClipboardPaste,
    ClearScrollback(u32),
    Detach,
    KillSession,
}

#[derive(Debug)]
pub enum TmuxEvent {
    ScrollOutput(u32, usize),
    InitialLayout(LayoutSync),
    InitialLayoutFinished,
    SyncWindow(LayoutSync),
    SyncWindowsFinished,
    InitialOutputFinished(u32),
    LayoutChanged(LayoutSync),
    Output(u32, Vec<u8>, bool),
    SizeChanged,
    PaneFocusChanged(u32, u32),
    TabFocusChanged(u32),
    TabNew(LayoutSync),
    WindowAdded(u32),
    TabClosed(u32),
    TabRenamed(u32, String),
    SessionChanged(u32, String),
    Exit(String),
    Disconnected(String),
    ScrollbackCleared(u32),
}

#[bitflags]
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum LayoutFlags {
    HasFocus,
    IsZoomed,
}

#[derive(Debug, Clone, Copy)]
pub struct Rectangle {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug)]
pub enum TmuxPane {
    Terminal(u32, Rectangle),
    Container(Orientation, Rectangle),
    Return,
}

pub struct TmuxParserState {
    pub(crate) ssh_target: Option<String>,
    pub(crate) event_channel: Sender<TmuxEvent>,
    pub(crate) command_queue: Receiver<TmuxCommand>,
    pub(crate) current_command: Option<TmuxCommand>,
    pub(crate) is_error: bool,
    pub(crate) result_line: usize,
    pub(crate) empty_line_count: usize,
}

impl TmuxParserState {
    pub fn new(
        tmux_event_sender: Sender<TmuxEvent>,
        cmd_queue_receiver: Receiver<TmuxCommand>,
        ssh_target: Option<String>,
    ) -> Self {
        Self {
            command_queue: cmd_queue_receiver,
            event_channel: tmux_event_sender,
            current_command: None,
            is_error: false,
            ssh_target,
            result_line: 0,
            empty_line_count: 0,
        }
    }
}

/// Builds the remote POSIX shell command that attaches or creates an isolated tmux control-mode session.
pub fn build_remote_tmux_attach_command(
    socket_name: &str,
    session_name: &str,
    startup_directory: Option<&str>,
) -> Result<String, IvyError> {
    validate_tmux_identifier(socket_name).map_err(IvyError::TmuxSpawnFailed)?;
    validate_tmux_identifier(session_name).map_err(IvyError::TmuxSpawnFailed)?;

    let mut cmd = format!(
        "tmux -L {} -2 -C new-session -A -s {}",
        posix_single_quote(socket_name),
        posix_single_quote(session_name)
    );

    if let Some(dir) = startup_directory.map(str::trim).filter(|s| !s.is_empty()) {
        if dir.chars().any(|c| c == '\0' || c == '\n' || c == '\r') {
            return Err(IvyError::TmuxSpawnFailed(
                "startup directory contains invalid control characters".into(),
            ));
        }
        cmd.push_str(" -c ");
        cmd.push_str(&posix_single_quote(dir));
    }

    Ok(cmd)
}

impl TmuxAPI {
    pub fn new_remote(
        session_name: &str,
        startup_directory: Option<&str>,
        ssh_data: SSHData,
        window: &IvyTmuxWindow,
    ) -> Result<TmuxAPI, IvyError> {
        let (tmux_event_sender, tmux_event_receiver) = async_channel::unbounded();
        let (cmd_queue_sender, cmd_queue_receiver) = async_channel::unbounded();
        let stop_flag = Arc::new(AtomicBool::new(false));

        // tmux control mode emits an initial %begin/%end pair on attach.
        let _ = cmd_queue_sender.send_blocking(TmuxCommand::Init);

        let (writer, ssh_session) = spawn_remote_tmux(
            TMUX_SOCKET_NAME,
            session_name,
            startup_directory,
            ssh_data,
            tmux_event_sender,
            cmd_queue_receiver,
            stop_flag.clone(),
        )?;

        let receive_future = glib::spawn_future_local(glib::clone!(
            #[weak]
            window,
            async move {
                while let Ok(event) = tmux_event_receiver.recv().await {
                    window.tmux_event_callback(event);
                }
            }
        ));

        Ok(TmuxAPI {
            session_name: session_name.to_string(),
            ssh_session: Some(ssh_session),
            stdin_stream: RefCell::new(writer),
            command_queue: cmd_queue_sender,
            window_size: Cell::new((0, 0)),
            resize_future: Cell::new(false),
            receive_future,
            stop_flag,
        })
    }

    /// Graceful detach for Save & Exit: tells remote tmux to detach this control client
    /// so all windows, panes, and processes continue running on the VPS.
    pub fn graceful_detach(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        let _ = self.detach_client();
    }
}

#[inline]
fn read_into_ringbuffer<T: Read>(
    stream: &mut T,
    ring_buffer: &mut Ring,
) -> Result<usize, std::io::Error> {
    let len = ring_buffer.write_len();
    let write_buffer = ring_buffer.as_write_slice(len);

    stream.read(write_buffer).inspect(|&bytes_read| {
        if bytes_read > 0 {
            ring_buffer.feed(bytes_read);
        }
    })
}

fn spawn_remote_tmux(
    socket_name: &str,
    session_name: &str,
    startup_directory: Option<&str>,
    ssh_data: SSHData,
    tmux_event_sender: Sender<TmuxEvent>,
    cmd_queue_receiver: Receiver<TmuxCommand>,
    stop_flag: Arc<AtomicBool>,
) -> Result<(Box<dyn Write>, Session), IvyError> {
    let SSHData {
        target_label,
        session,
        mut poll,
        mut events,
    } = ssh_data;

    let command = build_remote_tmux_attach_command(socket_name, session_name, startup_directory)?;
    let mut channel = session
        .channel_session()
        .map_err(|err| IvyError::TmuxSpawnFailed(err.to_string()))?;
    channel
        .exec(&command)
        .map_err(|err| IvyError::TmuxSpawnFailed(err.to_string()))?;

    session.set_blocking(false);

    let ssh_stdin = channel.stream(0);
    let mut ssh_stdout = channel.stream(0);
    let mut ssh_stderr = channel.stderr();

    spawn_blocking(move || {
        let mut state = TmuxParserState::new(
            tmux_event_sender.clone(),
            cmd_queue_receiver,
            Some(target_label),
        );
        let mut ring_buffer = match Ring::new(65_536) {
            Ok(r) => r,
            Err(err) => {
                let _ = tmux_event_sender.send_blocking(TmuxEvent::Disconnected(format!(
                    "Failed to allocate terminal buffer: {}",
                    err
                )));
                return;
            }
        };
        let mut stderr_buffer = vec![0u8; 4096];

        let mut handle_event = || -> Result<(), TmuxError> {
            loop {
                match read_into_ringbuffer(&mut ssh_stdout, &mut ring_buffer) {
                    Ok(0) => {
                        return Err(TmuxError::SshClosed);
                    }
                    Ok(_) => {
                        let read_again = ring_buffer.is_full();
                        tmux_parse_data(&mut state, &mut ring_buffer)?;
                        if !read_again {
                            break;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) => {
                        debug!("Error reading tmux stdout: {}", e);
                        return Err(TmuxError::SshClosed);
                    }
                }
            }

            match ssh_stderr.read(&mut stderr_buffer) {
                Ok(n) if n > 0 => {
                    warn!(
                        "Remote tmux stderr: {}",
                        String::from_utf8_lossy(&stderr_buffer[..n]).trim()
                    );
                }
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => {
                    debug!("Remote tmux stderr read error: {}", e);
                    return Err(TmuxError::SshClosed);
                }
            }

            Ok(())
        };

        loop {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }

            if let Err(err) = poll.poll(&mut events, Some(Duration::from_millis(250))) {
                if !stop_flag.load(Ordering::Relaxed) {
                    let _ = tmux_event_sender
                        .send_blocking(TmuxEvent::Disconnected(format!("SSH poll error: {}", err)));
                }
                return;
            }

            for event in events.iter() {
                if event.token() == SSH_TOKEN && event.is_readable() {
                    if let Err(err) = handle_event() {
                        if !stop_flag.load(Ordering::Relaxed)
                            && !matches!(err, TmuxError::ExitEventReceived)
                        {
                            let _ = tmux_event_sender
                                .send_blocking(TmuxEvent::Disconnected(err.to_string()));
                        }
                        return;
                    }
                }

                if event.is_error() || event.is_read_closed() || event.is_write_closed() {
                    if !stop_flag.load(Ordering::Relaxed) {
                        let _ = tmux_event_sender.send_blocking(TmuxEvent::Disconnected(
                            "SSH connection closed by remote host".into(),
                        ));
                    }
                    return;
                }
            }
        }
    });

    Ok((Box::new(ssh_stdin), session))
}

#[doc(hidden)]
pub type TestLocalTmuxHandle = (
    Box<dyn Write + Send>,
    Receiver<TmuxEvent>,
    Sender<TmuxCommand>,
);

/// Spawns a local tmux control-mode subprocess on a specified isolated socket.
/// Used exclusively by automated integration tests to verify tmux control-mode behavior.
#[doc(hidden)]
pub fn spawn_test_local_tmux(
    socket_name: &str,
    session_name: &str,
    tmux_tmpdir: Option<&std::path::Path>,
) -> Result<TestLocalTmuxHandle, IvyError> {
    validate_tmux_identifier(socket_name).map_err(IvyError::TmuxSpawnFailed)?;
    validate_tmux_identifier(session_name).map_err(IvyError::TmuxSpawnFailed)?;

    let (ev_tx, ev_rx) = async_channel::unbounded();
    let (cmd_tx, cmd_rx) = async_channel::unbounded();
    let _ = cmd_tx.send_blocking(TmuxCommand::Init);

    let mut command = Command::new("tmux");
    if let Some(dir) = tmux_tmpdir {
        command.env("TMUX_TMPDIR", dir);
    }
    let mut process = command
        .arg("-L")
        .arg(socket_name)
        .arg("-2")
        .arg("-C")
        .arg("new-session")
        .arg("-A")
        .arg("-s")
        .arg(session_name)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| IvyError::TmuxSpawnFailed(e.to_string()))?;

    let mut stdout_stream = process
        .stdout
        .take()
        .ok_or_else(|| IvyError::TmuxSpawnFailed("missing stdout".into()))?;
    let stdin_stream = process
        .stdin
        .take()
        .ok_or_else(|| IvyError::TmuxSpawnFailed("missing stdin".into()))?;

    std::thread::spawn(move || {
        let mut ring = Ring::new(65_536).expect("ring buffer allocation");
        let mut state = TmuxParserState::new(ev_tx.clone(), cmd_rx, None);
        loop {
            match read_into_ringbuffer(&mut stdout_stream, &mut ring) {
                Ok(0) => {
                    let _ = ev_tx.send_blocking(TmuxEvent::Disconnected("EOF".into()));
                    break;
                }
                Ok(_) => {
                    if tmux_parse_data(&mut state, &mut ring).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = process.wait();
    });

    Ok((Box::new(stdin_stream), ev_rx, cmd_tx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_tmux_command_isolates_socket_and_escapes_args() {
        let cmd = build_remote_tmux_attach_command(
            "keepsh",
            "keepsh_1234567890ab",
            Some("/srv/my app's dir"),
        )
        .unwrap();
        assert_eq!(
            cmd,
            "tmux -L 'keepsh' -2 -C new-session -A -s 'keepsh_1234567890ab' -c '/srv/my app'\\''s dir'"
        );
    }

    #[test]
    fn remote_tmux_command_rejects_injection_in_session_name() {
        assert!(build_remote_tmux_attach_command("keepsh", "bad;whoami", None).is_err());
        assert!(build_remote_tmux_attach_command("bad socket", "ok_name", None).is_err());
    }
}
