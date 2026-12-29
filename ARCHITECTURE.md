# Keepsh Architecture

## 1. Philosophy and System Model

Keepsh is a fork of **ivyTerm** (GPL-3.0) refactored from a local-first terminal emulator with ad-hoc tmux attachment into a **remote-first persistent VPS workspace manager** for Linux.

Core invariant:

**One VPS. One Workspace. Unlimited Tabs. Persistent Sessions.**

Mapping between local GUI concepts and remote tmux objects:

| Local Concept | Remote tmux Object | Ownership / Lifetime |
|---|---|---|
| VPS Profile (`VpsProfile`, immutable UUID) | Isolated tmux server socket (`-L keepsh`) + deterministic session name (`keepsh_<id_prefix>`) | Profile stored locally; remote session lives on VPS independently of GUI |
| Dedicated Terminal Window (`VpsWorkspaceWindow` / evolved `IvyTmuxWindow`) | Attached tmux control-mode client (`tmux -L keepsh -2 -C ...`) | 1 window = 1 VPS profile. Closing window detaches client, preserving remote session |
| Native GTK Tab (`AdwTabPage` + `TmuxTopLevel`) | tmux Window (`@<id>`) | Authoritative state from remote tmux; `Ctrl+Shift+T` creates a remote tmux window |
| Split Pane (`TmuxTerminal` wrapping `vte4::Terminal`) | tmux Pane (`%<id>`) | Layout synchronized via tmux layout strings and `%layout-change` notifications |

Local processes are never spawned as a fallback when SSH fails or disconnects.

---

## 2. Upstream ivyTerm Baseline Audit

### 2.1 Reusable Components

The following upstream components are solid and retained with targeted hardening:

1. **Application Shell (`src/application/`)**: `IvyApplication` (`adw::Application` subclass) managing CSS provider, global config, keybindings, and open windows.
2. **tmux Control Mode Engine (`src/tmux_api/`)**:
   - `mod.rs`: `TmuxAPI` managing command/response FIFO queue (`async-channel`), background reader thread (`gio::spawn_blocking`), and main-thread event loop (`glib::spawn_future_local`).
   - `parse_layout.rs`: Parses tmux layout strings (`checksum,WxH,X,Y[...]{...}`) into a flat `Vec<TmuxPane>` tree with `Return` markers.
   - `receive.rs`: Line-oriented tmux control-mode parser (`%output`, `%begin`, `%end`, `%error`, `%layout-change`, `%window-pane-changed`, `%session-window-changed`, `%window-renamed`, `%session-changed`, `%exit`).
   - `send.rs`: Formats and queues tmux control commands (`list-windows`, `capture-pane`, `refresh-client`, `send-keys`, `split-window`, `new-window`, `kill-pane`, `kill-window`, `select-window`, `select-pane`, `rename-window`, `resize-pane`).
3. **tmux GTK4 Widget Hierarchy (`src/tmux_widgets/`)**:
   - `IvyTmuxWindow`: `adw::ApplicationWindow` hosting `adw::TabBar` + `adw::TabView` and dispatching `TmuxEvent` on the GTK main thread.
   - `TmuxTopLevel` + `TopLevelLayout`: Tab root container reconciling `LayoutSync` diffs against existing `TmuxTerminal` widgets without recreating surviving panes.
   - `TmuxContainer` + `TmuxLayout`: Custom GTK4 `LayoutManager` positioning split panes and `TmuxSeparator` handles in exact character-cell coordinates.
   - `TmuxSeparator`: Draggable split divider syncing cell deltas back to `resize-pane`.
   - `TmuxTerminal`: `adw::Bin` wrapping `GtkScrolledWindow` + `vte4::Terminal`, URL regex detection, Ctrl+Click URI open, middle-click paste, and key interception.
4. **Configuration and Settings (`src/config/`, `src/settings_window/`, `src/keyboard/`)**:
   - TOML serialization with `serde` + `toml`, `adw::PreferencesWindow`, customizable GTK `ShortcutTrigger` keybindings.

### 2.2 Upstream Defects, Limitations, and Security Issues Identified

Audit of upstream ivyTerm uncovered the following defects that must be fixed during refactoring:

#### Security Vulnerabilities
1. **No SSH Host Key Verification (`src/ssh.rs`)**: `ssh2::Session::handshake()` completes without checking `known_hosts`. Vulnerable to MITM attacks and silently accepts changed host keys.
2. **Remote Shell Command Injection (`src/tmux_api/mod.rs`)**: `format!("tmux -2 -C new-session -A -s {}", tmux_name)` interpolates `tmux_name` directly into the remote shell string without validation or POSIX single-quote escaping.
3. **tmux Control Command Injection (`src/tmux_api/send.rs`)**: `rename_tab` only escapes `"`, allowing `$()`, backticks, or trailing backslash escapes inside tmux double-quoted strings. `send_quoted_text` does not escape control characters or `#`/`~` edge cases.
4. **Plaintext Password Handling**: Password is passed transiently in memory without Linux Secret Service storage; no private key / passphrase authentication support.
5. **Untrusted Remote Output Panics (`src/tmux_api/parse_layout.rs`, `src/tmux_api/receive.rs`)**: Unchecked slice indexing (`buffer[0]`, `buffer[9..]`, `buffer[22..]`) and `panic!` calls on malformed `%output` octal escapes or layout strings allow a malicious or noisy remote host to crash the local client.

#### Reliability and Protocol Bugs
1. **`~/.ssh/config` Panic (`src/ssh.rs:212`)**: `read_config()` panics if `~/.ssh/config` does not exist or contains directives rejected by `ParseRule::STRICT`.
2. **TCP Connect Infinite Loop (`src/ssh.rs:28`)**: `check_connected` loops indefinitely if `poll.poll` times out with 0 events.
3. **Broken IPv6 Host Parsing (`src/ssh.rs:132`)**: `host.contains(':')` treats IPv6 literals as `host:port`.
4. **SSH EOF Busy Loop (`src/tmux_api/mod.rs:236`)**: `bytes_read < 1` does `continue` instead of treating `0` as EOF (`SshClosed`), spinning CPU when the remote tmux process exits or SSH drops.
5. **Non-blocking SSH Write Loss (`src/tmux_api/send.rs:27`)**: `stdin_stream.write_all()` runs on a non-blocking `ssh2::Session` without retrying `ErrorKind::WouldBlock`, causing dropped commands under load.
6. **`new-window` Format Typo (`src/tmux_api/send.rs:133`)**: Uses `${window_flags}` instead of `#{window_flags}`, breaking flag parsing on newly created tabs.
7. **Missing External Window Notifications (`src/tmux_api/receive.rs`)**: Ignores `%window-add`, `%window-close` (only `%unlinked-window-close` is handled), `%unlinked-window-add`, and `%session-renamed`.
8. **Window Closes on Any Error (`src/tmux_widgets/window/mod.rs`)**: `close_on_error!` closes the entire window immediately on transport error instead of transitioning to a `Reconnecting` / `Disconnected` state.
9. **Abrupt Disconnect Without Clean Detach (`src/tmux_api/mod.rs:34`)**: Dropping `TmuxAPI` kills the SSH transport without sending `detach-client` first.
10. **Keyboard Mapping Bugs (`src/keyboard/mod.rs`)**: Hardcodes X11 evdev keycodes, emits empty strings for F1-F4, and misses Shift+Tab, Backspace/Delete variants, and UTF-8 multibyte keys.
11. **Stale GObject Type Names (`src/tmux_widgets/container/mod.rs:35`)**: `recursive_size_measure` looks up nonexistent `"IvyTerminalContainer"` / `"IvyTerminalCustomTerminal"` types.
12. **Non-Atomic Config Writes (`src/config/mod.rs`)**: Directly truncates `config.toml` via `File::create`, risking corruption on crash; ignores `$XDG_CONFIG_HOME`.

---

## 3. Target Module Architecture

```
src/
├── main.rs                    # Entry point, logging, launches VPS Manager on activate
├── application/               # IvyApplication: window registry (1 window per VPS), CSS, config, profiles
│   ├── mod.rs                 # App lifecycle, single-instance workspace focus, actions
│   ├── imp.rs                 # GObject state: GlobalConfig, ProfileStore, open workspace map
│   ├── config.rs              # Config & profile accessors, theme/color-scheme sync
│   └── style.css              # Native Libadwaita/GTK4 styling
├── config/                    # XDG-compliant atomic TOML persistence with schema versioning
│   ├── mod.rs                 # GlobalConfig (schema_version, terminal, ssh, reconnect, exit, ui)
│   ├── terminal.rs            # TerminalConfig, presets, cursor shape/blink, font, opacity
│   └── tmux.rs                # Tmux/workspace appearance and naming config
├── profiles/                  # VPS profile domain model and atomic persistence
│   ├── mod.rs                 # VpsProfile, AuthMethod, WorkspaceMetadata, validation, deterministic session ID
│   └── store.rs               # Atomic XDG config/data storage, search, sort, duplicate, migrations
├── credentials/               # Secure credential backend (Linux Secret Service via libsecret-1 / fallback)
│   └── mod.rs                 # Store/lookup/delete SSH passwords and key passphrases by profile UUID
├── ssh/                       # Hardened SSH transport, host key verification, probing, keepalive
│   ├── mod.rs                 # SshConnectionParams, SshError, HostKeyStatus, new_session, probe_remote
│   ├── known_hosts.rs         # OpenSSH known_hosts check, fingerprint display, explicit user trust
│   └── shell_escape.rs        # Strict POSIX single-quote escaping and tmux argument quoting
├── tmux_api/                  # Hardened tmux control-mode client over SSH
│   ├── mod.rs                 # TmuxAPI, socket isolation (-L keepsh), attach/create, detach, terminate
│   ├── parse_layout.rs        # Bounds-checked, panic-free tmux layout parser
│   ├── receive.rs             # Panic-free protocol parser (%output, %window-add, %window-close, etc.)
│   └── send.rs                # Safe tmux command builder, WouldBlock write retry, CWD inheritance
├── vps_manager/               # Native GTK4/Libadwaita VPS Manager launcher window
│   ├── mod.rs                 # VpsManagerWindow (search, sort, status badges, open/resume, add/edit/dup/del)
│   ├── imp.rs                 # GObject state
│   └── profile_dialog.rs      # Add/Edit VPS profile modal with validation and auth options
├── tmux_widgets/              # Dedicated VPS workspace terminal window
│   ├── window/                # IvyTmuxWindow refactored into dedicated VPS workspace window
│   │   ├── mod.rs             # Profile binding, header bar, status banner, search bar, menus, tabs
│   │   ├── imp.rs             # Workspace state, ConnectionState, reconnect timer, metadata tracking
│   │   └── tmux.rs            # Event reconciliation, auto-reconnect, missing-session recovery
│   ├── toplevel/              # Tab root & layout reconciliation
│   ├── container/             # Split container & character-cell layout manager
│   ├── separator/             # Draggable split handle
│   └── terminal/              # VTE4 widget, search, font zoom, keyboard forwarding
├── keyboard/                  # Native Linux terminal shortcuts & keyval-based tmux key encoder
│   ├── mod.rs                 # KeyboardAction, Direction, keyval-based gtk_key_to_tmux
│   └── keybindings.rs         # Default Linux shortcuts, customization, collision resolution
├── settings_window/           # Global and workspace settings UI (AdwPreferencesWindow)
├── modals.rs                  # Host key verification, exit/terminate confirmation, auth prompt, rename tab
└── helpers.rs                 # Structured error types, SortedVec, URL regexes
```

---

## 4. Threading and Concurrency Model

- **GTK Main Thread**: Owns all GTK4/Libadwaita/VTE widgets, `IvyApplication`, `VpsManagerWindow`, `IvyTmuxWindow`, and UI state transitions (`ConnectionState`). Never performs blocking network, DNS, SSH, or disk I/O directly.
- **Worker Threads (`gio::spawn_blocking`)**:
  - TCP connect, SSH handshake, known_hosts verification, authentication, and remote tmux preflight checks.
  - Persistent tmux control-mode reader loop (`mio::Poll` + `ssh2::Channel` stdout/stderr).
  - Secret Service lookup/store operations.
  - Atomic file persistence (temp file write + `fsync` + atomic rename).
- **Synchronization Channels**:
  - `async_channel` (`TmuxEvent`) from worker thread to GTK main thread (`glib::spawn_future_local`).
  - `async_channel` (`TmuxCommand`) for correlating tmux control-mode `%begin`/`%end`/`%error` frames.
  - Cancellation tokens (`Arc<AtomicBool>`) to cleanly abort in-flight connect/reconnect loops on user cancel or window close.

---

## 5. Session Persistence and Reconciliation Design

1. **Isolated Socket Namespace**: All managed sessions run on `tmux -L keepsh` so personal user tmux sessions on the default socket are never listed, modified, or terminated.
2. **Deterministic Session Name**: Derived from immutable profile UUID: `keepsh_<first-12-hex-chars-of-uuid>`. Renaming a VPS profile never changes its session identifier.
3. **Preflight Probe on Connect**:
   - Verify `tmux -V` is installed and compatible (tmux >= 2.6 for control mode; warn if < 3.0).
   - If missing, detect `/etc/os-release` and display distro-specific install instructions without running package managers or `sudo`.
   - Check `tmux -L keepsh has-session -t <session_name>`.
   - Distinguish between attaching to an existing live session, creating a first session, and recovering after a remote server reboot (when local metadata expected a live session that no longer exists).
4. **Reconciliation on Reconnect**:
   - On disconnect, keep existing tabs/panes visible in read-only disconnected state with a non-intrusive status banner (`Reconnecting...` / `Disconnected`, plus Cancel and Reconnect Now buttons).
   - On reconnect, query `list-windows` and `list-panes` from the remote tmux server as the authoritative source of truth.
   - Reuse matching tabs (`@window_id`) and panes (`%pane_id`), create newly discovered remote windows/panes, remove closed ones, refresh scrollback via `capture-pane`, and never create duplicate sessions or tabs.
5. **Clean Detach vs Terminate**:
   - Window close / `Ctrl+Shift+Q`: Save local workspace metadata (window size, active tab, tab names), send `detach-client` to tmux control mode, wait briefly for `%exit`, then close SSH cleanly.
   - Explicit Terminate Workspace (confirmed): Run `tmux -L keepsh kill-session -t <session_name>` targeting strictly the application socket and session ID.

---

## 6. Security Architecture

- **Host Key Verification**: Uses `ssh2::Session::known_hosts()` against `~/.ssh/known_hosts`.
  - `CheckResult::Match`: proceed.
  - `CheckResult::NotFound`: display SHA-256 fingerprint dialog for explicit user approval before appending to `known_hosts`.
  - `CheckResult::Mismatch`: hard reject with clear MITM warning; never auto-accept changed keys.
- **Credential Storage**: Uses `libsecret-1` (Linux Secret Service API) keyed by immutable `profile_id` and secret kind (`password` / `passphrase`). Never writes plaintext secrets to TOML or logs.
- **Injection Prevention**:
  - Strict validation of profile hostnames, ports, usernames, and session names.
  - POSIX shell single-quote escaping (`'...'` with `'\''`) for all remote command arguments.
  - Safe tmux argument encoding (using `send-keys -H` hex bytes for arbitrary text/paste where appropriate, and proper tmux quoting/stripping of control characters for window titles).
  - Never executes commands derived from remote terminal output.
