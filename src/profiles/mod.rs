mod store;

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use store::{ProfileSort, ProfileStore};

/// Dedicated tmux socket name isolating managed workspaces from personal tmux sessions.
pub const TMUX_SOCKET_NAME: &str = "keepsh";

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    /// Try SSH agent, then configured private key, then password.
    #[default]
    Auto,
    SshAgent,
    PrivateKey,
    Password,
}

impl AuthMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic (Agent, Key, Password)",
            Self::SshAgent => "SSH Agent",
            Self::PrivateKey => "Private Key File",
            Self::Password => "Password (Secret Service)",
        }
    }

    pub fn all() -> &'static [AuthMethod] {
        &[
            AuthMethod::Auto,
            AuthMethod::SshAgent,
            AuthMethod::PrivateKey,
            AuthMethod::Password,
        ]
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
pub struct WorkspacePreferences {
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub scrollback_lines: Option<u32>,
    #[serde(default)]
    pub keepalive_interval_secs: Option<u32>,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct VpsProfile {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub auth_method: AuthMethod,
    #[serde(default)]
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub ssh_config_alias: Option<String>,
    #[serde(default)]
    pub startup_directory: Option<String>,
    #[serde(default)]
    pub color_scheme: Option<String>,
    #[serde(default)]
    pub accent_color: Option<String>,
    #[serde(default)]
    pub icon_name: Option<String>,
    #[serde(default)]
    pub last_connected: Option<i64>,
    #[serde(default)]
    pub preferences: WorkspacePreferences,
}

fn default_ssh_port() -> u16 {
    22
}

impl VpsProfile {
    pub fn new(
        name: impl Into<String>,
        host: impl Into<String>,
        username: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            host: host.into(),
            port: 22,
            username: username.into(),
            auth_method: AuthMethod::Auto,
            private_key_path: None,
            ssh_config_alias: None,
            startup_directory: None,
            color_scheme: None,
            accent_color: None,
            icon_name: None,
            last_connected: None,
            preferences: WorkspacePreferences::default(),
        }
    }

    /// Deterministic remote tmux session identifier derived solely from immutable profile UUID.
    pub fn tmux_session_name(&self) -> String {
        let simple = self.id.simple().to_string();
        format!("keepsh_{}", &simple[..12])
    }

    pub fn display_endpoint(&self) -> String {
        let target = if !self.host.trim().is_empty() {
            self.host.trim()
        } else if let Some(alias) = &self.ssh_config_alias {
            alias.trim()
        } else {
            "unconfigured"
        };

        let user_prefix = if !self.username.trim().is_empty() {
            format!("{}@", self.username.trim())
        } else {
            String::new()
        };

        if self.port != 22 && !self.host.trim().is_empty() {
            if target.contains(':') && !target.starts_with('[') {
                format!("{}[{}]:{}", user_prefix, target, self.port)
            } else {
                format!("{}{}:{}", user_prefix, target, self.port)
            }
        } else {
            format!("{}{}", user_prefix, target)
        }
    }

    pub fn duplicate(&self) -> Self {
        let mut copy = self.clone();
        copy.id = Uuid::new_v4();
        copy.name = format!("{} (Copy)", self.name);
        copy.last_connected = None;
        copy
    }

    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Display name is required.".to_string());
        }
        if name.chars().any(|c| c.is_control()) {
            return Err("Display name must not contain control characters.".to_string());
        }

        let host = self.host.trim();
        let alias = self
            .ssh_config_alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if host.is_empty() && alias.is_none() {
            return Err("Hostname, IP address, or SSH config alias is required.".to_string());
        }
        if !host.is_empty() {
            if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err("Hostname must not contain spaces or control characters.".to_string());
            }
            if host.starts_with('-') {
                return Err("Hostname must not start with '-'.".to_string());
            }
        }
        if let Some(alias) = alias {
            if alias.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(
                    "SSH config alias must not contain spaces or control characters.".to_string(),
                );
            }
            if alias.starts_with('-') {
                return Err("SSH config alias must not start with '-'.".to_string());
            }
        }

        if self.port == 0 {
            return Err("SSH port must be between 1 and 65535.".to_string());
        }

        let username = self.username.trim();
        if username.is_empty() && alias.is_none() {
            return Err(
                "SSH username is required unless supplied by an SSH config alias.".to_string(),
            );
        }
        if username
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err("SSH username must not contain spaces or control characters.".to_string());
        }

        if self.auth_method == AuthMethod::PrivateKey {
            let key = self
                .private_key_path
                .as_deref()
                .map(str::trim)
                .unwrap_or("");
            if key.is_empty() {
                return Err(
                    "Private key path is required for private key authentication.".to_string(),
                );
            }
        }

        if let Some(dir) = &self.startup_directory {
            if dir.chars().any(|c| c == '\0' || c == '\n' || c == '\r') {
                return Err("Startup directory contains invalid control characters.".to_string());
            }
        }

        if let Some(color) = &self.accent_color {
            let trimmed = color.trim();
            if !trimmed.is_empty() && !is_valid_hex_color(trimmed) {
                return Err("Server color must be a valid hex color such as #3584E4.".to_string());
            }
        }

        Ok(())
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedTabMetadata {
    pub window_id: u32,
    pub name: String,
    pub pane_count: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceMetadata {
    pub last_window_width: Option<i32>,
    pub last_window_height: Option<i32>,
    pub last_selected_tab_id: Option<u32>,
    pub last_known_tab_count: Option<u32>,
    #[serde(default)]
    pub last_known_tabs: Vec<SavedTabMetadata>,
    pub last_known_os: Option<String>,
    #[serde(default)]
    pub session_was_active: bool,
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn is_valid_hex_color(s: &str) -> bool {
    let Some(hex) = s.strip_prefix('#') else {
        return false;
    };
    (hex.len() == 6 || hex.len() == 3) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_session_name_survives_rename() {
        let mut profile = VpsProfile::new("Prod", "192.0.2.10", "ubuntu");
        let before = profile.tmux_session_name();
        assert!(before.starts_with("keepsh_"));
        assert_eq!(before.len(), "keepsh_".len() + 12);
        assert!(before
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_'));

        profile.name = "Renamed Production Server".to_string();
        assert_eq!(profile.tmux_session_name(), before);
    }

    #[test]
    fn duplicate_creates_distinct_id_and_session() {
        let profile = VpsProfile::new("Prod", "192.0.2.10", "ubuntu");
        let dup = profile.duplicate();
        assert_ne!(profile.id, dup.id);
        assert_ne!(profile.tmux_session_name(), dup.tmux_session_name());
        assert_eq!(dup.name, "Prod (Copy)");
    }

    #[test]
    fn validation_rejects_injection_and_invalid_inputs() {
        let mut bad = VpsProfile::new("Test", "192.0.2.10; rm -rf /", "root");
        assert!(bad.validate().is_err());

        bad.host = "-oProxyCommand=evil".to_string();
        assert!(bad.validate().is_err());

        bad.host = "192.0.2.10".to_string();
        bad.port = 0;
        assert!(bad.validate().is_err());

        bad.port = 22;
        bad.startup_directory = Some("/srv/app\nwhoami".to_string());
        assert!(bad.validate().is_err());

        bad.startup_directory = Some("/srv/app".to_string());
        assert!(bad.validate().is_ok());
    }
}
