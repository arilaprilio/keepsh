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
| `Ctrl+E` | Scroll terminal to bottom |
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

Prebuilt packages are published automatically on [GitHub Releases](https://github.com/arilaprilio/keepsh/releases) on every `v*` tag via GitHub Actions:

- **AppImage (Single-File Linux Bundle)**: `keepsh-vX.Y.Z-x86_64.AppImage`
- **Portable Archives**: `keepsh-vX.Y.Z-linux-x86_64-portable.tar.gz` and `.zip`
- **Ubuntu / Debian Installer**: `keepsh_*_amd64.deb`
- **Fedora / RHEL Installer**: `keepsh-*.x86_64.rpm`
- **Checksums**: `SHA256SUMS.txt`

### AppImage (Single-File Executable)

Download `keepsh-vX.Y.Z-x86_64.AppImage` from [GitHub Releases](https://github.com/arilaprilio/keepsh/releases):

```bash
chmod +x keepsh-v0.1.0-x86_64.AppImage
./keepsh-v0.1.0-x86_64.AppImage
```

On systems without FUSE2 installed (such as Ubuntu 24.04+ or WSL2), run with:

```bash
./keepsh-v0.1.0-x86_64.AppImage --appimage-extract-and-run
```

> Compatibility note: AppImages are built on Ubuntu 24.04 (`glibc >= 2.39`), targeting modern Linux distributions (Ubuntu 24.04+, Linux Mint 22+, Fedora 40+, Arch Linux, Debian 13+, and WSL Ubuntu 24.04/26.04).

### Portable Version (No Installation Required)

Download `keepsh-vX.Y.Z-linux-x86_64-portable.tar.gz` (or `.zip`) from [GitHub Releases](https://github.com/arilaprilio/keepsh/releases) and extract it anywhere:

```bash
tar -xzf keepsh-v0.1.0-linux-x86_64-portable.tar.gz
cd keepsh-v0.1.0-linux-x86_64-portable

# Option A: True portable mode (keeps config, profiles, and encrypted vault inside ./portable-data/)
./keepsh-portable

# Option B: Run directly using standard ~/.config/keepsh and ~/.local/share/keepsh
./keepsh

# Option C: Optional user install into ~/.local (no sudo required)
./install-user.sh
```

> Note: Portable builds require the standard GTK4/Libadwaita/VTE4 runtime libraries on the system (preinstalled on most GNOME desktops; on minimal Ubuntu/Debian/WSL installs run `sudo apt install libgtk-4-1 libadwaita-1-0 libvte-2.91-gtk4-0 libsecret-1-0`).

See [INSTALL.md](INSTALL.md) for local `.deb`, `.rpm`, and Flatpak packaging instructions.

### Running on Windows (WSL2 / WSLg)

Keepsh runs on Windows 10 and Windows 11 through **WSL2 with WSLg** (a standalone native Windows `.exe` without WSL is not supported because VTE4 is Linux/Unix-only). On WSL, Keepsh automatically selects X11/Cairo defaults and uses its AES-256-GCM encrypted local vault when no Secret Service daemon is running.

- **Option 1 (Automatic Start Menu entry)**: Install the `.deb` package from [GitHub Releases](https://github.com/arilaprilio/keepsh/releases) inside your Ubuntu WSL distro:

  ```bash
  sudo apt install ./keepsh_*_amd64.deb
  ```

  WSLg automatically creates a **Keepsh** entry in your Windows Start Menu from `/usr/share/applications/com.keepsh.App.desktop`.

- **Option 2 (Manual Desktop shortcut)**: If you installed the binary to `~/.local/bin/keepsh`, right-click your Windows Desktop, choose **New > Shortcut**, and set the target to:

  ```text
  wslg.exe -- bash -lc "$HOME/.local/bin/keepsh"
  ```

  Using `wslg.exe` launches Keepsh directly without flashing a console window.

---

## Configuration and Data Paths

Keepsh follows the XDG Base Directory Specification:

- **Global configuration**: `~/.config/keepsh/config.toml`
- **Saved VPS profiles & workspace metadata**: `~/.config/keepsh/profiles.toml`
- **Encrypted local credential vault (fallback when Secret Service is unavailable)**: `~/.local/share/keepsh/credentials.vault` (mode `0600`)
- **SSH host verification**: `~/.ssh/known_hosts` and `~/.ssh/config`

---

## Debugging

Run Keepsh with `DEBUG=1` to enable end-to-end diagnostic logging (startup environment, GTK/WSLg backend, CSS parsing errors, SSH handshake and negotiated algorithms, host key verification, credential storage backend, `tmux` control-mode commands/errors, tab/focus transitions, and panic backtraces):

```bash
# Standard debug logging
DEBUG=1 ./keepsh

# Verbose trace logging (includes libssh2 KEX/error tracing and raw I/O byte counts)
DEBUG=2 ./keepsh

# Also save debug output to a private log file (mode 0600)
DEBUG=1 DEBUG_LOG=/tmp/keepsh-debug.log ./keepsh
```

Passwords, private key passphrases, terminal keystrokes, and clipboard payloads are never logged.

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
