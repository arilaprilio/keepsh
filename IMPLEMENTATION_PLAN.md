# Keepsh Implementation Plan

This document details concrete implementation tasks, file-level changes, data schemas, and verification steps for each phase.

---

## 1. Crate Dependencies (`Cargo.toml`)

Keep dependencies minimal and native:
- Existing: `async-channel`, `const_format`, `dirs`, `enumflags2`, `env_logger`, `glib`, `gtk4`, `libadwaita`, `log`, `mio`, `serde`, `ssh2`, `ssh2-config`, `thiserror`, `toml`, `vmap`, `vte4`.
- Additions:
  - `uuid = { version = "1", features = ["v4", "serde"] }` for immutable VPS profile IDs.
  - `sha2 = "0.10"` + `base64 = "0.22"` for standard OpenSSH `SHA256:...` host key fingerprint formatting.
  - `libc` (already transitive, declare explicitly if needed) and `pkg-config` in `build-dependencies` to link `libsecret-1` directly via a compact safe FFI wrapper in `src/credentials/mod.rs` (avoids pulling in Tokio or D-Bus crates).

---

## 2. Data Models and Local Persistence

### 2.1 XDG Paths
- Config directory: `$XDG_CONFIG_HOME/keepsh/` (fallback `~/.config/keepsh/`)
  - `config.toml`: Global application preferences (`schema_version = 1`).
  - `profiles.toml`: Saved VPS profiles (`schema_version = 1`).
- Data directory: `$XDG_DATA_HOME/keepsh/` (fallback `~/.local/share/keepsh/`)
  - `workspaces.toml`: Non-authoritative local workspace metadata (last window dimensions, last selected tab ID, last known tab names/count, whether a session was previously active for reboot detection).
- All writes use atomic `write_temp -> sync_all -> rename` in the same directory so crashes never leave half-written TOML files.

### 2.2 `VpsProfile` Schema (`src/profiles/mod.rs`)
```rust
pub struct VpsProfile {
    pub id: Uuid,                            // Immutable unique ID
    pub name: String,                        // Display name
    pub host: String,                        // Hostname, IPv4, IPv6, or SSH alias
    pub port: u16,                           // Default 22
    pub username: String,                    // SSH username (optional if ssh_config_alias provides it)
    pub auth_method: AuthMethod,             // SshAgent | PrivateKey | Password | Auto
    pub private_key_path: Option<String>,    // Path to private key (never key contents)
    pub ssh_config_alias: Option<String>,    // Optional ~/.ssh/config Host alias
    pub startup_directory: Option<String>,   // Remote startup working directory
    pub color_scheme: Option<String>,        // Optional per-VPS scheme override
    pub accent_color: Option<String>,        // Optional hex accent / tag color
    pub icon_name: Option<String>,           // Optional symbolic icon name
    pub last_connected: Option<i64>,         // Unix timestamp (UTC seconds)
    pub preferences: WorkspacePreferences,   // Per-VPS font/scrollback/keepalive overrides
}
```
- Deterministic tmux socket: `keepsh` (passed via `-L keepsh`).
- Deterministic tmux session name: `format!("keepsh_{}", &id.simple().to_string()[..12])` (strictly `[a-z0-9_]` characters, immune to profile renames and shell metacharacters).

---

## 3. SSH and Host Key Verification (`src/ssh/`)

1. **`shell_escape.rs`**:
   - `posix_single_quote(s: &str) -> String`: wraps in `'...'`, replacing `'` with `'\''`.
   - `validate_session_name(s: &str) -> Result<(), SshError>`: enforces ASCII `[a-zA-Z0-9_-]`.
   - `validate_profile_input(profile: &VpsProfile) -> Result<(), String>`: rejects control chars, whitespace in host/username, invalid ports.
2. **`known_hosts.rs`**:
   - Loads `~/.ssh/known_hosts` (creates `~/.ssh` with `0700` only when user explicitly approves saving a new key).
   - Computes OpenSSH `SHA256:<base64>` fingerprint from `session.host_key()`.
   - Returns `HostKeyVerification::{Matched, Unknown { host, port, key_type, fingerprint, raw_key }, Mismatched { host, port, key_type, fingerprint }}`.
   - `Mismatched` is always rejected; `Unknown` pauses connection and prompts the user via modal dialog on the GTK main thread before writing to `known_hosts` and retrying.
3. **`mod.rs`**:
   - Merges `VpsProfile` with optional `~/.ssh/config` (`ParseRule::ALLOW_UNKNOWN_FIELDS`, gracefully ignoring missing file).
   - Uses `TcpStream::connect_timeout` with resolved `SocketAddr` list (handles IPv4 and IPv6 cleanly) before converting to `mio::net::TcpStream` for non-blocking tmux control-mode I/O.
   - Configures `session.set_timeout(...)` during handshake/auth and `session.set_keepalive(true, keepalive_secs)` after auth.
   - Supports auth methods: Agent, PrivateKey (with optional passphrase from Secret Service or prompt), Password (from Secret Service or prompt), Keyboard-Interactive fallback.
   - Provides `probe_remote_tmux(session, socket, session_name)` returning `RemoteTmuxProbe { version, has_session, window_count, os_pretty_name, os_id }`.

---

## 4. tmux Control Mode Hardening (`src/tmux_api/`)

1. **Socket Isolation & Startup**:
   - Remote command: `tmux -L keepsh -2 -C new-session -A -s 'keepsh_<id>'` (plus optional `-c '<startup_dir>'` when creating a new session).
   - Clean detach method: `tmux.detach_client()` sends `detach-client\n` and flushes before SSH shutdown.
   - Explicit terminate helper: runs `tmux -L keepsh kill-session -t 'keepsh_<id>'` over a short-lived SSH exec channel, leaving all other tmux servers/sessions untouched.
2. **Protocol Parser (`receive.rs`, `parse_layout.rs`)**:
   - Replace all unchecked indexing and `panic!` with bounds-checked helpers returning `Result<_, TmuxError>` or safely skipping malformed lines with `log::warn!`.
   - Fix `parse_escaped_output` to validate octal digits `b'0'..=b'7'` before decoding; pass through literal bytes otherwise.
   - Handle `%window-add @id`, `%unlinked-window-add @id`, `%window-close @id`, `%unlinked-window-close @id`, `%session-renamed`, `%pane-mode-changed`.
   - When `%window-add` arrives for an unknown window (created externally), trigger a `list-windows` refresh (`TmuxCommand::SyncWindows`) so the GUI adds the new tab automatically.
   - Treat `bytes_read == 0` from SSH stdout as EOF -> emit `TmuxEvent::Disconnected(reason)` instead of busy-looping.
3. **Command Sending (`send.rs`)**:
   - Fix `TabNew` command to `new-window -P -c "#{pane_current_path}" -F "#{window_id} #{window_layout} #{window_visible_layout} #{window_flags} #{window_name}"` (fixing `${window_flags}` typo and inheriting active pane CWD).
   - Add retry loop on `ErrorKind::WouldBlock` with short sleep/yield and bounded timeout when writing to non-blocking `ssh2::Stream`.
   - Encode clipboard paste via `send-keys -t %<id> -H <hex bytes>` (chunked to safe line lengths, with optional bracketed paste wrapper) to completely eliminate tmux double-quote parsing and injection bugs!
   - Sanitize `rename-window` titles by stripping control chars (`\n`, `\r`, `\0`) and escaping `\`, `"`, `$`, `;` safely.

---

## 5. Workspace Window, Reconnect, and Native UX (`src/tmux_widgets/`, `src/vps_manager/`, `src/keyboard/`)

1. **VPS Manager (`src/vps_manager/`)**:
   - Header bar with search toggle, sort dropdown, Preferences button, and `+ Add VPS` primary action.
   - Scrollable `adw::PreferencesPage` / `gtk4::ListBox` of server cards showing display name, host/port/user, connection status pill, confirmed or last-known tab count, primary `Connect` / `Resume` button, and secondary menu (`Edit`, `Duplicate`, `New Window`, `Terminate Remote Workspace`, `Delete Profile`).
   - Full empty state (`adw::StatusPage`), loading indicator during background status probe, and inline error banners.
2. **Dedicated Workspace Window (`src/tmux_widgets/window/`)**:
   - Window title: `<VPS Name> - Terminal`.
   - Header bar: native `adw::TabBar` with `+` new tab button, subtle connection status dot/label, and minimal menu button (Search, New Window for this VPS, Reconnect, Disconnect, Terminate Workspace, VPS Manager, Settings).
   - Inline `adw::Banner` when state is `Connecting`, `Reconnecting`, `Disconnected`, `ConnectionFailed`, or when a remote server reboot cleared the previous tmux session (offering `Start New Session` or `Restore Tab Names`).
   - Collapsible `gtk4::SearchBar` above `TabView` wired to `vte4::Terminal::search_set_regex` / `search_find_previous` / `search_find_next`.
   - Bounded exponential backoff reconnection (2s, 4s, 8s, 16s, capped at 30s) with cancel support and clean reconciliation on reconnect.
   - Exit handling: default Save & Exit (detach without terminating), configurable optional exit dialog (`Save & Exit`, `Terminate Workspace`, `Cancel`).
3. **Keyboard Shortcuts (`src/keyboard/`)**:
   - Rewrite `gtk_key_to_tmux` using `gtk4::gdk::Key` constants (`Key::Up`, `Key::F1`..`Key::F12`, `Key::ISO_Left_Tab`, `Key::BackSpace`, `Key::Return`, UTF-8 bytes) so all terminal apps (`vim`, `nvim`, `htop`, `btop`, `fzf`, `nano`, `less`) work across X11 and Wayland.
   - Add all required default shortcuts:
     - `Ctrl+Shift+T` (New remote tab), `Ctrl+Shift+W` (Close tab with optional confirm), `Ctrl+Shift+N` (New window for current VPS), `Ctrl+Shift+Q` (Save & Exit)
     - `Ctrl+Shift+C` / `Ctrl+Shift+V` (Copy / Paste), `Ctrl+Shift+F` (Search)
     - `Ctrl+Shift+D` (Split vertically), `Ctrl+Shift+O` (Split horizontally)
     - `Ctrl+PageUp` / `Ctrl+PageDown` (Prev / Next tab), `Alt+1`..`Alt+9` (Select tab 1..9)
     - `Ctrl+Shift+R` (Reconnect)
     - `Ctrl+Plus` / `Ctrl+Minus` / `Ctrl+0` (Font zoom in/out/reset), `F11` (Fullscreen)

---

## 6. Verification Plan

After each phase:
1. `cargo fmt --check`
2. `cargo check`
3. `cargo test` (unit tests + live tmux control-mode integration tests)
4. `cargo clippy -- -D warnings` (or zero new warnings)
5. Binary execution smoke test and acceptance criteria verification against real tmux sessions.
