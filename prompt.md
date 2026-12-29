# Project: VPS Terminal — Native Linux Persistent Remote Terminal

## 1. Project Overview

I want to develop a native Linux desktop application by forking the existing ivyTerm project.

Upstream repository:
https://github.com/Tomiyou/ivyterm

Do not build a new terminal emulator from scratch. Reuse ivyTerm's existing architecture, terminal rendering, GTK components, SSH integration, and tmux control mode implementation wherever possible.

Transform ivyTerm into a remote-first terminal application specifically designed for managing VPS and remote Linux servers.

The main philosophy is:

**One VPS. One Workspace. Unlimited Tabs. Persistent Sessions.**

The application should feel like using a normal native Linux terminal, except that every terminal window is dedicated to a specific remote server.

Users should not need to manually execute SSH commands, manage tmux sessions, memorize tmux shortcuts, or configure tmux for normal application usage.

## 2. Technology Stack

Preserve the existing technology stack:

- Rust
- GTK4
- Libadwaita
- VTE4
- SSH
- tmux control mode

Additional technologies may be introduced only when necessary:

- SQLite or structured configuration files for local server profiles and preferences.
- Libsecret or Linux Secret Service for secure credential storage.
- OpenSSH and SSH Agent for authentication.
- XDG Base Directory specification for application data and configuration.

Do not introduce Electron, a browser-based frontend, or unnecessary server-side services.

The application must be lightweight, native, responsive, and optimized for Linux.

## 3. Analyze the Existing Codebase First

Before implementing new features:

- Inspect the entire ivyTerm repository.
- Understand its application lifecycle and architecture.
- Identify the existing SSH connection implementation.
- Identify the tmux control mode implementation.
- Understand how VTE terminal widgets receive input and output.
- Understand how tabs, panes, splits, and windows are managed.
- Review existing keyboard shortcuts.
- Identify existing configuration and persistence mechanisms.
- Review existing bugs, security issues, and architectural limitations.
- Identify reusable components and components requiring refactoring.

Create an implementation roadmap based on the actual codebase.

Avoid unnecessary rewrites. Preserve working functionality and incrementally refactor the existing code.

Do not assume a feature is missing before inspecting its implementation.

## 4. Remote-First Architecture

The application is primarily a VPS terminal, not a general-purpose local terminal emulator.

Each VPS must have its own dedicated workspace.

A workspace consists of:

- A saved server profile.
- A dedicated SSH connection context.
- A persistent remote tmux session.
- Multiple terminal tabs.
- Multiple split panes.
- Workspace-specific settings.
- Connection and session state.

Each application terminal window must be associated with exactly one VPS profile.

Never mix terminal tabs belonging to different VPS profiles inside the same terminal window.

Users must be able to open multiple VPS windows simultaneously.

Opening another tab inside a VPS window must automatically create a terminal on that same VPS.

Never silently fall back to a local shell if the SSH connection fails or disconnects.

## 5. VPS Manager

Create a clean, minimal server management window that acts as the application launcher.

The VPS manager should allow users to:

- Add a VPS.
- Edit a VPS.
- Remove a VPS profile.
- Duplicate a VPS profile.
- Open a VPS workspace.
- Resume an existing workspace.
- Search saved VPS profiles.
- Sort VPS profiles.
- View connection status.
- View the number of existing remote tabs when available.

Each VPS profile should support:

- Unique immutable profile ID.
- Display name.
- Hostname or IP address.
- SSH port.
- SSH username.
- Authentication method.
- SSH private key path.
- SSH agent authentication.
- Optional SSH configuration alias.
- Optional startup directory.
- Optional terminal color scheme.
- Optional server icon or color.
- Last connected timestamp.
- Workspace preferences.

Removing a local VPS profile must not automatically destroy its remote tmux sessions.

Provide a separate, explicitly confirmed action for terminating remote sessions.

## 6. Dedicated VPS Terminal Window

When a user opens a VPS, open a dedicated native GTK terminal window.

The terminal window should contain:

- VPS name in the title bar.
- Native terminal tabs.
- New tab button.
- Terminal content rendered using VTE.
- Optional split panes.
- Connection status indicator.
- Minimal application menu.
- Terminal search functionality.

The visual appearance should resemble GNOME Terminal, Ptyxis, or other modern native Linux terminals.

Avoid unnecessary sidebars, dashboards, toolbars, and permanent server navigation panels inside the terminal window.

The terminal itself should be the primary interface.

If a workspace is already open, opening it again from the VPS manager should focus the existing window by default.

## 7. Persistent Sessions Using tmux

This is the most important requirement.

Use tmux running on the remote VPS as the sole backend for persistent live terminal sessions.

Do not implement a custom terminal multiplexer.

Do not use local process snapshots, serialized terminal output, or local command history as substitutes for actual session persistence.

Reuse and improve ivyTerm's existing tmux control mode integration.

The recommended mapping is:

- VPS profile = dedicated remote tmux workspace.
- Workspace = tmux session.
- GUI tab = tmux window.
- GUI split terminal = tmux pane.
- GTK terminal window = graphical representation of the remote workspace.

Use a deterministic session identifier derived from the immutable VPS profile ID.

The session identifier must remain stable even if the user renames the VPS profile.

Prefer an application-specific tmux socket namespace to isolate application-managed sessions from the user's personal tmux sessions.

Do not modify or terminate unrelated tmux sessions.

### First Connection

When connecting to a VPS for the first time:

1. Establish the SSH connection.
2. Verify the remote host identity.
3. Detect whether tmux is installed and compatible.
4. Check whether the application's tmux session already exists.
5. Attach to the existing session if available.
6. Otherwise, create a new persistent tmux session.
7. Start or attach the tmux control mode client.
8. Discover the remote tmux windows and panes.
9. Construct the native GTK terminal interface.

If tmux is not installed, provide a clear error message and distribution-appropriate installation instructions.

Do not silently install packages, execute sudo commands, or modify the remote system without explicit user approval.

### Creating Tabs

When the user presses Ctrl+Shift+T:

- Create a new tmux window inside the current VPS workspace.
- Create a corresponding native GTK tab.
- Focus the new terminal tab.
- Start the user's default remote shell.
- Keep the tab persistent on the remote VPS.

The tab must not start a local shell.

Where supported, initialize the new tab using the working directory of the currently active remote pane.

### Split Terminals

When the user creates a horizontal or vertical split:

- Create a corresponding tmux pane.
- Display the pane using a separate VTE terminal widget.
- Synchronize pane sizes and layouts.
- Route keyboard input to the correct tmux pane.
- Preserve the split layout across reconnects and application restarts.

### Closing the Application

Closing a terminal window or exiting the application must detach the tmux client without destroying the remote session.

All remote shell processes should continue running.

This includes:

- Bash, Zsh, and Fish shells.
- Vim and Neovim.
- Nano.
- htop and other interactive terminal applications.
- Docker commands.
- Development servers.
- Long-running builds.
- Log monitoring.
- Background processes managed within the remote session.

The persistence mechanism must continue working even when:

- The application is closed.
- The application crashes.
- The local computer shuts down.
- The local computer restarts.
- The internet connection is interrupted.
- The SSH connection is lost.

These guarantees apply only while the remote tmux server and its underlying processes remain alive.

### Restoring Sessions

When the application is reopened and the user selects a VPS:

- Reconnect to the VPS through SSH.
- Discover the existing tmux workspace.
- Attach without destroying existing sessions.
- Restore all existing tmux windows as native GUI tabs.
- Restore all tmux panes and split layouts.
- Restore tab names.
- Restore tab ordering.
- Restore the previously selected tab when possible.
- Restore the terminal's current visible screen and available scrollback.
- Resume live terminal input and output.

The remote tmux state must be the authoritative source of truth for live sessions.

Local metadata may supplement the remote state but must never override or replace it with stale information.

Use tmux control mode notifications to keep the graphical interface synchronized with remote changes.

Session restoration must handle windows and panes created, renamed, reordered, or removed outside the application.

Use stable tmux IDs rather than relying exclusively on mutable window indexes or names.

### Remote VPS Reboot

Do not claim that tmux can restore running processes after the remote server itself reboots.

If the remote tmux session no longer exists:

- Clearly inform the user that the previous live session is unavailable.
- Offer to create a new workspace.
- Optionally reconstruct the previous tab names and layout using saved local metadata.
- Never automatically replay historical shell commands.

## 8. Session Lifecycle

Clearly distinguish between detaching and terminating a session.

### Save & Exit

This must be the default application exit behavior.

- Close the graphical terminal window.
- Detach the tmux control mode client.
- Close the SSH connection cleanly.
- Preserve the remote tmux session.
- Preserve running shell processes.
- Save local workspace preferences.

### Disconnect

- Disconnect from the remote server.
- Keep the workspace available for reconnection.
- Preserve all remote sessions.

### Close Tab

- Close the corresponding remote tmux window.
- Clearly indicate that processes running inside that tab may terminate.
- Provide confirmation for destructive tab closure according to application preferences.

### Terminate Workspace

- Explicitly destroy the application's dedicated remote tmux session.
- Require confirmation.
- Never terminate unrelated tmux sessions or the entire remote tmux server.

### Shell Exit

When the user executes the shell's exit command, handle the corresponding tmux pane or window lifecycle correctly.

Update the GUI when tmux reports that the pane or window has terminated.

Distinguish between closing a pane, closing a tab, and detaching the entire graphical workspace.

## 9. Native Linux Keyboard Shortcuts

Implement familiar Linux terminal keyboard shortcuts.

Default shortcuts:

| Shortcut | Action |
|---|---|
| Ctrl+Shift+T | New persistent tab on the current VPS |
| Ctrl+Shift+W | Close current tab |
| Ctrl+Shift+N | Open another graphical window for the current VPS |
| Ctrl+Shift+Q | Save and exit |
| Ctrl+Shift+C | Copy |
| Ctrl+Shift+V | Paste |
| Ctrl+Shift+F | Search terminal output |
| Ctrl+Shift+D | Split vertically |
| Ctrl+Shift+O | Split horizontally |
| Ctrl+PageUp | Previous tab |
| Ctrl+PageDown | Next tab |
| Alt+1 through Alt+9 | Select terminal tab |
| Ctrl+Shift+R | Reconnect |
| Ctrl+Plus | Increase font size |
| Ctrl+Minus | Decrease font size |
| Ctrl+0 | Reset font size |
| F11 | Toggle fullscreen |

Preserve normal terminal input behavior:

- Ctrl+C
- Ctrl+D
- Ctrl+Z
- Ctrl+L
- Ctrl+A
- Ctrl+E
- Ctrl+R
- Escape
- Function keys
- Arrow keys
- Mouse reporting
- Application keypad modes

Application shortcuts should be intercepted only when appropriate.

All other terminal input must be forwarded correctly to the active remote pane.

Users should not need to use tmux prefix shortcuts for standard GUI actions.

Allow keyboard shortcuts to be customized.

When multiple graphical windows display the same workspace, synchronize them correctly without accidentally destroying or duplicating remote sessions.

## 10. SSH Connection Management

Implement reliable SSH connection management.

Support:

- SSH password authentication.
- SSH private key authentication.
- SSH agent authentication.
- Passphrase-protected keys.
- Custom SSH ports.
- Existing OpenSSH configuration.
- Interactive authentication challenges where supported.
- Host key verification.
- Connection timeout.
- SSH keepalive.
- Manual reconnection.
- Automatic reconnection.

Reuse a shared SSH transport or multiplexed connection per workspace where compatible with the existing implementation.

Avoid unnecessarily opening a new independent SSH connection for every terminal tab.

Each workspace should have a clear connection state:

- Disconnected
- Connecting
- Authenticating
- Connected
- Reconnecting
- Detached
- Connection failed

When the connection is interrupted, keep the graphical workspace visible and display its disconnected state.

Automatically attempt reconnection using bounded exponential backoff.

After reconnecting, reconcile the existing GUI with the actual remote tmux state.

Never create duplicate sessions or duplicate tabs simply because a connection was interrupted.

Allow users to cancel reconnection attempts.

## 11. Terminal Compatibility

Preserve the terminal compatibility already provided by ivyTerm and VTE.

Support and test:

- ANSI colors.
- 256-color terminals.
- True color.
- Unicode and UTF-8.
- Nerd Fonts.
- Terminal resizing.
- Shell autocomplete.
- Mouse reporting.
- Alternate screen buffers.
- Bracketed paste.
- Terminal search.
- Scrollback.
- Clipboard integration.
- Interactive terminal applications.

Ensure applications such as Vim, Neovim, Nano, htop, btop, less, fzf, and ncurses applications behave correctly.

Restore terminal state as accurately as the tmux protocol allows.

Do not claim perfect restoration of terminal state if certain escape sequences, scrollback, or alternate screen content cannot be recovered reliably.

## 12. Local Data Persistence

Local storage must contain only configuration and metadata.

Store:

- VPS profiles.
- Application preferences.
- Workspace identifiers.
- Last selected tab.
- Window dimensions.
- Window state.
- Terminal appearance settings.
- Keyboard shortcut configuration.
- Recently connected servers.
- Optional workspace layout metadata.

Remote tmux remains responsible for actual running shells and processes.

Follow the XDG Base Directory specification.

Use atomic configuration writes or database transactions to prevent corrupted data after crashes.

Support configuration schema migrations.

Do not store plaintext SSH passwords or private key contents in configuration files or databases.

## 13. Security Requirements

Security must be considered throughout development.

- Use proper SSH host key verification.
- Never automatically accept changed host keys.
- Store passwords using Linux Secret Service or another appropriate secure credential backend.
- Prefer SSH agent integration.
- Do not log passwords, passphrases, or private keys.
- Validate server profile input.
- Properly escape and encode remote command arguments.
- Prevent shell command injection.
- Prevent tmux command injection.
- Treat tab names, hostnames, usernames, and remote terminal output as untrusted input.
- Avoid unsafe shell command concatenation.
- Do not execute commands obtained from terminal output.
- Ensure destructive session operations target only the application-owned workspace.
- Avoid automatically replaying user commands after reconnection.

Audit the existing ivyTerm code for security issues, especially around SSH command construction and tmux control commands.

## 14. UI/UX Design

Use a native GNOME-inspired interface with GTK4 and Libadwaita.

Design principles:

- Minimal.
- Lightweight.
- Terminal-focused.
- Keyboard-first.
- Remote-first.
- Consistent with Linux desktop conventions.

### VPS Manager

Example layout:

VPS Terminal

My Servers

Production VPS
Ubuntu | 192.0.2.10
4 persistent tabs
[Resume]

Development VPS
Debian | 192.0.2.20
2 persistent tabs
[Resume]

Database VPS
Ubuntu | 192.0.2.30
Not connected
[Connect]

[+ Add VPS]

Any displayed remote session count must come from confirmed remote state or be clearly labeled as last known.

### Terminal Window

Example layout:

Production VPS — Terminal

[Bash] [Docker] [Nginx] [Monitoring] [+]

user@production:~$

The window must feel like a normal Linux terminal, without unnecessary VPS management controls occupying terminal space.

### Exit Behavior

Closing a terminal window should save local preferences and detach remote sessions by default.

Provide an optional exit dialog containing:

- Save & Exit — recommended default.
- Terminate Workspace — destructive action.
- Cancel.

Do not make routine window closure unnecessarily complicated.

## 15. Settings

Provide settings for:

- Terminal font family.
- Font size.
- Color schemes.
- Dark and light appearance.
- Cursor shape.
- Cursor blinking.
- Scrollback size.
- Copy and paste behavior.
- Keyboard shortcuts.
- SSH keepalive.
- Reconnection preferences.
- Exit behavior.
- Default startup directory.
- Tab naming.
- Window restoration.
- Optional transparency where supported.

Support global preferences and optional per-VPS overrides.

## 16. Architecture and Code Quality

Adapt the existing ivyTerm architecture instead of forcing an incompatible directory structure.

Separate responsibilities into appropriate modules for:

- Application lifecycle.
- VPS profile management.
- SSH connection management.
- tmux control mode.
- Workspace management.
- Terminal rendering.
- Tabs and panes.
- Session restoration.
- Configuration.
- Secure credential management.
- Keyboard shortcuts.
- UI components.

Requirements:

- Keep GTK operations on the appropriate main thread.
- Perform SSH and network operations asynchronously.
- Do not block the UI thread.
- Use structured error handling.
- Avoid unnecessary unwrap() and panic() calls in production paths.
- Prevent resource leaks.
- Implement proper cancellation and cleanup.
- Use event-driven synchronization.
- Handle reconnect race conditions.
- Avoid unnecessary dependencies.
- Preserve responsiveness under heavy terminal output.

The application should remain stable when managing many VPS profiles and multiple active terminal tabs.

## 17. Development Roadmap

Implement the project incrementally.

### Phase 1 — Codebase Audit

- Analyze upstream ivyTerm.
- Document existing architecture.
- Identify reusable components.
- Identify required refactoring.
- Establish a working baseline build.
- Create a development roadmap.

### Phase 2 — VPS Manager

- Implement server profiles.
- Add local configuration storage.
- Implement add, edit, delete, and open actions.
- Create the native VPS manager window.

### Phase 3 — Dedicated Remote Workspaces

- Associate terminal windows with VPS profiles.
- Implement workspace-specific SSH connections.
- Prevent mixing servers in the same workspace.
- Implement automatic remote tab creation.

### Phase 4 — Persistent tmux Sessions

- Implement deterministic workspace session IDs.
- Attach or create persistent tmux sessions.
- Map tmux windows to native tabs.
- Map tmux panes to split terminals.
- Implement detach without termination.
- Implement workspace restoration.
- Synchronize remote session changes.

### Phase 5 — Connection Reliability

- Implement automatic reconnection.
- Handle network interruptions.
- Handle SSH authentication errors.
- Implement state reconciliation.
- Prevent duplicate sessions.
- Handle missing remote sessions gracefully.

### Phase 6 — Native Terminal Experience

- Implement standard Linux terminal shortcuts.
- Improve terminal layout.
- Add terminal search.
- Add font and appearance settings.
- Improve tab and pane interactions.

### Phase 7 — Testing and Security

- Add unit tests.
- Add integration tests.
- Test against remote Linux environments.
- Audit SSH and tmux command handling.
- Test application crashes and recovery.
- Test multiple concurrent VPS workspaces.

### Phase 8 — Packaging

- Create a Linux desktop entry.
- Provide an application icon.
- Update application metadata.
- Provide installation instructions.
- Support appropriate Linux distribution packaging.
- Consider Flatpak packaging while accounting for SSH agent, key file, and credential service access.

Prioritize a stable minimum viable product before implementing optional features.

## 18. Acceptance Criteria

The project must satisfy the following scenarios.

### Test 1 — Persistent Tabs

1. Add a VPS.
2. Connect to the VPS.
3. Open five terminal tabs.
4. Run different commands in each tab.
5. Exit the application.
6. Reopen the application.
7. Resume the VPS.

Expected result: All surviving remote tabs and processes are restored without creating duplicate sessions.

### Test 2 — Interactive Application Persistence

1. Open Vim in one tab.
2. Open htop in another tab.
3. Start a long-running process in another tab.
4. Close the application using the window close button.
5. Reopen the VPS workspace.

Expected result: Vim, htop, and the long-running process remain active if the remote tmux session survived.

### Test 3 — Multiple VPS Isolation

1. Add VPS A and VPS B.
2. Open both VPS workspaces.
3. Create multiple tabs in both.
4. Press Ctrl+Shift+T inside VPS A.
5. Repeat inside VPS B.

Expected result: Each new tab is created exclusively on its associated VPS.

### Test 4 — Network Interruption

1. Connect to a VPS.
2. Start a running process.
3. Disconnect the local internet connection.
4. Restore internet connectivity.

Expected result: The application reconnects to the existing tmux workspace without terminating the process or duplicating tabs.

### Test 5 — Local Computer Restart

1. Connect to a VPS.
2. Create multiple tabs and split panes.
3. Shut down the local computer.
4. Restart the computer.
5. Open the application.
6. Resume the VPS workspace.

Expected result: The remote tmux workspace remains available and its live sessions are restored.

### Test 6 — Application Crash

1. Open a persistent VPS workspace.
2. Start several processes.
3. Forcefully terminate the local application.
4. Restart the application.

Expected result: The existing remote tmux workspace is discovered and restored.

### Test 7 — Remote VPS Restart

1. Open a VPS workspace.
2. Restart the remote VPS.
3. Reconnect.

Expected result: The application detects the missing tmux session, informs the user, and offers to create a new workspace without claiming that previous processes survived.

### Test 8 — Destructive Operations

1. Create an unrelated personal tmux session on the VPS.
2. Create an application-managed workspace.
3. Terminate the application-managed workspace.

Expected result: Only the application-managed session is terminated. The unrelated personal tmux session remains untouched.

## 19. Licensing

Respect ivyTerm's existing open-source license.

Preserve upstream copyright notices, attribution, and applicable licensing requirements.

When distributing the modified fork, comply with GPL-3.0 obligations.

Document significant modifications and provide corresponding source code as required.

## 20. Non-Goals

Do not implement the following unless explicitly requested later:

- Web-based terminal interface.
- Electron frontend.
- Custom terminal emulator.
- Custom terminal multiplexer.
- Proprietary remote persistence daemon.
- Cloud account requirement.
- Cloud synchronization.
- AI assistant integration.
- Built-in remote code editor.
- Full-featured SFTP file manager.
- Windows or macOS support.
- Automatic command replay.

Keep the application focused on providing the best native persistent VPS terminal experience on Linux.

## 21. Instructions for the Coding Agent

Act as a senior Rust, GTK4, VTE, SSH, and tmux software engineer.

Work directly with the existing forked ivyTerm repository.

Start by auditing the source code and understanding its existing functionality.

Create the following documents:

- ARCHITECTURE.md
- ROADMAP.md
- IMPLEMENTATION_PLAN.md

Then proceed with implementation incrementally.

For every development phase:

1. Inspect the relevant existing code.
2. Identify the necessary modifications.
3. Reuse existing functionality whenever possible.
4. Implement production-quality code.
5. Format the code.
6. Run cargo check.
7. Run applicable tests.
8. Run Clippy.
9. Fix introduced compilation errors and regressions.
10. Document completed features and remaining limitations.

Do not provide only theoretical suggestions, pseudocode, or placeholder implementations.

Implement actual working functionality in the repository.

Do not rewrite working components without a justified technical reason.

Do not mark features as completed unless they are implemented and appropriately verified.

If a feature cannot be implemented exactly as specified because of tmux or VTE limitations, document the limitation and implement the closest reliable alternative.

The final goal is a functional, native Linux application where users can save multiple VPS profiles, open dedicated remote terminal workspaces, create unlimited persistent tabs, close the application, and resume their previous live terminal sessions through tmux.

Begin by analyzing the existing repository, documenting the architecture, and implementing the highest-priority MVP features.