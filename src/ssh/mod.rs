pub mod known_hosts;
pub mod shell_escape;

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream as StdTcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use dirs::home_dir;
use log::{debug, info, warn};
use mio::{net::TcpStream as MioTcpStream, Events, Interest, Poll, Token};
use ssh2::{DisconnectCode, MethodType, Prompt, Session, TraceFlags};
use ssh2_config::{HostParams, ParseRule, SshConfig};

use crate::{
    debug as app_debug,
    profiles::{AuthMethod, VpsProfile, TMUX_SOCKET_NAME},
};

pub use known_hosts::{HostKeyDetails, HostKeyStatus};
pub use shell_escape::{
    encode_tmux_hex_chunks, escape_tmux_double_quoted, posix_single_quote, validate_tmux_identifier,
};

pub const SSH_TOKEN: Token = Token(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Authenticating,
    Connected,
    Reconnecting,
    Detached,
    ConnectionFailed,
}

impl ConnectionState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disconnected => "Disconnected",
            Self::Connecting => "Connecting",
            Self::Authenticating => "Authenticating",
            Self::Connected => "Connected",
            Self::Reconnecting => "Reconnecting",
            Self::Detached => "Detached",
            Self::ConnectionFailed => "Connection failed",
        }
    }
}

#[derive(thiserror::Error, Debug, Clone)]
pub enum SshError {
    #[error("Invalid server profile: {0}")]
    InvalidProfile(String),
    #[error("Could not resolve host '{host}': {reason}")]
    DnsFailed { host: String, reason: String },
    #[error("Timed out or failed connecting to {host}:{port}: {reason}")]
    ConnectFailed {
        host: String,
        port: u16,
        reason: String,
    },
    #[error("SSH handshake failed: {0}")]
    HandshakeFailed(String),
    #[error("Unknown SSH host key for {0}")]
    HostKeyUnknown(String, Box<HostKeyDetails>),
    #[error("SSH host key changed for {0} (possible MITM attack)")]
    HostKeyMismatch(String, Box<HostKeyDetails>),
    #[error("{message}")]
    AuthRequired {
        needs_password: bool,
        needs_passphrase: bool,
        message: String,
    },
    #[error("SSH authentication failed: {0}")]
    AuthenticationFailed(String),
    #[error("tmux is not installed on the remote server")]
    TmuxMissing {
        distro_name: String,
        install_command: String,
    },
    #[error("Remote tmux version is incompatible: {0}")]
    TmuxIncompatible(String),
    #[error("Remote command failed: {0}")]
    RemoteCommandFailed(String),
    #[error("I/O error: {0}")]
    Io(String),
}

#[derive(Clone, Debug)]
pub struct SshConnectRequest {
    pub profile: VpsProfile,
    pub password: Option<String>,
    pub passphrase: Option<String>,
    pub keepalive_secs: u32,
    pub connect_timeout_secs: u32,
    pub trust_fingerprint_once: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RemoteTmuxProbe {
    pub tmux_version: String,
    pub session_exists: bool,
    pub window_count: u32,
    pub os_pretty_name: Option<String>,
    pub os_id: Option<String>,
}

pub struct SSHData {
    pub target_label: String,
    pub session: Session,
    pub poll: Poll,
    pub events: Events,
}

#[derive(Debug)]
struct ResolvedTarget {
    host: String,
    port: u16,
    username: String,
    identity_files: Vec<PathBuf>,
    params: HostParams,
}

fn read_ssh_config() -> Option<SshConfig> {
    let config_path = home_dir()?.join(".ssh").join("config");
    if !config_path.exists() {
        return None;
    }
    let file = match File::open(&config_path) {
        Ok(f) => f,
        Err(err) => {
            warn!("Could not open {}: {}", config_path.display(), err);
            return None;
        }
    };
    let mut reader = BufReader::new(file);
    match SshConfig::default().parse(&mut reader, ParseRule::ALLOW_UNKNOWN_FIELDS) {
        Ok(cfg) => Some(cfg),
        Err(err) => {
            warn!(
                "Could not parse {}: {}; continuing without ~/.ssh/config",
                config_path.display(),
                err
            );
            None
        }
    }
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(stripped) = path.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(stripped);
        }
    }
    PathBuf::from(path)
}

fn resolve_target(profile: &VpsProfile) -> Result<ResolvedTarget, SshError> {
    profile.validate().map_err(SshError::InvalidProfile)?;

    let query_key = profile
        .ssh_config_alias
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(profile.host.trim());

    let params = read_ssh_config()
        .map(|cfg| cfg.query(query_key))
        .unwrap_or_else(|| SshConfig::default().query(query_key));

    let host = if !profile.host.trim().is_empty() {
        profile.host.trim().to_string()
    } else if let Some(h) = &params.host_name {
        h.clone()
    } else {
        query_key.to_string()
    };

    let port = if profile.port != 22 || params.port.is_none() {
        profile.port
    } else {
        params.port.unwrap_or(22)
    };

    let username = if !profile.username.trim().is_empty() {
        profile.username.trim().to_string()
    } else if let Some(u) = &params.user {
        u.clone()
    } else {
        return Err(SshError::InvalidProfile(
            "No SSH username configured in profile or ~/.ssh/config.".to_string(),
        ));
    };

    let mut identity_files = Vec::new();
    if let Some(key_path) = profile
        .private_key_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        identity_files.push(expand_tilde(key_path));
    }
    if let Some(cfg_keys) = &params.identity_file {
        for p in cfg_keys {
            if !identity_files.contains(p) {
                identity_files.push(p.clone());
            }
        }
    }

    Ok(ResolvedTarget {
        host,
        port,
        username,
        identity_files,
        params,
    })
}

fn format_socket_addr(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        format!("{}:{}", trimmed, port)
    } else if trimmed.contains(':') {
        format!("[{}]:{}", trimmed, port)
    } else {
        format!("{}:{}", trimmed, port)
    }
}

fn connect_tcp_with_timeout(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<StdTcpStream, SshError> {
    let addr_spec = format_socket_addr(host, port);
    let addrs: Vec<SocketAddr> = addr_spec
        .to_socket_addrs()
        .map_err(|err| SshError::DnsFailed {
            host: host.to_string(),
            reason: err.to_string(),
        })?
        .collect();

    if addrs.is_empty() {
        return Err(SshError::DnsFailed {
            host: host.to_string(),
            reason: "DNS returned no addresses".to_string(),
        });
    }

    let mut last_err = String::from("connection refused");
    for addr in addrs {
        debug!("Connecting TCP to {}...", addr);
        match StdTcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(timeout));
                let _ = stream.set_write_timeout(Some(timeout));
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(err) => {
                last_err = err.to_string();
            }
        }
    }

    Err(SshError::ConnectFailed {
        host: host.to_string(),
        port,
        reason: last_err,
    })
}

fn merge_supported_prefs(configured: &[String], supported: &[&str]) -> Option<String> {
    let mut merged: Vec<&str> = Vec::with_capacity(supported.len());
    for entry in configured {
        let trimmed = entry.trim().trim_start_matches(['+', '^']);
        if let Some(&alg) = supported.iter().find(|&&s| s == trimmed) {
            if !merged.contains(&alg) {
                merged.push(alg);
            }
        }
    }
    if merged.is_empty() {
        return None;
    }
    // Preserve remaining libssh2-supported fallbacks so ssh2-config's `+alg` parsing
    // never wipes out modern algorithms.
    for &alg in supported {
        if !merged.contains(&alg) {
            merged.push(alg);
        }
    }
    Some(merged.join(","))
}

fn apply_method_pref_merged(session: &mut Session, kind: MethodType, configured: &[String]) {
    let Ok(supported) = session.supported_algs(kind) else {
        return;
    };
    if let Some(pref) = merge_supported_prefs(configured, &supported) {
        if let Err(err) = session.method_pref(kind, &pref) {
            warn!("Ignoring SSH algorithm preference: {}", err);
        }
    }
}

fn resolve_keepalive_secs(keepalive_secs: u32, params: &HostParams) -> u32 {
    if keepalive_secs > 0 {
        keepalive_secs
    } else {
        params
            .server_alive_interval
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0)
    }
}

fn configure_session(
    session: &mut Session,
    params: &HostParams,
    apply_ssh_config_algos: bool,
) -> bool {
    let mut applied_custom_algos = false;

    if apply_ssh_config_algos {
        if let Some(compress) = params.compression {
            session.set_compress(compress);
            applied_custom_algos = true;
        }
    }

    // Do not call session.set_keepalive() before handshake(): libssh2 initializes
    // keepalive_last_sent to 0 and sends keepalive@libssh2.org during handshake wait,
    // which OpenSSH 9.6+ rejects under kex-strict (CVE-2023-48795).
    let mut applied_hostkey_override = false;
    if apply_ssh_config_algos {
        if let Some(algos) = params.kex_algorithms.as_deref() {
            apply_method_pref_merged(session, MethodType::Kex, algos);
            applied_custom_algos = true;
        }
        if let Some(algos) = params.host_key_algorithms.as_deref() {
            apply_method_pref_merged(session, MethodType::HostKey, algos);
            applied_custom_algos = true;
            applied_hostkey_override = true;
        }
        if let Some(algos) = params.ciphers.as_deref() {
            apply_method_pref_merged(session, MethodType::CryptCs, algos);
            apply_method_pref_merged(session, MethodType::CryptSc, algos);
            applied_custom_algos = true;
        }
        if let Some(algos) = params.mac.as_deref() {
            apply_method_pref_merged(session, MethodType::MacCs, algos);
            apply_method_pref_merged(session, MethodType::MacSc, algos);
            applied_custom_algos = true;
        }
    }

    if !applied_hostkey_override {
        if let Ok(supported) = session.supported_algs(MethodType::HostKey) {
            let preferred = ["ssh-ed25519".to_string()];
            if let Some(pref) = merge_supported_prefs(&preferred, &supported) {
                let _ = session.method_pref(MethodType::HostKey, &pref);
            }
        }
    }

    applied_custom_algos
}

#[derive(Debug, PartialEq, Eq)]
struct ServerKexOffer {
    banner: String,
    kex: Vec<String>,
    hostkey: Vec<String>,
    crypt_cs: Vec<String>,
    mac_cs: Vec<String>,
}

fn parse_kexinit_payload(banner: String, payload: &[u8]) -> Option<ServerKexOffer> {
    // SSH_MSG_KEXINIT = 20, followed by 16-byte cookie, then 10 name-lists.
    if payload.len() < 17 || payload[0] != 20 {
        return None;
    }
    let mut offset = 17usize;
    let mut read_list = || -> Option<Vec<String>> {
        let len_bytes: [u8; 4] = payload.get(offset..offset + 4)?.try_into().ok()?;
        let len = u32::from_be_bytes(len_bytes) as usize;
        offset += 4;
        let raw = payload.get(offset..offset + len)?;
        offset += len;
        let text = std::str::from_utf8(raw).ok()?;
        Some(
            text.split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
        )
    };

    let kex = read_list()?;
    let hostkey = read_list()?;
    let crypt_cs = read_list()?;
    let _crypt_sc = read_list()?;
    let mac_cs = read_list()?;

    Some(ServerKexOffer {
        banner,
        kex,
        hostkey,
        crypt_cs,
        mac_cs,
    })
}

fn probe_server_kex_offer(host: &str, port: u16, timeout: Duration) -> Option<ServerKexOffer> {
    let mut stream = connect_tcp_with_timeout(host, port, timeout).ok()?;
    let _ = stream.write_all(b"SSH-2.0-Keepsh_Probe\r\n");
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut banner = String::new();
    for _ in 0..8 {
        banner.clear();
        if reader.read_line(&mut banner).ok()? == 0 {
            return None;
        }
        if banner.starts_with("SSH-") {
            break;
        }
    }
    let banner = banner.trim().to_string();

    let mut header = [0u8; 5];
    reader.read_exact(&mut header).ok()?;
    let packet_len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let padding_len = header[4] as usize;
    if packet_len == 0 || packet_len > 65_536 || padding_len + 1 >= packet_len {
        return None;
    }

    let mut rest = vec![0u8; packet_len - 1];
    reader.read_exact(&mut rest).ok()?;
    let payload_len = rest.len().saturating_sub(padding_len);
    parse_kexinit_payload(banner, &rest[..payload_len])
}

fn diagnose_kex_failure(
    host: &str,
    port: u16,
    timeout: Duration,
    session: &Session,
    original_err: &ssh2::Error,
) -> String {
    let Some(offer) = probe_server_kex_offer(host, port, timeout) else {
        return original_err.to_string();
    };

    let check = |label: &str, kind: MethodType, server_list: &[String]| -> Option<String> {
        let client_list = session.supported_algs(kind).ok()?;
        let overlap = server_list
            .iter()
            .any(|s| client_list.contains(&s.as_str()));
        if overlap {
            None
        } else {
            Some(format!(
                "No common {} algorithm (server offers: {})",
                label,
                server_list.join(", ")
            ))
        }
    };

    let mut mismatches = Vec::new();
    if let Some(m) = check("KEX", MethodType::Kex, &offer.kex) {
        mismatches.push(m);
    }
    if let Some(m) = check("HostKey", MethodType::HostKey, &offer.hostkey) {
        mismatches.push(m);
    }
    if let Some(m) = check("Cipher", MethodType::CryptCs, &offer.crypt_cs) {
        mismatches.push(m);
    }
    if let Some(m) = check("MAC", MethodType::MacCs, &offer.mac_cs) {
        mismatches.push(m);
    }

    if mismatches.is_empty() {
        format!(
            "{} (server: {}; server KEX: {}; server HostKey: {})",
            original_err,
            offer.banner,
            offer.kex.join(", "),
            offer.hostkey.join(", ")
        )
    } else {
        format!(
            "{} (server: {}). {}",
            original_err,
            offer.banner,
            mismatches.join("; ")
        )
    }
}

struct PasswordKeyboardInteractive<'a> {
    password: &'a str,
}

impl<'a> ssh2::KeyboardInteractivePrompt for PasswordKeyboardInteractive<'a> {
    fn prompt<'b>(
        &mut self,
        _username: &str,
        _instructions: &str,
        prompts: &[Prompt<'b>],
    ) -> Vec<String> {
        prompts.iter().map(|_| self.password.to_string()).collect()
    }
}

fn try_private_key_files(
    session: &Session,
    username: &str,
    keys: &[PathBuf],
    passphrase: Option<&str>,
) -> Result<bool, SshError> {
    let mut last_key_err: Option<String> = None;
    let mut maybe_needs_passphrase = false;

    for key_path in keys {
        if !key_path.exists() {
            last_key_err = Some(format!("Key file not found: {}", key_path.display()));
            continue;
        }
        let pub_candidate = PathBuf::from(format!("{}.pub", key_path.display()));
        let pub_ref = if pub_candidate.exists() {
            Some(pub_candidate.as_path())
        } else {
            None
        };

        match session.userauth_pubkey_file(username, pub_ref, Path::new(key_path), passphrase) {
            Ok(()) if session.authenticated() => return Ok(true),
            Ok(()) => {}
            Err(err) => {
                let msg = err.message().to_lowercase();
                if passphrase.is_none()
                    && (msg.contains("passphrase")
                        || msg.contains("decrypt")
                        || msg.contains("unrecognized")
                        || err.code() == ssh2::ErrorCode::Session(-16))
                {
                    maybe_needs_passphrase = true;
                }
                last_key_err = Some(format!("{}: {}", key_path.display(), err));
            }
        }
    }

    if maybe_needs_passphrase {
        return Err(SshError::AuthRequired {
            needs_password: false,
            needs_passphrase: true,
            message: "Private key requires a passphrase.".to_string(),
        });
    }

    if let Some(err) = last_key_err {
        debug!("Private key authentication did not succeed: {}", err);
    }
    Ok(false)
}

fn authenticate_session(
    session: &Session,
    target: &ResolvedTarget,
    req: &SshConnectRequest,
) -> Result<(), SshError> {
    let username = &target.username;
    debug!(
        "SSH auth starting for {}@{}:{} (method={:?}, key_files={}, has_password={}, has_passphrase={})",
        username,
        target.host,
        target.port,
        req.profile.auth_method,
        target.identity_files.len(),
        req.password.as_deref().is_some_and(|p| !p.is_empty()),
        req.passphrase.as_deref().is_some_and(|p| !p.is_empty()),
    );

    match req.profile.auth_method {
        AuthMethod::SshAgent => {
            session.userauth_agent(username).map_err(|err| {
                warn!("SSH agent auth failed for '{}': {}", username, err);
                SshError::AuthenticationFailed(format!(
                    "SSH agent authentication failed for '{}': {}",
                    username, err
                ))
            })?;
        }
        AuthMethod::PrivateKey => {
            if !try_private_key_files(
                session,
                username,
                &target.identity_files,
                req.passphrase.as_deref(),
            )? {
                warn!("SSH private key auth failed for '{}'", username);
                return Err(SshError::AuthenticationFailed(format!(
                    "Private key authentication failed for '{}'.",
                    username
                )));
            }
        }
        AuthMethod::Password => {
            let password = req
                .password
                .as_deref()
                .filter(|p| !p.is_empty())
                .ok_or_else(|| SshError::AuthRequired {
                    needs_password: true,
                    needs_passphrase: false,
                    message: format!("Enter SSH password for {}@{}.", username, target.host),
                })?;

            authenticate_password_or_kbd(session, username, password)?;
        }
        AuthMethod::Auto => {
            if session.userauth_agent(username).is_ok() && session.authenticated() {
                debug!("SSH authenticated via SSH agent");
                return Ok(());
            }

            if !target.identity_files.is_empty()
                && try_private_key_files(
                    session,
                    username,
                    &target.identity_files,
                    req.passphrase.as_deref(),
                )?
            {
                debug!("SSH authenticated via private key");
                return Ok(());
            }

            if let Some(password) = req.password.as_deref().filter(|p| !p.is_empty()) {
                authenticate_password_or_kbd(session, username, password)?;
            } else {
                debug!("SSH Auto auth requires password prompt");
                return Err(SshError::AuthRequired {
                    needs_password: true,
                    needs_passphrase: false,
                    message: format!(
                        "SSH agent/key auth did not succeed. Enter password for {}@{}.",
                        username, target.host
                    ),
                });
            }
        }
    }

    if !session.authenticated() {
        warn!("Server rejected SSH authentication for '{}'", username);
        return Err(SshError::AuthenticationFailed(
            "Server rejected SSH authentication.".to_string(),
        ));
    }

    debug!("SSH authentication succeeded for '{}'", username);
    Ok(())
}

fn authenticate_password_or_kbd(
    session: &Session,
    username: &str,
    password: &str,
) -> Result<(), SshError> {
    if session.userauth_password(username, password).is_ok() && session.authenticated() {
        return Ok(());
    }

    let mut prompter = PasswordKeyboardInteractive { password };
    if session
        .userauth_keyboard_interactive(username, &mut prompter)
        .is_ok()
        && session.authenticated()
    {
        return Ok(());
    }

    Err(SshError::AuthenticationFailed(format!(
        "Password authentication failed for '{}'.",
        username
    )))
}

fn run_exec(session: &Session, command: &str) -> Result<(i32, String, String), SshError> {
    let mut channel = session
        .channel_session()
        .map_err(|e| SshError::RemoteCommandFailed(e.to_string()))?;
    channel
        .exec(command)
        .map_err(|e| SshError::RemoteCommandFailed(e.to_string()))?;

    let mut stdout = String::new();
    let mut stderr = String::new();
    let _ = channel.read_to_string(&mut stdout);
    let _ = channel.stderr().read_to_string(&mut stderr);
    let _ = channel.wait_close();
    let exit_status = channel.exit_status().unwrap_or(-1);
    Ok((exit_status, stdout, stderr))
}

pub fn distro_tmux_install_command(os_id: Option<&str>) -> String {
    match os_id.unwrap_or("").to_lowercase().as_str() {
        "ubuntu" | "debian" | "linuxmint" | "pop" | "raspbian" => {
            "sudo apt update && sudo apt install -y tmux".to_string()
        }
        "fedora" | "rhel" | "rocky" | "almalinux" | "centos" => {
            "sudo dnf install -y tmux".to_string()
        }
        "arch" | "manjaro" | "endeavouros" => "sudo pacman -S tmux".to_string(),
        "opensuse-leap" | "opensuse-tumbleweed" | "sles" => {
            "sudo zypper install -y tmux".to_string()
        }
        "alpine" => "sudo apk add tmux".to_string(),
        _ => "Install tmux using your distribution's package manager (e.g. apt, dnf, pacman, or apk).".to_string(),
    }
}

fn parse_os_release(raw: &str) -> (Option<String>, Option<String>) {
    let mut pretty = None;
    let mut id = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("PRETTY_NAME=") {
            pretty = Some(val.trim_matches('"').trim_matches('\'').to_string());
        } else if let Some(val) = trimmed.strip_prefix("ID=") {
            id = Some(val.trim_matches('"').trim_matches('\'').to_string());
        }
    }
    (pretty, id)
}

fn parse_tmux_version_supported(version_str: &str) -> Result<(), String> {
    // Expected strings such as "tmux 3.4", "tmux 3.3a", "tmux next-3.5"
    let token = version_str
        .split_whitespace()
        .nth(1)
        .unwrap_or(version_str.trim());
    let cleaned = token.trim_start_matches("next-");
    let mut parts = cleaned.split('.');
    let major: u32 = parts
        .next()
        .and_then(|p| {
            p.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        })
        .unwrap_or(0);
    let minor: u32 = parts
        .next()
        .and_then(|p| {
            p.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        })
        .unwrap_or(0);

    if major == 0 {
        return Ok(());
    }
    if major < 2 || (major == 2 && minor < 6) {
        return Err(format!(
            "{} is too old for control mode (tmux 2.6+ required, 3.2+ recommended)",
            version_str.trim()
        ));
    }
    Ok(())
}

pub fn probe_remote_tmux(
    session: &Session,
    session_name: &str,
) -> Result<RemoteTmuxProbe, SshError> {
    validate_tmux_identifier(TMUX_SOCKET_NAME).map_err(SshError::InvalidProfile)?;
    validate_tmux_identifier(session_name).map_err(SshError::InvalidProfile)?;

    let (_, os_raw, _) = run_exec(session, "cat /etc/os-release 2>/dev/null || true")?;
    let (os_pretty_name, os_id) = parse_os_release(&os_raw);

    let (tmux_code, tmux_out, tmux_err) =
        run_exec(session, "command -v tmux >/dev/null 2>&1 && tmux -V")?;
    if tmux_code != 0 || tmux_out.trim().is_empty() {
        let distro_name = os_pretty_name
            .clone()
            .unwrap_or_else(|| "Remote Linux server".to_string());
        let install_command = distro_tmux_install_command(os_id.as_deref());
        debug!("tmux missing on remote host: {}", tmux_err.trim());
        return Err(SshError::TmuxMissing {
            distro_name,
            install_command,
        });
    }

    let tmux_version = tmux_out.lines().next().unwrap_or("").trim().to_string();
    parse_tmux_version_supported(&tmux_version).map_err(SshError::TmuxIncompatible)?;

    let check_cmd = format!(
        "tmux -L {} list-windows -t {} -F '#{{window_id}}' 2>/dev/null",
        posix_single_quote(TMUX_SOCKET_NAME),
        posix_single_quote(session_name)
    );
    let (win_code, win_out, _) = run_exec(session, &check_cmd)?;
    let (session_exists, window_count) = if win_code == 0 {
        let count = win_out
            .lines()
            .filter(|line| line.trim().starts_with('@'))
            .count() as u32;
        (true, count)
    } else {
        (false, 0)
    };

    Ok(RemoteTmuxProbe {
        tmux_version,
        session_exists,
        window_count,
        os_pretty_name,
        os_id,
    })
}

type HandshakeFailure = (SshError, Option<(ssh2::Error, Session, bool)>);

fn handshake_once(
    std_stream: StdTcpStream,
    params: &HostParams,
    timeout: Duration,
    apply_ssh_config_algos: bool,
) -> Result<(Session, Poll, Events), HandshakeFailure> {
    let mut mio_tcp = MioTcpStream::from_std(std_stream);

    let poll = Poll::new().map_err(|e| (SshError::Io(e.to_string()), None))?;
    let events = Events::with_capacity(1024);
    poll.registry()
        .register(
            &mut mio_tcp,
            SSH_TOKEN,
            Interest::WRITABLE | Interest::READABLE,
        )
        .map_err(|e| (SshError::Io(e.to_string()), None))?;

    let mut session =
        Session::new().map_err(|e| (SshError::HandshakeFailed(e.to_string()), None))?;
    if app_debug::is_trace() {
        session.trace(TraceFlags::ERROR | TraceFlags::KEX);
    } else if app_debug::is_enabled() {
        session.trace(TraceFlags::ERROR);
    }
    let used_custom = configure_session(&mut session, params, apply_ssh_config_algos);
    session.set_timeout(timeout.as_millis().min(u32::MAX as u128) as u32);
    session.set_tcp_stream(mio_tcp);
    session.set_blocking(true);

    let t0 = Instant::now();
    match session.handshake() {
        Ok(()) => {
            debug!(
                "SSH handshake succeeded in {}ms (kex={:?}, hostkey={:?}, crypt={:?}, mac={:?})",
                t0.elapsed().as_millis(),
                session.methods(MethodType::Kex),
                session.methods(MethodType::HostKey),
                session.methods(MethodType::CryptCs),
                session.methods(MethodType::MacCs),
            );
            Ok((session, poll, events))
        }
        Err(err) => {
            warn!(
                "SSH handshake failed after {}ms (custom_algos={}): {}",
                t0.elapsed().as_millis(),
                used_custom,
                err
            );
            Err((
                SshError::HandshakeFailed(err.to_string()),
                Some((err, session, used_custom)),
            ))
        }
    }
}

fn establish_authenticated_session(
    req: &SshConnectRequest,
) -> Result<(ResolvedTarget, Session, Poll, Events), SshError> {
    let total_t0 = Instant::now();
    let target = resolve_target(&req.profile)?;
    let timeout = Duration::from_secs(req.connect_timeout_secs.max(3) as u64);
    info!(
        "SSH connecting to {}@{}:{} (profile='{}', timeout={}s)",
        target.username,
        target.host,
        target.port,
        req.profile.name,
        timeout.as_secs()
    );

    let tcp_t0 = Instant::now();
    let std_stream = connect_tcp_with_timeout(&target.host, target.port, timeout)?;
    debug!("TCP connected in {}ms", tcp_t0.elapsed().as_millis());

    let (session, poll, events) = match handshake_once(std_stream, &target.params, timeout, true) {
        Ok(ok) => ok,
        Err((fallback_err, None)) => return Err(fallback_err),
        Err((_, Some((err, failed_session, used_custom)))) => {
            if used_custom && err.code() == ssh2::ErrorCode::Session(-8) {
                warn!(
                        "SSH KEX failed with ~/.ssh/config algorithm overrides ({}); retrying with defaults",
                        err
                    );
                let retry_stream = connect_tcp_with_timeout(&target.host, target.port, timeout)?;
                match handshake_once(retry_stream, &target.params, timeout, false) {
                    Ok(ok) => ok,
                    Err((e, None)) => return Err(e),
                    Err((_, Some((retry_err, retry_session, _)))) => {
                        let detail = if retry_err.code() == ssh2::ErrorCode::Session(-8) {
                            diagnose_kex_failure(
                                &target.host,
                                target.port,
                                timeout,
                                &retry_session,
                                &retry_err,
                            )
                        } else {
                            retry_err.to_string()
                        };
                        return Err(SshError::HandshakeFailed(detail));
                    }
                }
            } else {
                let detail = if err.code() == ssh2::ErrorCode::Session(-8) {
                    diagnose_kex_failure(&target.host, target.port, timeout, &failed_session, &err)
                } else {
                    err.to_string()
                };
                return Err(SshError::HandshakeFailed(detail));
            }
        }
    };

    let host_label = format!("{}:{}", target.host, target.port);
    match known_hosts::verify_host_key(
        &session,
        &target.host,
        target.port,
        req.trust_fingerprint_once.as_deref(),
    )
    .map_err(SshError::HandshakeFailed)?
    {
        HostKeyStatus::Matched => {
            debug!("SSH host key verified for {}", host_label);
        }
        HostKeyStatus::Unknown(details) => {
            debug!(
                "SSH host key unknown for {} (type={}, fp={})",
                host_label, details.key_type, details.fingerprint_sha256
            );
            let _ = session.disconnect(Some(DisconnectCode::HostKeyNotVerifiable), "", None);
            return Err(SshError::HostKeyUnknown(host_label, Box::new(details)));
        }
        HostKeyStatus::Mismatched(details) => {
            warn!(
                "SSH host key MISMATCH for {} (type={}, fp={})",
                host_label, details.key_type, details.fingerprint_sha256
            );
            let _ = session.disconnect(Some(DisconnectCode::HostKeyNotVerifiable), "", None);
            return Err(SshError::HostKeyMismatch(host_label, Box::new(details)));
        }
    }

    if let Err(err) = authenticate_session(&session, &target, req) {
        let _ = session.disconnect(Some(DisconnectCode::AuthCancelledByUser), "", None);
        return Err(err);
    }

    // Clear blocking handshake timeout and enable keepalive now that KEX and auth succeeded.
    session.set_timeout(0);
    let keepalive = resolve_keepalive_secs(req.keepalive_secs, &target.params);
    if keepalive > 0 {
        session.set_keepalive(true, keepalive);
    }
    info!(
        "SSH session ready for {}@{}:{} in {}ms (keepalive={}s)",
        target.username,
        target.host,
        target.port,
        total_t0.elapsed().as_millis(),
        keepalive
    );

    Ok((target, session, poll, events))
}

pub fn connect_and_probe(req: &SshConnectRequest) -> Result<(SSHData, RemoteTmuxProbe), SshError> {
    let (target, session, poll, events) = establish_authenticated_session(req)?;
    let session_name = req.profile.tmux_session_name();
    let probe_t0 = Instant::now();
    let probe = probe_remote_tmux(&session, &session_name)?;
    debug!(
        "Remote tmux probe finished in {}ms (version='{}', session_exists={}, windows={}, os={:?})",
        probe_t0.elapsed().as_millis(),
        probe.tmux_version,
        probe.session_exists,
        probe.window_count,
        probe.os_id,
    );

    let target_label = format!("{}@{}:{}", target.username, target.host, target.port);
    Ok((
        SSHData {
            target_label,
            session,
            poll,
            events,
        },
        probe,
    ))
}

/// Probes remote tmux status for a profile without attaching a control-mode client.
pub fn probe_workspace_status(req: &SshConnectRequest) -> Result<RemoteTmuxProbe, SshError> {
    let (_, session, _, _) = establish_authenticated_session(req)?;
    let session_name = req.profile.tmux_session_name();
    let probe = probe_remote_tmux(&session, &session_name);
    let _ = session.disconnect(Some(DisconnectCode::ByApplication), "Probe finished", None);
    probe
}

/// Explicitly terminates ONLY the application-owned tmux session on the isolated socket.
/// Unrelated personal tmux sessions on the default socket or other workspaces are untouched.
pub fn terminate_remote_workspace(req: &SshConnectRequest) -> Result<(), SshError> {
    let session_name = req.profile.tmux_session_name();
    validate_tmux_identifier(TMUX_SOCKET_NAME).map_err(SshError::InvalidProfile)?;
    validate_tmux_identifier(&session_name).map_err(SshError::InvalidProfile)?;

    let (_, session, _, _) = establish_authenticated_session(req)?;
    let cmd = format!(
        "tmux -L {} kill-session -t {} 2>&1 || true",
        posix_single_quote(TMUX_SOCKET_NAME),
        posix_single_quote(&session_name)
    );
    let res = run_exec(&session, &cmd);
    let _ = session.disconnect(
        Some(DisconnectCode::ByApplication),
        "Workspace terminated",
        None,
    );
    res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_addr_formatting_supports_ipv4_ipv6_and_hostnames() {
        assert_eq!(format_socket_addr("192.0.2.10", 22), "192.0.2.10:22");
        assert_eq!(
            format_socket_addr("2001:db8::1", 2222),
            "[2001:db8::1]:2222"
        );
        assert_eq!(
            format_socket_addr("[2001:db8::1]", 2222),
            "[2001:db8::1]:2222"
        );
        assert_eq!(
            format_socket_addr("vps.example.com", 22),
            "vps.example.com:22"
        );
    }

    #[test]
    fn tmux_version_check_accepts_modern_and_rejects_old() {
        assert!(parse_tmux_version_supported("tmux 3.4").is_ok());
        assert!(parse_tmux_version_supported("tmux 3.3a").is_ok());
        assert!(parse_tmux_version_supported("tmux next-3.5").is_ok());
        assert!(parse_tmux_version_supported("tmux 2.6").is_ok());
        assert!(parse_tmux_version_supported("tmux 2.3").is_err());
        assert!(parse_tmux_version_supported("tmux 1.8").is_err());
    }

    #[test]
    fn distro_install_hints_cover_major_linux_distros() {
        assert!(distro_tmux_install_command(Some("ubuntu")).contains("apt"));
        assert!(distro_tmux_install_command(Some("debian")).contains("apt"));
        assert!(distro_tmux_install_command(Some("fedora")).contains("dnf"));
        assert!(distro_tmux_install_command(Some("arch")).contains("pacman"));
        assert!(distro_tmux_install_command(Some("alpine")).contains("apk"));
    }

    #[test]
    fn libssh2_supports_modern_kex_and_hostkeys() {
        let session = Session::new().unwrap();
        let kex = session.supported_algs(MethodType::Kex).unwrap();
        let hostkey = session.supported_algs(MethodType::HostKey).unwrap();
        let crypt = session.supported_algs(MethodType::CryptCs).unwrap();
        let mac = session.supported_algs(MethodType::MacCs).unwrap();
        eprintln!("KEX: {:?}", kex);
        eprintln!("HOSTKEY: {:?}", hostkey);
        eprintln!("CRYPT: {:?}", crypt);
        eprintln!("MAC: {:?}", mac);
        assert!(kex.contains(&"curve25519-sha256"));
        assert!(hostkey.contains(&"ssh-ed25519"));
    }

    #[test]
    fn merge_supported_prefs_preserves_fallbacks() {
        let supported = ["curve25519-sha256", "ecdh-sha2-nistp256", "ssh-rsa"];
        let merged = merge_supported_prefs(
            &["+ssh-rsa".to_string(), "unknown-alg".to_string()],
            &supported,
        )
        .unwrap();
        assert_eq!(merged, "ssh-rsa,curve25519-sha256,ecdh-sha2-nistp256");
    }

    #[test]
    fn configure_session_leaves_keepalive_disabled_until_post_handshake() {
        let mut session = Session::new().unwrap();
        let params = SshConfig::default().query("example.com");
        configure_session(&mut session, &params, true);
        // keepalive_send returns 0 seconds_to_next only when keepalive_interval == 0.
        assert_eq!(session.keepalive_send().unwrap(), 0);
        assert_eq!(resolve_keepalive_secs(30, &params), 30);
        assert_eq!(resolve_keepalive_secs(0, &params), 0);
    }

    #[test]
    fn parse_kexinit_extracts_server_algorithm_lists() {
        let mut payload = vec![20u8];
        payload.extend_from_slice(&[0u8; 16]);
        for list in [
            "mlkem768x25519-sha256",
            "ssh-ed25519",
            "aes256-gcm@openssh.com",
            "aes256-gcm@openssh.com",
            "hmac-sha2-256",
        ] {
            let bytes = list.as_bytes();
            payload.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            payload.extend_from_slice(bytes);
        }
        let offer = parse_kexinit_payload("SSH-2.0-OpenSSH_10.0".into(), &payload).unwrap();
        assert_eq!(offer.banner, "SSH-2.0-OpenSSH_10.0");
        assert_eq!(offer.kex, vec!["mlkem768x25519-sha256"]);
        assert_eq!(offer.hostkey, vec!["ssh-ed25519"]);
        assert_eq!(offer.crypt_cs, vec!["aes256-gcm@openssh.com"]);
        assert_eq!(offer.mac_cs, vec!["hmac-sha2-256"]);
    }
}
