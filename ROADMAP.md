# Keepsh Development Roadmap

This roadmap adapts the eight project phases to the audited ivyTerm codebase, prioritizing a working, secure, persistent remote terminal MVP before polish and packaging.

## Phase 1: Codebase Audit and Baseline (Complete)
- Fork and inspect upstream ivyTerm (`src/application`, `src/ssh.rs`, `src/tmux_api`, `src/tmux_widgets`, `src/config`, `src/keyboard`, `src/settings_window`).
- Catalog reusable components, bugs, panics, and security gaps.
- Install GTK4, Libadwaita, VTE4, OpenSSL, libssh2, and libsecret development libraries.
- Verify clean baseline build (`cargo check`).
- Publish `ARCHITECTURE.md`, `ROADMAP.md`, and `IMPLEMENTATION_PLAN.md`.

## Phase 2: VPS Profiles, Credentials, and VPS Manager UI
- Define `VpsProfile`, `AuthMethod`, `WorkspaceMetadata`, and `ProfileStore` with immutable UUIDs and deterministic tmux session IDs.
- Implement atomic XDG Base Directory persistence (`$XDG_CONFIG_HOME/keepsh/` and `$XDG_DATA_HOME/keepsh/`) with schema versioning and migration hooks.
- Implement Linux Secret Service integration (`libsecret-1`) for SSH passwords and key passphrases without storing plaintext secrets on disk.
- Build `VpsManagerWindow` (launcher window) with:
  - Search and sort (name, last connected, host).
  - Add, edit, duplicate, and remove VPS profiles (local delete does not touch remote tmux).
  - Explicit confirmed "Terminate Remote Workspace" action.
  - Live connection status indicators, last-known or confirmed remote tab counts, and single-click Connect/Resume.
  - Empty, loading, and error states.

## Phase 3: Dedicated Remote Workspaces and Hardened SSH
- Replace local-shell startup (`IvyNormalWindow`) with `VpsManagerWindow` as the primary launcher.
- Bind each `IvyTmuxWindow` strictly to a single `VpsProfile` (1 VPS = 1 workspace; opening an already-open profile focuses its existing window by default, while `Ctrl+Shift+N` opens a second synced view).
- Overhaul `src/ssh/`:
  - OpenSSH `~/.ssh/config` support without panicking when absent or using newer directives.
  - Support SSH Agent, private key file (with optional passphrase), password, and interactive auth.
  - Strict `known_hosts` host key verification (reject changed keys, prompt on unknown keys with SHA-256 fingerprint).
  - Proper IPv4/IPv6 formatting, TCP + handshake timeouts, and configurable SSH keepalive.
  - Never fall back to a local shell on SSH failure.

## Phase 4: Persistent tmux Sessions and Protocol Hardening
- Isolate sessions on dedicated tmux socket `-L keepsh` with deterministic name `keepsh_<id_prefix>`.
- Implement remote preflight check (`tmux -V`, distro detection via `/etc/os-release`, session existence check).
- Harden `src/tmux_api/`:
  - Eliminate all panics on malformed remote output (`parse_layout.rs`, `receive.rs`).
  - Fix SSH EOF busy loop, non-blocking write `WouldBlock` handling, and `${window_flags}` typo.
  - Add POSIX shell escaping and safe tmux quoting/hex encoding to prevent command injection.
  - Support `%window-add`, `%window-close`, `%unlinked-window-close`, `%unlinked-window-add`, `%session-renamed`, and external changes.
  - Initialize new tabs (`Ctrl+Shift+T`) in the active remote pane's working directory (`-c "#{pane_current_path}"`) or profile startup directory.
  - Implement clean detach (`detach-client`) on Save & Exit vs explicit `kill-session` on Terminate Workspace.
  - Detect remote VPS reboot (expected session missing) and offer fresh workspace creation with optional tab-name reconstruction from saved local metadata (without replaying commands).

## Phase 5: Connection Reliability and State Reconciliation
- Implement explicit `ConnectionState` machine (`Disconnected`, `Connecting`, `Authenticating`, `Connected`, `Reconnecting`, `Detached`, `ConnectionFailed`).
- Display non-intrusive status indicator in header bar and dismissible/actionable reconnect banner when disconnected.
- Add bounded exponential backoff automatic reconnection with user Cancel and Reconnect Now actions.
- Reconcile local GTK tabs and split panes against authoritative remote tmux state after reconnect without duplicating sessions or tabs.

## Phase 6: Native Linux Terminal Experience and Settings
- Implement full default Linux terminal shortcut table (`Ctrl+Shift+T/W/N/Q/C/V/F/D/O/R`, `Ctrl+PageUp/PageDown`, `Alt+1..9`, `Ctrl+Plus/Minus/0`, `F11`) while preserving all terminal control keys (`Ctrl+C/D/Z/L/A/E/R`, arrows, F1-F12, Escape, mouse reporting).
- Fix `gtk_key_to_tmux` to use GDK `Key` constants instead of hardcoded X11 keycodes and support F1-F12, Shift+Tab, UTF-8, and modifiers reliably.
- Add terminal search bar (`Ctrl+Shift+F`, next/prev match, case sensitivity, regex toggle).
- Add native `+` New Tab button, minimal workspace menu (Settings, Reconnect, Disconnect, Terminate Workspace, VPS Manager), and optional exit confirmation dialog (default Save & Exit).
- Expand Settings window: font, color scheme presets + custom palette, dark/light/system appearance, cursor shape/blink, scrollback size, SSH keepalive, reconnect settings, exit behavior, and per-VPS overrides.

## Phase 7: Testing, Auditing, and Verification
- Unit tests for profile validation/persistence/migration, deterministic session IDs, shell/tmux escaping, layout parser fuzz/edge cases, protocol parser notifications, key encoding, and reconnect backoff.
- Integration tests against real local `tmux -L keepsh_test` control-mode instances verifying tab persistence, split layouts, detach/reattach, external modifications, and isolated termination (without touching unrelated tmux sessions).
- Security audit of all SSH, tmux, credential, and input validation paths.
- Clean `cargo fmt`, `cargo check`, `cargo test`, and `cargo clippy`.

## Phase 8: Linux Desktop Packaging and Attribution
- Preserve GPL-3.0 license and upstream ivyTerm copyright/attribution (`LICENSE`, `README.md`).
- Update desktop entry (`data/com.keepsh.App.desktop`), AppStream metainfo (`data/com.keepsh.App.metainfo.xml`), scalable SVG icon, Cargo deb/rpm metadata, and Flatpak manifest (with SSH agent, `~/.ssh` read-only/known_hosts, and Secret Service portal permissions documented).
- Document installation, usage, and known tmux/VTE limitations in `README.md`.
