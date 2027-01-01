mod keybindings;

use gtk4::gdk::{Key, ModifierType};
pub use keybindings::{check_keybinding_match, Keybinding, Keybindings};

#[derive(Clone, PartialEq, Eq, Debug, Copy)]
pub enum Direction {
    Left,
    Up,
    Right,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Copy)]
pub enum KeyboardAction {
    TabNew,
    TabClose,
    TabRename,
    PrevTab,
    NextTab,
    SelectTab(u8),
    NewWorkspaceWindow,
    SaveAndExit,
    Reconnect,
    SearchTerminal,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleFullscreen,
    /// `true` = split horizontally (top/bottom, tmux -v); `false` = split vertically (left/right, tmux -h).
    PaneSplit(bool),
    PaneClose,
    MoveFocus(Direction),
    ToggleZoom,
    CopySelected,
    PasteClipboard,
    OpenEditorCwd,
    ClearScrollback,
    ScrollToBottom,
}

/// Encodes a GTK4 key press into hex byte arguments appended to a `tmux send-keys -H` command.
/// Uses GDK `Key` constants so mappings work identically on X11 and Wayland.
pub fn gtk_key_to_tmux(cmd: &mut String, _keycode: u32, keyval: Key, state: ModifierType) -> bool {
    use std::fmt::Write;

    let push_bytes = |cmd: &mut String, bytes: &[u8]| {
        for &b in bytes {
            let _ = write!(cmd, " {:02x}", b);
        }
    };

    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.contains(ModifierType::ALT_MASK);
    let shift = state.contains(ModifierType::SHIFT_MASK);

    // Modifier-only keys produce no terminal input.
    if matches!(
        keyval,
        Key::Shift_L
            | Key::Shift_R
            | Key::Control_L
            | Key::Control_R
            | Key::Alt_L
            | Key::Alt_R
            | Key::Super_L
            | Key::Super_R
            | Key::Meta_L
            | Key::Meta_R
            | Key::Caps_Lock
            | Key::Num_Lock
            | Key::Scroll_Lock
            | Key::ISO_Level3_Shift
    ) {
        return false;
    }

    let xterm_mod = {
        let mut m = 0u8;
        if shift {
            m += 1;
        }
        if alt {
            m += 2;
        }
        if ctrl {
            m += 4;
        }
        if m > 0 {
            Some(m + 1)
        } else {
            None
        }
    };

    // Special keys first.
    match keyval {
        Key::Return | Key::KP_Enter => {
            if alt {
                push_bytes(cmd, b"\x1b");
            }
            push_bytes(cmd, b"\r");
            return true;
        }
        Key::BackSpace => {
            if alt {
                push_bytes(cmd, b"\x1b");
            }
            push_bytes(cmd, if ctrl { b"\x08" } else { b"\x7f" });
            return true;
        }
        Key::Tab | Key::KP_Tab => {
            if alt {
                push_bytes(cmd, b"\x1b");
            }
            push_bytes(cmd, if shift { b"\x1b[Z" } else { b"\t" });
            return true;
        }
        Key::ISO_Left_Tab => {
            push_bytes(cmd, b"\x1b[Z");
            return true;
        }
        Key::Escape => {
            push_bytes(cmd, b"\x1b");
            return true;
        }
        Key::Up | Key::KP_Up => {
            push_csi_letter(cmd, xterm_mod, b'A');
            return true;
        }
        Key::Down | Key::KP_Down => {
            push_csi_letter(cmd, xterm_mod, b'B');
            return true;
        }
        Key::Right | Key::KP_Right => {
            push_csi_letter(cmd, xterm_mod, b'C');
            return true;
        }
        Key::Left | Key::KP_Left => {
            push_csi_letter(cmd, xterm_mod, b'D');
            return true;
        }
        Key::Home | Key::KP_Home => {
            push_csi_letter(cmd, xterm_mod, b'H');
            return true;
        }
        Key::End | Key::KP_End => {
            push_csi_letter(cmd, xterm_mod, b'F');
            return true;
        }
        Key::Insert | Key::KP_Insert => {
            push_csi_tilde(cmd, xterm_mod, 2);
            return true;
        }
        Key::Delete | Key::KP_Delete => {
            push_csi_tilde(cmd, xterm_mod, 3);
            return true;
        }
        Key::Page_Up | Key::KP_Page_Up => {
            push_csi_tilde(cmd, xterm_mod, 5);
            return true;
        }
        Key::Page_Down | Key::KP_Page_Down => {
            push_csi_tilde(cmd, xterm_mod, 6);
            return true;
        }
        Key::F1 => {
            push_ss3_or_csi(cmd, xterm_mod, b'P');
            return true;
        }
        Key::F2 => {
            push_ss3_or_csi(cmd, xterm_mod, b'Q');
            return true;
        }
        Key::F3 => {
            push_ss3_or_csi(cmd, xterm_mod, b'R');
            return true;
        }
        Key::F4 => {
            push_ss3_or_csi(cmd, xterm_mod, b'S');
            return true;
        }
        Key::F5 => {
            push_csi_tilde(cmd, xterm_mod, 15);
            return true;
        }
        Key::F6 => {
            push_csi_tilde(cmd, xterm_mod, 17);
            return true;
        }
        Key::F7 => {
            push_csi_tilde(cmd, xterm_mod, 18);
            return true;
        }
        Key::F8 => {
            push_csi_tilde(cmd, xterm_mod, 19);
            return true;
        }
        Key::F9 => {
            push_csi_tilde(cmd, xterm_mod, 20);
            return true;
        }
        Key::F10 => {
            push_csi_tilde(cmd, xterm_mod, 21);
            return true;
        }
        Key::F11 => {
            push_csi_tilde(cmd, xterm_mod, 23);
            return true;
        }
        Key::F12 => {
            push_csi_tilde(cmd, xterm_mod, 24);
            return true;
        }
        _ => {}
    }

    if let Some(ch) = keyval.to_unicode() {
        if alt {
            push_bytes(cmd, b"\x1b");
        }

        if ctrl {
            if ch == ' ' || ch == '@' || ch == '2' {
                push_bytes(cmd, &[0x00]);
                return true;
            }
            if ch == '[' || ch == '3' {
                push_bytes(cmd, &[0x1b]);
                return true;
            }
            if ch == '\\' || ch == '4' {
                push_bytes(cmd, &[0x1c]);
                return true;
            }
            if ch == ']' || ch == '5' {
                push_bytes(cmd, &[0x1d]);
                return true;
            }
            if ch == '^' || ch == '6' {
                push_bytes(cmd, &[0x1e]);
                return true;
            }
            if ch == '_' || ch == '/' || ch == '7' {
                push_bytes(cmd, &[0x1f]);
                return true;
            }
            if ch.is_ascii() {
                let code = (ch as u8) & 0x1f;
                push_bytes(cmd, &[code]);
                return true;
            }
        }

        let mut utf8_buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut utf8_buf);
        push_bytes(cmd, encoded.as_bytes());
        return true;
    }

    false
}

fn push_csi_letter(cmd: &mut String, xterm_mod: Option<u8>, letter: u8) {
    let seq = if let Some(m) = xterm_mod {
        format!("\x1b[1;{}{}", m, letter as char)
    } else {
        format!("\x1b[{}", letter as char)
    };
    push_hex(cmd, seq.as_bytes());
}

fn push_ss3_or_csi(cmd: &mut String, xterm_mod: Option<u8>, letter: u8) {
    let seq = if let Some(m) = xterm_mod {
        format!("\x1b[1;{}{}", m, letter as char)
    } else {
        format!("\x1bO{}", letter as char)
    };
    push_hex(cmd, seq.as_bytes());
}

fn push_csi_tilde(cmd: &mut String, xterm_mod: Option<u8>, code: u8) {
    let seq = if let Some(m) = xterm_mod {
        format!("\x1b[{};{}~", code, m)
    } else {
        format!("\x1b[{}~", code)
    };
    push_hex(cmd, seq.as_bytes());
}

fn push_hex(cmd: &mut String, bytes: &[u8]) {
    use std::fmt::Write;
    for &b in bytes {
        let _ = write!(cmd, " {:02x}", b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_ctrl_c_and_navigation_keys() {
        let mut cmd = String::from("send-keys -t %1 -H");
        assert!(gtk_key_to_tmux(
            &mut cmd,
            0,
            Key::c,
            ModifierType::CONTROL_MASK
        ));
        assert_eq!(cmd, "send-keys -t %1 -H 03");

        let mut up = String::from("send-keys -t %1 -H");
        assert!(gtk_key_to_tmux(&mut up, 0, Key::Up, ModifierType::empty()));
        assert_eq!(up, "send-keys -t %1 -H 1b 5b 41");

        let mut f1 = String::from("send-keys -t %1 -H");
        assert!(gtk_key_to_tmux(&mut f1, 0, Key::F1, ModifierType::empty()));
        assert_eq!(f1, "send-keys -t %1 -H 1b 4f 50");

        let mut utf8 = String::from("send-keys -t %1 -H");
        assert!(gtk_key_to_tmux(
            &mut utf8,
            0,
            Key::eacute,
            ModifierType::empty()
        ));
        assert_eq!(utf8, "send-keys -t %1 -H c3 a9");
    }

    #[test]
    fn ignores_bare_modifier_keys() {
        let mut cmd = String::from("send-keys -t %1 -H");
        assert!(!gtk_key_to_tmux(
            &mut cmd,
            0,
            Key::Control_L,
            ModifierType::empty()
        ));
    }
}
