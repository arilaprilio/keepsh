use enumflags2::{BitFlag, BitFlags};
use gtk4::Orientation;
use log::debug;

use crate::helpers::TmuxError;

use super::{LayoutFlags, LayoutSync, Rectangle, TmuxPane};

/// Bounds-checked, panic-free parser for tmux control-mode window layout lines:
/// `@<id> <layout> <visible_layout> <flags>[ <window_name>]`
pub fn parse_tmux_layout(buffer: &[u8]) -> Result<LayoutSync, TmuxError> {
    if buffer.is_empty() {
        return Err(TmuxError::MalformedLayout("empty layout line".into()));
    }

    debug!("Parsing layout: {}", String::from_utf8_lossy(buffer));

    let buffer = buffer.strip_prefix(b"@").unwrap_or(buffer);
    let (tab_id, bytes_read) = read_first_u32(buffer)
        .ok_or_else(|| TmuxError::MalformedLayout("missing window id".into()))?;
    let buffer = advance_after_delim(buffer, bytes_read, b' ')?;

    let space_pos = read_until_char(buffer, b' ');
    let real_hierarchy = parse_layout_root(&buffer[..space_pos])?;
    let buffer = advance_after_delim(buffer, space_pos, b' ')?;

    let space_pos = read_until_char(buffer, b' ');
    let visible_hierarchy = parse_layout_root(&buffer[..space_pos])?;
    let buffer = advance_after_delim(buffer, space_pos, b' ')?;

    let space_pos = read_until_char(buffer, b' ');
    let flags = parse_flags(&buffer[..space_pos]);

    let name = if buffer.len() > space_pos {
        let name_bytes = &buffer[space_pos + 1..];
        let raw_name = String::from_utf8_lossy(name_bytes).into_owned();
        let cleaned: String = raw_name.chars().filter(|c| !c.is_control()).collect();
        Some(cleaned)
    } else {
        None
    };

    Ok(LayoutSync {
        tab_id,
        layout: real_hierarchy,
        visible_layout: visible_hierarchy,
        flags,
        name,
    })
}

#[inline]
fn advance_after_delim(buffer: &[u8], pos: usize, delim: u8) -> Result<&[u8], TmuxError> {
    if pos >= buffer.len() || buffer[pos] != delim {
        return Err(TmuxError::MalformedLayout(format!(
            "expected delimiter '{}'",
            delim as char
        )));
    }
    Ok(&buffer[pos + 1..])
}

#[inline]
fn parse_flags(buffer: &[u8]) -> BitFlags<LayoutFlags> {
    let mut flags = LayoutFlags::empty();
    for &byte in buffer {
        match byte {
            b'*' => flags |= LayoutFlags::HasFocus,
            b'Z' => flags |= LayoutFlags::IsZoomed,
            _ => {}
        }
    }
    flags
}

fn parse_layout_root(buffer: &[u8]) -> Result<Vec<TmuxPane>, TmuxError> {
    let comma = read_until_char(buffer, b',');
    if comma >= buffer.len() {
        return Err(TmuxError::MalformedLayout(
            "missing checksum comma in layout".into(),
        ));
    }
    let body = &buffer[comma + 1..];
    let mut hierarchy = Vec::new();
    parse_layout_recursive(body, &mut hierarchy, 0)?;
    if hierarchy.is_empty() {
        return Err(TmuxError::MalformedLayout(
            "layout contains no panes".into(),
        ));
    }
    Ok(hierarchy)
}

fn parse_layout_recursive(
    mut buffer: &[u8],
    hierarchy: &mut Vec<TmuxPane>,
    nested: u32,
) -> Result<(), TmuxError> {
    if nested > 64 {
        return Err(TmuxError::MalformedLayout("layout nesting too deep".into()));
    }

    loop {
        let (width, n) = read_first_u32(buffer)
            .ok_or_else(|| TmuxError::MalformedLayout("missing pane width".into()))?;
        buffer = advance_after_delim(buffer, n, b'x')?;

        let (height, n) = read_first_u32(buffer)
            .ok_or_else(|| TmuxError::MalformedLayout("missing pane height".into()))?;
        buffer = advance_after_delim(buffer, n, b',')?;

        let (x, n) = read_first_u32(buffer)
            .ok_or_else(|| TmuxError::MalformedLayout("missing pane x".into()))?;
        buffer = advance_after_delim(buffer, n, b',')?;

        let (y, n) = read_first_u32(buffer)
            .ok_or_else(|| TmuxError::MalformedLayout("missing pane y".into()))?;
        buffer = &buffer[n..];

        let allocation = Rectangle {
            x: x as i32,
            y: y as i32,
            width: width as i32,
            height: height as i32,
        };

        let Some(&next_byte) = buffer.first() else {
            return Err(TmuxError::MalformedLayout(
                "unexpected end of pane spec".into(),
            ));
        };

        if next_byte == b',' {
            buffer = &buffer[1..];
            let (pane_id, n) = read_first_u32(buffer)
                .ok_or_else(|| TmuxError::MalformedLayout("missing pane id".into()))?;
            hierarchy.push(TmuxPane::Terminal(pane_id, allocation));
            buffer = &buffer[n..];
        } else if next_byte == b'[' || next_byte == b'{' {
            let (orientation, open, close) = if next_byte == b'[' {
                (Orientation::Vertical, b'[', b']')
            } else {
                (Orientation::Horizontal, b'{', b'}')
            };
            hierarchy.push(TmuxPane::Container(orientation, allocation));

            let close_pos = find_closing_bracket(buffer, open, close)?;
            parse_layout_recursive(&buffer[1..close_pos], hierarchy, nested + 1)?;
            hierarchy.push(TmuxPane::Return);

            buffer = &buffer[close_pos + 1..];
        } else {
            return Err(TmuxError::MalformedLayout(format!(
                "unexpected token '{}' in layout",
                next_byte as char
            )));
        }

        if buffer.is_empty() {
            break;
        }
        if buffer[0] != b',' {
            return Err(TmuxError::MalformedLayout(
                "expected ',' between sibling panes".into(),
            ));
        }
        buffer = &buffer[1..];
    }

    Ok(())
}

#[inline]
pub fn read_first_u32(buffer: &[u8]) -> Option<(u32, usize)> {
    let mut i = 0;
    let mut number: u32 = 0;

    while i < buffer.len() && buffer[i].is_ascii_digit() {
        number = number
            .saturating_mul(10)
            .saturating_add((buffer[i] - b'0') as u32);
        i += 1;
    }
    if i == 0 {
        None
    } else {
        Some((number, i))
    }
}

#[inline]
pub fn read_until_char(buffer: &[u8], c: u8) -> usize {
    buffer.iter().position(|&b| b == c).unwrap_or(buffer.len())
}

#[inline]
pub fn find_closing_bracket(buffer: &[u8], open: u8, close: u8) -> Result<usize, TmuxError> {
    let mut nested = 0u32;
    for (i, &b) in buffer.iter().enumerate() {
        if b == open {
            nested += 1;
        } else if b == close {
            if nested == 0 {
                return Err(TmuxError::MalformedLayout(
                    "unmatched closing bracket".into(),
                ));
            }
            nested -= 1;
            if nested == 0 {
                return Ok(i);
            }
        }
    }
    Err(TmuxError::MalformedLayout(
        "unclosed container bracket in layout".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_complex_nested_layout_with_name() {
        let line = b"@3 a705,80x31,0,0[80x15,0,0,0,80x15,0,16{40x15,0,16,1,39x15,41,16,2}] a85f,80x31,0,0,2 *Z Docker Logs";
        let parsed = parse_tmux_layout(line).unwrap();
        assert_eq!(parsed.tab_id, 3);
        assert!(parsed.flags.contains(LayoutFlags::HasFocus));
        assert!(parsed.flags.contains(LayoutFlags::IsZoomed));
        assert_eq!(parsed.name.as_deref(), Some("Docker Logs"));
        assert_eq!(parsed.visible_layout.len(), 1);
    }

    #[test]
    fn malformed_remote_layouts_return_err_without_panicking() {
        for bad in [
            &b""[..],
            b"@",
            b"@1 badlayout",
            b"@1 a705,80x31,0,0[80x15,0,0,0 a85f,80x31,0,0,2 *",
            b"@1 a705,80x31,0,0, a85f,80x31,0,0,2 *",
        ] {
            assert!(parse_tmux_layout(bad).is_err());
        }
    }
}
