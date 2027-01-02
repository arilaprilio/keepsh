use std::{io::BufRead, str::from_utf8};

use async_channel::Sender;
use log::{debug, trace, warn};
use vmap::io::Ring;

use crate::{
    helpers::{open_editor, TmuxError},
    tmux_api::TmuxEvent,
};

use super::{
    parse_layout::{parse_tmux_layout, read_first_u32 as parse_u32_opt},
    TmuxCommand, TmuxParserState,
};

pub fn tmux_parse_data(
    state: &mut TmuxParserState,
    ring_buffer: &mut Ring,
) -> Result<(), TmuxError> {
    let mut consumed_bytes = 0;
    let buffer = ring_buffer.as_ref();

    for (i, &b) in buffer.iter().enumerate() {
        if b == b'\n' {
            let mut line = &buffer[consumed_bytes..i];
            if line.ends_with(b"\r") {
                line = &line[..line.len() - 1];
            }
            tmux_parse_line(state, line)?;
            consumed_bytes = i + 1;
        }
    }

    ring_buffer.consume(consumed_bytes);
    Ok(())
}

/// Decodes tmux octal escapes (`\ooo`) in `%output` and `capture-pane -eC` lines
/// without panicking on malformed or partial escape sequences.
#[inline]
pub fn parse_escaped_output(input: &[u8], prepend_linebreak: bool, empty_lines: usize) -> Vec<u8> {
    let input_len = input.len();
    let mut output = Vec::with_capacity(input_len + (empty_lines * 2) + 3);

    if prepend_linebreak {
        output.push(b'\r');
        output.push(b'\n');
    }

    for _ in 0..empty_lines {
        output.push(b'\r');
        output.push(b'\n');
    }

    let mut i = 0;
    while i < input_len {
        let ch = input[i];
        if ch == b'\\' {
            if i + 1 < input_len && input[i + 1] == b'\\' {
                output.push(b'\\');
                i += 2;
                continue;
            }
            if i + 3 < input_len
                && is_octal_digit(input[i + 1])
                && is_octal_digit(input[i + 2])
                && is_octal_digit(input[i + 3])
            {
                let oct = ((input[i + 1] - b'0') as u16) * 64
                    + ((input[i + 2] - b'0') as u16) * 8
                    + ((input[i + 3] - b'0') as u16);
                output.push((oct & 0xff) as u8);
                i += 4;
                continue;
            }
            // Fall back to literal backslash on unexpected sequence instead of panicking.
            output.push(b'\\');
            i += 1;
        } else {
            output.push(ch);
            i += 1;
        }
    }

    output
}

#[inline]
fn is_octal_digit(b: u8) -> bool {
    (b'0'..=b'7').contains(&b)
}

#[inline]
fn receive_event(event_channel: &Sender<TmuxEvent>, event: TmuxEvent) -> Result<(), TmuxError> {
    event_channel
        .send_blocking(event)
        .map_err(|_| TmuxError::EventChannelClosed)
}

fn parse_prefixed_id(bytes: &[u8], sigil: u8) -> Option<(u32, usize)> {
    let offset = usize::from(bytes.first() == Some(&sigil));
    let (id, digits) = parse_u32_opt(&bytes[offset..])?;
    Some((id, offset + digits))
}

/// Parses the `flags` field of `%begin <time> <num> <flags>`.
/// In tmux control mode, `flags == 0` marks server-initiated / attach / `.tmux.conf`
/// guard blocks that do NOT correspond to client-sent commands on stdin; `flags == 1`
/// marks responses to commands sent by our client.
fn parse_begin_flags(buffer: &[u8]) -> Option<u32> {
    let text = from_utf8(buffer).ok()?;
    let mut parts = text.split_whitespace();
    let _tag = parts.next()?; // %begin
    let _time = parts.next()?;
    let _num = parts.next()?;
    parts.next()?.parse::<u32>().ok()
}

pub fn tmux_parse_line(state: &mut TmuxParserState, buffer: &[u8]) -> Result<usize, TmuxError> {
    if buffer.is_empty() {
        if matches!(state.current_command, Some(TmuxCommand::InitialOutput(_))) {
            state.empty_line_count += 1;
        }
        return Ok(0);
    }

    let event_channel = &state.event_channel;

    // Inside a %begin .. %end/%error command response block, non-protocol lines belong to the command.
    if state.current_command.is_some()
        && !buffer.starts_with(b"%end ")
        && buffer != b"%end"
        && !buffer.starts_with(b"%error ")
        && buffer != b"%error"
    {
        if !matches!(state.current_command, Some(TmuxCommand::InitialOutput(_))) {
            state.last_command_line = Some(String::from_utf8_lossy(buffer).into_owned());
        }
        if state.is_error {
            warn!(
                "tmux command error line: {}",
                String::from_utf8_lossy(buffer)
            );
        } else {
            tmux_command_result(state, buffer)?;
        }

        state.result_line += 1;
        state.empty_line_count = 0;
        return Ok(buffer.len());
    }

    if let Some(rest) = buffer.strip_prefix(b"%output ") {
        if let Some((pane_id, used)) = parse_prefixed_id(rest, b'%') {
            let payload = rest
                .get(used..)
                .and_then(|s| s.strip_prefix(b" "))
                .unwrap_or(&[]);
            let output = parse_escaped_output(payload, false, 0);
            trace!("tmux %output pane=%{} bytes={}", pane_id, output.len());
            receive_event(event_channel, TmuxEvent::Output(pane_id, output, false))?;
        }
    } else if buffer.starts_with(b"%begin ") || buffer == b"%begin" {
        let flags = parse_begin_flags(buffer);
        if flags == Some(0) {
            // Server-initiated / attach / .tmux.conf block: never pop client command_queue!
            trace!("tmux %begin (flags=0, server-initiated); keeping client command queue intact");
            state.current_command = Some(TmuxCommand::Ignored);
        } else {
            match state.command_queue.try_recv() {
                Ok(cmd) => {
                    trace!("tmux %begin (flags={:?}) matched command {:?}", flags, cmd);
                    state.current_command = Some(cmd);
                }
                Err(_) => {
                    debug!(
                        "tmux %begin (flags={:?}) with empty command queue; treating as Ignored",
                        flags
                    );
                    state.current_command = Some(TmuxCommand::Ignored);
                }
            }
        }
        state.collected_layouts.clear();
        state.last_command_line = None;
        state.is_error = false;
        state.result_line = 0;
        state.empty_line_count = 0;
    } else if buffer.starts_with(b"%end ") || buffer == b"%end" {
        if let Some(current_command) = state.current_command.take() {
            trace!(
                "tmux %end for {:?} (lines={})",
                current_command,
                state.result_line
            );
            let layouts = std::mem::take(&mut state.collected_layouts);
            match current_command {
                TmuxCommand::InitialOutput(pane_id) => {
                    receive_event(
                        event_channel,
                        TmuxEvent::ScrollOutput(pane_id, state.empty_line_count),
                    )?;
                    receive_event(event_channel, TmuxEvent::InitialOutputFinished(pane_id))?;
                }
                TmuxCommand::ChangeSize(_, _) => {
                    receive_event(event_channel, TmuxEvent::SizeChanged)?;
                }
                TmuxCommand::InitialLayout => {
                    receive_event(event_channel, TmuxEvent::InitialLayoutSnapshot(layouts))?;
                }
                TmuxCommand::SyncWindows => {
                    receive_event(event_channel, TmuxEvent::SyncWindowsSnapshot(layouts))?;
                }
                TmuxCommand::ClearScrollback(term_id) => {
                    receive_event(event_channel, TmuxEvent::ScrollbackCleared(term_id))?;
                }
                _ => {}
            }
        }
        state.collected_layouts.clear();
        state.last_command_line = None;
        state.is_error = false;
        state.result_line = 0;
        state.empty_line_count = 0;
    } else if buffer.starts_with(b"%error ") || buffer == b"%error" {
        let detail = state
            .last_command_line
            .take()
            .unwrap_or_else(|| "remote tmux command failed".to_string());
        warn!(
            "tmux %error for command {:?}: {}",
            state.current_command, detail
        );
        if let Some(current_command) = state.current_command.take() {
            match current_command {
                TmuxCommand::InitialLayout => {
                    let _ =
                        receive_event(event_channel, TmuxEvent::InitialLayoutSnapshot(Vec::new()));
                }
                TmuxCommand::SyncWindows => {
                    let _ =
                        receive_event(event_channel, TmuxEvent::SyncWindowsSnapshot(Vec::new()));
                }
                TmuxCommand::InitialOutput(pane_id) => {
                    // Always unblock pane sync even if capture-pane failed.
                    let _ = receive_event(event_channel, TmuxEvent::InitialOutputFinished(pane_id));
                }
                TmuxCommand::ChangeSize(_, _) => {
                    let _ = receive_event(event_channel, TmuxEvent::SizeChanged);
                }
                TmuxCommand::TabNew => {
                    let _ = receive_event(event_channel, TmuxEvent::TabNewFailed(detail));
                }
                _ => {}
            }
        }
        state.collected_layouts.clear();
        state.is_error = false;
        state.result_line = 0;
        state.empty_line_count = 0;
    } else if let Some(rest) = buffer.strip_prefix(b"%window-pane-changed ") {
        if let Some((tab_id, used)) = parse_prefixed_id(rest, b'@') {
            if let Some(after_space) = rest.get(used..).and_then(|s| s.strip_prefix(b" ")) {
                if let Some((pane_id, _)) = parse_prefixed_id(after_space, b'%') {
                    debug!(
                        "tmux %window-pane-changed tab=@{} pane=%{}",
                        tab_id, pane_id
                    );
                    receive_event(event_channel, TmuxEvent::PaneFocusChanged(tab_id, pane_id))?;
                }
            }
        }
    } else if let Some(rest) = buffer
        .strip_prefix(b"%window-add ")
        .or_else(|| buffer.strip_prefix(b"%unlinked-window-add "))
    {
        if let Some((tab_id, _)) = parse_prefixed_id(rest, b'@') {
            debug!("tmux %window-add tab=@{}", tab_id);
            receive_event(event_channel, TmuxEvent::WindowAdded(tab_id))?;
        }
    } else if let Some(rest) = buffer.strip_prefix(b"%session-window-changed ") {
        if let Some((_, used)) = parse_prefixed_id(rest, b'$') {
            if let Some(after_space) = rest.get(used..).and_then(|s| s.strip_prefix(b" ")) {
                if let Some((tab_id, _)) = parse_prefixed_id(after_space, b'@') {
                    debug!("tmux %session-window-changed tab=@{}", tab_id);
                    receive_event(event_channel, TmuxEvent::TabFocusChanged(tab_id))?;
                }
            }
        }
    } else if let Some(rest) = buffer
        .strip_prefix(b"%window-close ")
        .or_else(|| buffer.strip_prefix(b"%unlinked-window-close "))
    {
        if let Some((tab_id, _)) = parse_prefixed_id(rest, b'@') {
            debug!("tmux %window-close tab=@{}", tab_id);
            receive_event(event_channel, TmuxEvent::TabClosed(tab_id))?;
        }
    } else if let Some(rest) = buffer.strip_prefix(b"%layout-change ") {
        match parse_tmux_layout(rest) {
            Ok(layout_sync) => {
                debug!("tmux %layout-change tab=@{}", layout_sync.tab_id);
                receive_event(event_channel, TmuxEvent::LayoutChanged(layout_sync))?;
            }
            Err(err) => warn!("Ignoring malformed %layout-change: {}", err),
        }
    } else if let Some(rest) = buffer.strip_prefix(b"%session-changed ") {
        if let Some((id, used)) = parse_prefixed_id(rest, b'$') {
            let name_bytes = rest
                .get(used..)
                .and_then(|s| s.strip_prefix(b" "))
                .unwrap_or(&[]);
            let name = String::from_utf8_lossy(name_bytes).into_owned();
            debug!("tmux %session-changed id=${} name='{}'", id, name);
            receive_event(event_channel, TmuxEvent::SessionChanged(id, name))?;
        }
    } else if let Some(rest) = buffer
        .strip_prefix(b"%window-renamed ")
        .or_else(|| buffer.strip_prefix(b"%unlinked-window-renamed "))
    {
        if let Some((id, used)) = parse_prefixed_id(rest, b'@') {
            let name_bytes = rest
                .get(used..)
                .and_then(|s| s.strip_prefix(b" "))
                .unwrap_or(&[]);
            let name: String = String::from_utf8_lossy(name_bytes)
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            debug!("tmux %window-renamed tab=@{} name='{}'", id, name);
            receive_event(event_channel, TmuxEvent::TabRenamed(id, name))?;
        }
    } else if let Some(rest) = buffer.strip_prefix(b"%exit") {
        let reason = from_utf8(rest).unwrap_or("").trim().to_string();
        debug!("tmux %exit received: '{}'", reason);
        receive_event(event_channel, TmuxEvent::Exit(reason))?;
        return Err(TmuxError::ExitEventReceived);
    } else {
        trace!(
            "Unhandled tmux notification: {}",
            String::from_utf8_lossy(buffer)
        );
    }

    Ok(buffer.len())
}

fn tmux_command_result(state: &mut TmuxParserState, buffer: &[u8]) -> Result<(), TmuxError> {
    let Some(command) = &state.current_command else {
        return Ok(());
    };
    let event_channel = &state.event_channel;
    match command {
        TmuxCommand::TabNew => match parse_tmux_layout(buffer) {
            Ok(layout_sync) => receive_event(event_channel, TmuxEvent::TabNew(layout_sync))?,
            Err(err) => warn!("Ignoring malformed TabNew layout: {}", err),
        },
        TmuxCommand::InitialLayout | TmuxCommand::SyncWindows => match parse_tmux_layout(buffer) {
            Ok(layout_sync) => state.collected_layouts.push(layout_sync),
            Err(err) => warn!("Ignoring malformed window layout line: {}", err),
        },
        TmuxCommand::InitialOutput(pane_id) => {
            let output =
                parse_escaped_output(buffer, state.result_line > 0, state.empty_line_count);
            receive_event(event_channel, TmuxEvent::Output(*pane_id, output, true))?;
        }
        TmuxCommand::PaneCurrentPath(term_id) => {
            if let Some(rest) = buffer.strip_prefix(b"path: ") {
                if let Some((pane_id, used)) = parse_prefixed_id(rest, b'%') {
                    if pane_id == *term_id {
                        let path_bytes = rest
                            .get(used..)
                            .and_then(|s| s.strip_prefix(b" "))
                            .unwrap_or(&[]);
                        if let Ok(path) = from_utf8(path_bytes) {
                            open_editor(path, &state.ssh_target);
                        }
                    }
                }
            }
        }
        _ => {}
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_output_decodes_octal_and_survives_malformed_backslash() {
        assert_eq!(
            parse_escaped_output(b"hello\\015\\012", false, 0),
            b"hello\r\n"
        );
        assert_eq!(parse_escaped_output(b"a\\\\b", false, 0), b"a\\b");
        assert_eq!(parse_escaped_output(b"M-\\M-\\", false, 0), b"M-\\M-\\");
        assert_eq!(parse_escaped_output(b"trailing\\", false, 0), b"trailing\\");
    }

    #[test]
    fn parses_window_add_close_and_output_notifications() {
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let (_cmd_tx, cmd_rx) = async_channel::unbounded();
        let mut state = TmuxParserState::new(ev_tx, cmd_rx, None);

        tmux_parse_line(&mut state, b"%window-add @7").unwrap();
        assert!(matches!(
            ev_rx.try_recv().unwrap(),
            TmuxEvent::WindowAdded(7)
        ));

        tmux_parse_line(&mut state, b"%window-close @7").unwrap();
        assert!(matches!(ev_rx.try_recv().unwrap(), TmuxEvent::TabClosed(7)));

        tmux_parse_line(&mut state, b"%output %12 hi\\012").unwrap();
        match ev_rx.try_recv().unwrap() {
            TmuxEvent::Output(12, bytes, false) => assert_eq!(bytes, b"hi\n"),
            _ => panic!("expected Output event"),
        }
    }

    #[test]
    fn server_initiated_begin_flags_zero_never_desyncs_client_command_queue() {
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let (cmd_tx, cmd_rx) = async_channel::unbounded();
        let mut state = TmuxParserState::new(ev_tx, cmd_rx, None);

        // Client queued InitialLayout, then TabNew, while server emits two flags=0 blocks first.
        cmd_tx.send_blocking(TmuxCommand::InitialLayout).unwrap();
        cmd_tx.send_blocking(TmuxCommand::TabNew).unwrap();

        for line in [
            b"%begin 1700000000 1 0".as_slice(),
            b"%end 1700000000 1 0",
            b"%begin 1700000000 2 0",
            b"some .tmux.conf message",
            b"%end 1700000000 2 0",
            b"%begin 1700000001 3 1",
            b"@0 b25d,80x24,0,0,0 b25d,80x24,0,0,0  bash",
            b"@1 b25e,80x24,0,0,1 b25e,80x24,0,0,1 * bash",
            b"%end 1700000001 3 1",
            b"%begin 1700000002 4 1",
            b"create window failed",
            b"%error 1700000002 4 1",
        ] {
            tmux_parse_line(&mut state, line).unwrap();
        }

        match ev_rx.try_recv().unwrap() {
            TmuxEvent::InitialLayoutSnapshot(layouts) => {
                assert_eq!(layouts.len(), 2);
                assert_eq!(layouts[0].tab_id, 0);
                assert_eq!(layouts[1].tab_id, 1);
            }
            other => panic!("expected InitialLayoutSnapshot, got {:?}", other),
        }

        match ev_rx.try_recv().unwrap() {
            TmuxEvent::TabNewFailed(msg) => assert_eq!(msg, "create window failed"),
            other => panic!("expected TabNewFailed, got {:?}", other),
        }
    }
}
