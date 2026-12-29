# Keepsh

**Native Linux persistent SSH and `tmux` terminal workspace for VPS servers.**

Built with Rust, GTK4, Libadwaita, VTE4, SSH, and `tmux` control mode. Forked from [ivyTerm](https://github.com/Tomiyou/ivyterm).

**One VPS. One Workspace. Unlimited Tabs. Persistent Sessions.**

---

## Why Keepsh

Standard SSH terminals tie every tab to an ephemeral connection. Close your laptop, lose Wi-Fi, or restart your desktop, and every running log tail, editor, or build session disappears unless you manually juggle `tmux` commands across every server.

Keepsh turns `tmux` control mode into a native Linux desktop workspace:

- **VPS Manager Launcher**: Save, search, sort, edit, duplicate, probe, and organize all your servers from one native GTK4 window. Removing a local profile never terminates remote sessions on the server.
- **Dedicated Per-VPS Windows**: Every workspace window belongs to one server. Opening a new tab (`Ctrl+Shift+T` or `+`) creates a persistent remote `tmux` window on that server (optionally inheriting the active pane's remote working directory). Local shells are never spawned as a fallback.
- **Two-Tier Workspace Chrome & Multi-Tab Navigation**:
  - Top bar displays the VPS name, `user@host` endpoint, live connection status badge, search toggle, and workspace menu.
  - Full-width tab strip below gives tabs the entire window width with `<` / `>` step buttons, mouse-wheel tab switching, `+` new tab button, and a searchable `Tabs (N)` switcher popover for jumping directly to any tab when many tabs are open.
- **Isolated Persistent `tmux` Sessions**: Managed workspaces run on a dedicated `tmux` socket (`tmux -L keepsh`) using deterministic session names derived from each profile's immutable UUID (`keepsh_<12hex>`). Renaming a profile never breaks session persistence, and unrelated personal `tmux` sessions on the server are never touched.
- **Safe Detach by Default**: Closing a window performs a clean `detach-client` so shells, editors (Vim, Neovim, Nano), monitors (`htop`, `btop`), Docker logs, and builds continue running on the VPS. Permanently killing a remote workspace requires explicit confirmation via **Terminate Remote Workspace**.
- **SSH Security & Persistent Credentials**:
  - Verifies server host keys against `~/.ssh/known_hosts` with SHA-256 fingerprints, prompts on first connection, and blocks connections when a host key changes.
  - Supports `~/.ssh/config`, SSH Agent, private key files (with passphrases), and password / keyboard-interactive authentication.
  - Stores saved passwords and passphrases via **Linux Secret Service (`libsecret-1`)** when a keyring daemon (GNOME Keyring, KWallet) is active, and automatically falls back to an **AES-256-GCM encrypted local vault** (`~/.local/share/keepsh/credentials.vault`, file mode `0600`) when no keyring daemon is available (such as WSL2 or minimal window managers). Plaintext passwords are never written to config files.
- **Connection Recovery**: Uses SSH keepalive and bounded exponential backoff auto-reconnect. On reconnect, existing tabs and split layouts reconcile cleanly without duplicates. If the remote VPS rebooted and the previous session is gone, Keepsh notifies you clearly and lets you optionally recreate previous tab titles as fresh empty shells.
- **Native Customization & WSLg Support**: Live-applying Preferences for System/Light/Dark appearance, terminal color presets, fonts, cursor shape/blink, scrollback, opacity, and custom keybindings, plus per-VPS overrides. Automatically configures X11/Cairo defaults on WSLg when environment overrides are unset.

---

## Default Keyboard Shortcuts

All shortcuts can be customized in **Preferences > Keybindings**.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+T` | New persistent tab on current VPS |
| `Ctrl+Shift+W` | Close current tab |
| `Ctrl+Shift+N` | Open another window for current VPS |
| `Ctrl+Shift+Q` | Save and exit (detach remote session) |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy selection / Paste clipboard |
| `Ctrl+Shift+F` | Search terminal output |
| `Ctrl+Shift+D` / `Ctrl+Shift+O` | Split pane vertically / horizontally |
| `Ctrl+Shift+K` | Close current split pane |
| `Ctrl+Shift+X` | Toggle zoom for active pane |
| `Alt+Arrow Keys` | Move focus between split panes |
| `Ctrl+Page Up` / `Ctrl+Page Down` | Previous / Next tab |
| `Alt+1` .. `Alt+9` | Jump to tab 1..9 |
| `Ctrl+Alt+A` | Rename current tab |
| `Ctrl+Shift+R` | Reconnect to VPS |
| `Ctrl+Shift+H` | Clear scrollback |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom in / Zoom out / Reset font size |
| `F11` | Toggle fullscreen |
| `Ctrl+F` (in VPS Manager) | Filter saved servers |

---

## Requirements

### Local Machine (Build & Runtime)

- Rust toolchain (stable, `cargo`)
- GTK4 (`>= 4.10`), Libadwaita (`>= 1.4`), VTE4 (`vte-2.91-gtk4`)
- OpenSSL (`libssl` / `libcrypto`), `libssh2`, and `libsecret-1`

#### Ubuntu / Debian

```bash
sudo apt update
sudo apt install -y build-essential pkg-config \
  libgtk-4-dev libadwaita-1-dev libvte-2.91-gtk4-dev \
  libssl-dev libssh2-1-dev libsecret-1-dev
```

#### Fedora

```bash
sudo dnf install -y gcc pkgconf-pkg-config \
  gtk4-devel libadwaita-devel vte291-gtk4-devel \
  openssl-devel libssh2-devel libsecret-devel
```

#### Arch Linux

```bash
sudo pacman -S --needed base-devel pkgconf \
  gtk4 libadwaita vte4 openssl libssh2 libsecret
```

### Remote VPS Servers

- OpenSSH server (including modern OpenSSH 9.6+ with `kex-strict`)
- `tmux` `2.6+` (`3.2+` recommended)

If `tmux` is not installed on a server, Keepsh detects the remote Linux distribution and displays the appropriate install command without modifying the server automatically.

---

## Building and Installing

```bash
git clone https://github.com/arilaprilio/keepsh.git
cd keepsh
cargo build --release
```

Run directly:

```bash
./target/release/keepsh
```

Install the binary, desktop entry, and icon for the current user:

```bash
install -Dm755 target/release/keepsh ~/.local/bin/keepsh
install -Dm644 data/com.keepsh.App.desktop ~/.local/share/applications/com.keepsh.App.desktop
install -Dm644 data/com.keepsh.App.svg ~/.local/share/icons/hicolor/scalable/apps/com.keepsh.App.svg
```

Prebuilt `.deb`, `.rpm`, and `.tar.gz` packages are published on [GitHub Releases](https://github.com/arilaprilio/keepsh/releases) on every `v*` tag via GitHub Actions. See [INSTALL.md](INSTALL.md) for local packaging instructions.

---

## Configuration and Data Paths

Keepsh follows the XDG Base Directory Specification:

- **Global configuration**: `~/.config/keepsh/config.toml`
- **Saved VPS profiles & workspace metadata**: `~/.config/keepsh/profiles.toml`
- **Encrypted local credential vault (fallback when Secret Service is unavailable)**: `~/.local/share/keepsh/credentials.vault` (mode `0600`)
- **SSH host verification**: `~/.ssh/known_hosts` and `~/.ssh/config`

---

## Development and Testing

```bash
# Format check
cargo fmt --check

# Lint (warnings treated as errors)
cargo clippy --all-targets -- -D warnings

# Run unit and live tmux persistence integration tests
cargo test
```

The integration tests in `tests/tmux_persistence_integration.rs` require a local `tmux` binary and run against isolated temporary sockets that are automatically cleaned up after each run.

For architecture details, implementation notes, and roadmap, see:

- [ARCHITECTURE.md](ARCHITECTURE.md)
- [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md)
- [ROADMAP.md](ROADMAP.md)

---

## Known Limitations

- **Remote VPS Reboots**: `tmux` cannot preserve running processes across a full server reboot. When a previously active session is missing after reconnect, Keepsh informs you clearly, starts a fresh session, and offers to recreate previous tab titles as empty shells (historical commands are never replayed).
- **Terminal State Restoration**: Screen content and scrollback are restored via `tmux capture-pane -J -p -eC`. Certain transient terminal state prior to the next application redraw depends on what `tmux` reports over control mode.
- **Flatpak Sandboxing**: Inside Flatpak (`packaging/flatpak/com.keepsh.App.json`), accessing private key files stored outside `~/.ssh` requires granting explicit filesystem permission or using the host SSH agent.

---

## License and Attribution

Keepsh is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)**, preserving upstream licensing from **ivyTerm** (Copyright Tomaž Hribernik).

See [LICENSE](LICENSE) for the full license text.
