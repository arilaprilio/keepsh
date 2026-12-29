/// Wraps an argument in POSIX shell single quotes so no variable expansion,
/// command substitution, globbing, or word splitting can occur on the remote shell.
pub fn posix_single_quote(arg: &str) -> String {
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Validates a tmux socket or session identifier to strictly safe ASCII characters.
pub fn validate_tmux_identifier(ident: &str) -> Result<(), String> {
    if ident.is_empty() {
        return Err("tmux identifier must not be empty".to_string());
    }
    if ident.len() > 64 {
        return Err("tmux identifier is too long".to_string());
    }
    if ident.starts_with('-') {
        return Err("tmux identifier must not start with '-'".to_string());
    }
    if !ident
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("tmux identifier contains disallowed characters".to_string());
    }
    Ok(())
}

/// Sanitizes an untrusted window title for use in `tmux rename-window`.
/// Strips control characters and escapes tmux double-quote metacharacters.
pub fn escape_tmux_double_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            _ => out.push(ch),
        }
    }
    out
}

/// Encodes arbitrary bytes into chunked hex arguments for `tmux send-keys -H`.
/// Using hex mode avoids tmux parser escaping, quoting, and injection pitfalls.
pub fn encode_tmux_hex_chunks(bytes: &[u8], max_bytes_per_chunk: usize) -> Vec<String> {
    use std::fmt::Write;

    let chunk_size = max_bytes_per_chunk.max(1);
    let mut chunks = Vec::new();
    for slice in bytes.chunks(chunk_size) {
        let mut buf = String::with_capacity(slice.len() * 5);
        for (idx, b) in slice.iter().enumerate() {
            if idx > 0 {
                buf.push(' ');
            }
            let _ = write!(buf, "{:02x}", b);
        }
        chunks.push(buf);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_single_quote_neutralizes_shell_metacharacters() {
        assert_eq!(posix_single_quote("simple"), "'simple'");
        assert_eq!(posix_single_quote("a'b"), "'a'\\''b'");
        assert_eq!(
            posix_single_quote("$(rm -rf /); `id` \"test\""),
            "'$(rm -rf /); `id` \"test\"'"
        );
    }

    #[test]
    fn validate_tmux_identifier_rejects_shell_chars() {
        assert!(validate_tmux_identifier("keepsh_0123456789ab").is_ok());
        assert!(validate_tmux_identifier("keepsh").is_ok());
        assert!(validate_tmux_identifier("-evil").is_err());
        assert!(validate_tmux_identifier("a;id").is_err());
        assert!(validate_tmux_identifier("a b").is_err());
        assert!(validate_tmux_identifier("").is_err());
    }

    #[test]
    fn escape_tmux_title_strips_controls_and_escapes_quotes() {
        assert_eq!(
            escape_tmux_double_quoted("prod\n; kill-server \"$HOME\""),
            "prod; kill-server \\\"\\$HOME\\\""
        );
    }

    #[test]
    fn hex_chunks_encode_utf8_and_control_bytes() {
        let chunks = encode_tmux_hex_chunks("hi\n$".as_bytes(), 2);
        assert_eq!(chunks, vec!["68 69", "0a 24"]);
    }
}
