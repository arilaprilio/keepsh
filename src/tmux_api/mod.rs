use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{BufRead, ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use enumflags2::{bitflags, BitFlags};
use glib::JoinHandle;
use gtk4::gio::spawn_blocking;
use gtk4::Orientation;
use log::{debug, info, trace, warn};
use mio::{Token, Waker};
use ssh2::DisconnectCode;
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

const WAKER_TOKEN: Token = Token(1);
const DETACH_FLUSH_TIMEOUT: Duration = Duration::from_millis(300);

pub(crate) enum OutgoingMsg {
    Command(String),
    DetachAndClose,
}

pub struct TmuxAPI {
    pub(crate) session_name: String,
    pub(crate) outgoing: mpsc::Sender<OutgoingMsg>,
    pub(crate) waker: Arc<Waker>,
    pub(crate) command_queue: Sender<TmuxCommand>,
    pub(crate) window_size: Cell<(i32, i32)>,
    pub(crate) resize_future: Cell<bool>,
    receive_future: JoinHandle<()>,
    stop_flag: Arc<AtomicBool>,
    detached: Cell<bool>,
}

impl Drop for TmuxAPI {
    fn drop(&mut self) {
        self.graceful_detach();
        self.receive_future.abort();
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
    InitialLayoutSnapshot(Vec<LayoutSync>),
    SyncWindowsSnapshot(Vec<LayoutSync>),
    InitialOutputFinished(u32),
    LayoutChanged(LayoutSync),
    Output(u32, Vec<u8>, bool),
    SizeChanged,
    PaneFocusChanged(u32, u32),
    TabFocusChanged(u32),
    TabNew(LayoutSync),
    TabNewFailed(String),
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
    pub(crate) collected_layouts: Vec<LayoutSync>,
    pub(crate) last_command_line: Option<String>,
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
            collected_layouts: Vec::new(),
            last_command_line: None,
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
        "env TERM=xterm-256color COLORTERM=truecolor tmux -L {} -2 -C new-session -A -s {}",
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

        let (outgoing, waker) = spawn_remote_tmux(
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
            outgoing,
            waker,
            command_queue: cmd_queue_sender,
            window_size: Cell::new((0, 0)),
            resize_future: Cell::new(false),
            receive_future,
            stop_flag,
            detached: Cell::new(false),
        })
    }

    /// Graceful detach for Save & Exit: tells remote tmux to detach this control client
    /// so all windows, panes, and processes continue running on the VPS.
    pub fn graceful_detach(&self) {
        if !self.detached.replace(true) {
            self.stop_flag.store(true, Ordering::Relaxed);
            let _ = self.command_queue.send_blocking(TmuxCommand::Detach);
            let _ = self.outgoing.send(OutgoingMsg::DetachAndClose);
            let _ = self.waker.wake();
        }
    }
}

#[inline]
fn read_into_ringbuffer<T: Read>(
    stream: &mut T,
    ring_buffer: &mut Ring,
) -> Result<usize, std::io::Error> {
    let len = ring_buffer.write_len();
    if len == 0 {
        return Err(std::io::Error::new(
            ErrorKind::WouldBlock,
            "ring buffer full",
        ));
    }
    let write_buffer = ring_buffer.as_write_slice(len);

    stream.read(write_buffer).inspect(|&bytes_read| {
        if bytes_read > 0 {
            ring_buffer.feed(bytes_read);
        }
    })
}

/// Drains all currently buffered SSH packets from `stream` until `WouldBlock`.
/// Required for edge-triggered `mio::Poll` + `libssh2`, which decrypts one packet per `read()`.
fn drain_stream_into_ring<R: Read>(
    stream: &mut R,
    ring_buffer: &mut Ring,
    state: &mut TmuxParserState,
) -> Result<(), TmuxError> {
    loop {
        if ring_buffer.write_len() == 0 {
            warn!("Tmux input line exceeded 64 KiB ring buffer; discarding partial line");
            let full = ring_buffer.as_ref().len();
            ring_buffer.consume(full);
        }

        match read_into_ringbuffer(stream, ring_buffer) {
            Ok(0) => {
                debug!("tmux stdout reached EOF");
                return Err(TmuxError::SshClosed);
            }
            Ok(n) => {
                trace!("Read {} bytes from remote tmux stdout", n);
                tmux_parse_data(state, ring_buffer)?;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                debug!("Error reading tmux stdout: {}", e);
                return Err(TmuxError::SshClosed);
            }
        }
    }
    Ok(())
}

fn spawn_remote_tmux(
    socket_name: &str,
    session_name: &str,
    startup_directory: Option<&str>,
    ssh_data: SSHData,
    tmux_event_sender: Sender<TmuxEvent>,
    cmd_queue_receiver: Receiver<TmuxCommand>,
    stop_flag: Arc<AtomicBool>,
) -> Result<(mpsc::Sender<OutgoingMsg>, Arc<Waker>), IvyError> {
    let SSHData {
        target_label,
        session,
        mut poll,
        mut events,
    } = ssh_data;

    let waker = Arc::new(
        Waker::new(poll.registry(), WAKER_TOKEN)
            .map_err(|err| IvyError::TmuxSpawnFailed(err.to_string()))?,
    );
    let (out_tx, out_rx) = mpsc::channel::<OutgoingMsg>();

    let command = build_remote_tmux_attach_command(socket_name, session_name, startup_directory)?;
    info!("Spawning remote tmux control mode: {}", command);
    let mut channel = session
        .channel_session()
        .map_err(|err| IvyError::TmuxSpawnFailed(err.to_string()))?;
    channel
        .exec(&command)
        .map_err(|err| IvyError::TmuxSpawnFailed(err.to_string()))?;

    session.set_blocking(false);

    // Move session and channel exclusively onto one I/O thread: libssh2 sessions are not
    // thread-safe for concurrent read/write across threads.
    spawn_blocking(move || {
        debug!("SSH tmux I/O thread started for {}", target_label);
        let mut ssh_stdin = channel.stream(0);
        let mut ssh_stdout = channel.stream(0);
        let mut ssh_stderr = channel.stderr();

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
        let mut pending_write: VecDeque<u8> = VecDeque::new();
        let mut detach_deadline: Option<Instant> = None;
        let mut last_keepalive_tick = Instant::now();

        let disconnect_session = |sess: &ssh2::Session| {
            let _ = sess.disconnect(Some(DisconnectCode::ByApplication), "Keepsh detached", None);
        };

        let report_disconnect = |err: TmuxError| {
            if !stop_flag.load(Ordering::Relaxed) && !matches!(err, TmuxError::ExitEventReceived) {
                let _ = tmux_event_sender.send_blocking(TmuxEvent::Disconnected(err.to_string()));
            }
        };

        let mut drain_outgoing =
            |pending: &mut VecDeque<u8>, deadline: &mut Option<Instant>| -> Result<(), TmuxError> {
                while let Ok(msg) = out_rx.try_recv() {
                    match msg {
                        OutgoingMsg::Command(line) => {
                            pending.extend(line.as_bytes());
                        }
                        OutgoingMsg::DetachAndClose => {
                            pending.extend(b"detach-client\n");
                            if deadline.is_none() {
                                *deadline = Some(Instant::now() + DETACH_FLUSH_TIMEOUT);
                            }
                        }
                    }
                }

                let mut wrote_any = false;
                while !pending.is_empty() {
                    let (front, _) = pending.as_slices();
                    if front.is_empty() {
                        pending.make_contiguous();
                        continue;
                    }
                    match ssh_stdin.write(front) {
                        Ok(0) => return Err(TmuxError::SshClosed),
                        Ok(n) => {
                            trace!("Wrote {} bytes to remote tmux stdin", n);
                            pending.drain(..n);
                            wrote_any = true;
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            trace!(
                                "SSH stdin WouldBlock ({} bytes still queued)",
                                pending.len()
                            );
                            break;
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => return Err(TmuxError::WriteFailed(e.to_string())),
                    }
                }
                if wrote_any {
                    let _ = ssh_stdin.flush();
                }
                Ok(())
            };

        let mut drain_incoming =
            |state: &mut TmuxParserState, ring_buffer: &mut Ring| -> Result<(), TmuxError> {
                drain_stream_into_ring(&mut ssh_stdout, ring_buffer, state)?;

                loop {
                    match ssh_stderr.read(&mut stderr_buffer) {
                        Ok(0) => break,
                        Ok(n) => {
                            warn!(
                                "Remote tmux stderr: {}",
                                String::from_utf8_lossy(&stderr_buffer[..n]).trim()
                            );
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => {
                            debug!("Remote tmux stderr read error: {}", e);
                            return Err(TmuxError::SshClosed);
                        }
                    }
                }

                Ok(())
            };

        loop {
            if let Err(err) = drain_outgoing(&mut pending_write, &mut detach_deadline) {
                report_disconnect(err);
                disconnect_session(&session);
                return;
            }

            if pending_write.is_empty()
                && detach_deadline.is_none()
                && last_keepalive_tick.elapsed() >= Duration::from_secs(1)
            {
                last_keepalive_tick = Instant::now();
                let _ = session.keepalive_send();
            }

            if let Err(err) = drain_incoming(&mut state, &mut ring_buffer) {
                report_disconnect(err);
                disconnect_session(&session);
                return;
            }

            if let Some(deadline) = detach_deadline {
                if pending_write.is_empty() || Instant::now() >= deadline {
                    debug!(
                        "SSH tmux I/O thread detaching cleanly (remaining_bytes={})",
                        pending_write.len()
                    );
                    disconnect_session(&session);
                    return;
                }
            } else if stop_flag.load(Ordering::Relaxed) && pending_write.is_empty() {
                debug!("SSH tmux I/O thread stopped via stop_flag");
                disconnect_session(&session);
                return;
            }

            let wait_ms = if pending_write.is_empty() { 50 } else { 10 };
            match poll.poll(&mut events, Some(Duration::from_millis(wait_ms))) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => {
                    if !stop_flag.load(Ordering::Relaxed) && detach_deadline.is_none() {
                        let _ = tmux_event_sender.send_blocking(TmuxEvent::Disconnected(format!(
                            "SSH poll error: {}",
                            err
                        )));
                    }
                    disconnect_session(&session);
                    return;
                }
            }

            let mut socket_closed_or_err = false;
            for event in events.iter() {
                if event.token() == SSH_TOKEN
                    && (event.is_error() || event.is_read_closed() || event.is_write_closed())
                {
                    socket_closed_or_err = true;
                }
            }

            if socket_closed_or_err {
                // Drain any final bytes (such as %exit) before reporting socket closure.
                let drain_res = drain_incoming(&mut state, &mut ring_buffer);
                if let Err(err) = drain_res {
                    report_disconnect(err);
                } else if !stop_flag.load(Ordering::Relaxed) && detach_deadline.is_none() {
                    let _ = tmux_event_sender.send_blocking(TmuxEvent::Disconnected(
                        "SSH connection closed by remote host".into(),
                    ));
                }
                disconnect_session(&session);
                return;
            }
        }
    });

    Ok((out_tx, waker))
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
            "env TERM=xterm-256color COLORTERM=truecolor tmux -L 'keepsh' -2 -C new-session -A -s 'keepsh_1234567890ab' -c '/srv/my app'\\''s dir'"
        );
    }

    #[test]
    fn remote_tmux_command_rejects_injection_in_session_name() {
        assert!(build_remote_tmux_attach_command("keepsh", "bad;whoami", None).is_err());
        assert!(build_remote_tmux_attach_command("bad socket", "ok_name", None).is_err());
    }

    #[test]
    fn drain_stream_reads_all_packets_until_wouldblock() {
        struct MultiPacketStream {
            packets: VecDeque<Vec<u8>>,
        }

        impl Read for MultiPacketStream {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match self.packets.pop_front() {
                    Some(pkt) => {
                        let n = pkt.len().min(buf.len());
                        buf[..n].copy_from_slice(&pkt[..n]);
                        Ok(n)
                    }
                    None => Err(std::io::Error::new(ErrorKind::WouldBlock, "would block")),
                }
            }
        }

        let (ev_tx, ev_rx) = async_channel::unbounded();
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        cmd_tx.send_blocking(TmuxCommand::TabNew).unwrap();

        let mut stream = MultiPacketStream {
            packets: VecDeque::from([
                b"%output %0 prompt$ \n".to_vec(),
                b"%begin 1 2 1\n".to_vec(),
                b"@1 b25e,80x24,0,0,1 b25e,80x24,0,0,1 * bash\n".to_vec(),
                b"%end 1 2 1\n".to_vec(),
                b"%window-add @1\n".to_vec(),
            ]),
        };
        let mut ring = Ring::new(65_536).unwrap();
        let mut state = TmuxParserState::new(ev_tx, cmd_rx, None);

        // Single edge-triggered wakeup must drain every buffered packet, not just the first.
        drain_stream_into_ring(&mut stream, &mut ring, &mut state).unwrap();

        let mut saw_tab_new = false;
        let mut saw_window_add = false;
        while let Ok(ev) = ev_rx.try_recv() {
            match ev {
                TmuxEvent::TabNew(layout) if layout.tab_id == 1 => saw_tab_new = true,
                TmuxEvent::WindowAdded(1) => saw_window_add = true,
                _ => {}
            }
        }
        assert!(saw_tab_new, "TabNew packet must not be left stranded");
        assert!(
            saw_window_add,
            "WindowAdded packet must not be left stranded"
        );
    }
}
