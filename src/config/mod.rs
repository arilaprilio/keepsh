use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

use gtk4::{gdk::RGBA, pango::FontDescription};
use log::warn;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use terminal::{
    apply_color_scheme_preset, color_scheme_preset_names, ColorScheme, CursorBlinkMode,
    CursorShape, TerminalConfig,
};
pub use tmux::TmuxConfig;

use crate::keyboard::Keybindings;

mod terminal;
mod tmux;

pub const INITIAL_WIDTH: i32 = 960;
pub const INITIAL_HEIGHT: i32 = 660;
pub const APPLICATION_TITLE: &str = "Keepsh";
pub const APPLICATION_ID: &str = "com.keepsh.App";
pub const SPLIT_HANDLE_WIDTH: i32 = 10;
pub const SPLIT_VISUAL_WIDTH: i32 = 2;
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExitBehavior {
    /// Detach remote tmux sessions and close the window immediately.
    #[default]
    SaveAndExit,
    /// Show the Save & Exit / Terminate Workspace confirmation dialog on window close.
    AskOnClose,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct SshPreferences {
    #[serde(default = "default_keepalive_secs")]
    pub keepalive_interval_secs: u32,
    #[serde(default = "default_connect_timeout_secs")]
    pub connect_timeout_secs: u32,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    #[serde(default = "default_max_reconnect_backoff_secs")]
    pub max_reconnect_backoff_secs: u32,
    #[serde(default = "default_max_reconnect_attempts")]
    pub max_reconnect_attempts: u32,
}

impl Default for SshPreferences {
    fn default() -> Self {
        Self {
            keepalive_interval_secs: default_keepalive_secs(),
            connect_timeout_secs: default_connect_timeout_secs(),
            auto_reconnect: true,
            max_reconnect_backoff_secs: default_max_reconnect_backoff_secs(),
            max_reconnect_attempts: default_max_reconnect_attempts(),
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct WorkspaceDefaults {
    #[serde(default)]
    pub exit_behavior: ExitBehavior,
    #[serde(default = "default_true")]
    pub confirm_close_tab: bool,
    #[serde(default = "default_true")]
    pub restore_window_geometry: bool,
    #[serde(default)]
    pub default_startup_directory: String,
    #[serde(default)]
    pub appearance: AppearanceMode,
    #[serde(default = "default_true")]
    pub inherit_remote_cwd: bool,
    #[serde(default = "default_tab_naming")]
    pub default_tab_title: String,
}

impl Default for WorkspaceDefaults {
    fn default() -> Self {
        Self {
            exit_behavior: ExitBehavior::SaveAndExit,
            confirm_close_tab: true,
            restore_window_geometry: true,
            default_startup_directory: String::new(),
            appearance: AppearanceMode::System,
            inherit_remote_cwd: true,
            default_tab_title: default_tab_naming(),
        }
    }
}

fn default_keepalive_secs() -> u32 {
    30
}

fn default_connect_timeout_secs() -> u32 {
    10
}

fn default_max_reconnect_backoff_secs() -> u32 {
    30
}

fn default_max_reconnect_attempts() -> u32 {
    0 // 0 means keep retrying until user cancels or closes window
}

fn default_true() -> bool {
    true
}

fn default_tab_naming() -> String {
    "Shell".to_string()
}

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

#[derive(Deserialize, Serialize, Clone)]
pub struct GlobalConfig {
    #[serde(default, skip)]
    path: Option<PathBuf>,
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub terminal: TerminalConfig,
    #[serde(default)]
    pub tmux: TmuxConfig,
    #[serde(default)]
    pub ssh: SshPreferences,
    #[serde(default)]
    pub workspace: WorkspaceDefaults,
    #[serde(default)]
    pub keybindings: Keybindings,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self::load_from_default_path()
    }
}

impl GlobalConfig {
    pub fn in_memory_default() -> Self {
        Self {
            path: None,
            schema_version: CONFIG_SCHEMA_VERSION,
            terminal: TerminalConfig::default(),
            tmux: TmuxConfig::default(),
            ssh: SshPreferences::default(),
            workspace: WorkspaceDefaults::default(),
            keybindings: Keybindings::default(),
        }
    }

    pub fn load_from_default_path() -> Self {
        let Some(dir) = app_config_dir() else {
            return Self::in_memory_default();
        };
        let config_path = dir.join("config.toml");
        Self::load_from_path(config_path)
    }

    pub fn load_from_path(config_path: PathBuf) -> Self {
        let mut config = if config_path.exists() {
            match fs::read_to_string(&config_path) {
                Ok(raw) => match toml::from_str::<GlobalConfig>(&raw) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        warn!(
                            "Failed to parse config at {}: {}; using defaults",
                            config_path.display(),
                            err
                        );
                        Self::in_memory_default()
                    }
                },
                Err(err) => {
                    warn!(
                        "Failed to read config at {}: {}; using defaults",
                        config_path.display(),
                        err
                    );
                    Self::in_memory_default()
                }
            }
        } else {
            Self::in_memory_default()
        };

        config.migrate();
        config.path = Some(config_path);
        config.save_sync();
        config
    }

    fn migrate(&mut self) {
        if self.schema_version < CONFIG_SCHEMA_VERSION {
            self.schema_version = CONFIG_SCHEMA_VERSION;
        }
    }

    pub fn save_sync(&self) {
        if let Some(path) = &self.path {
            match toml::to_string_pretty(self) {
                Ok(serialized) => {
                    if let Err(err) = atomic_write_file(path, serialized.as_bytes()) {
                        warn!("Failed to write config {}: {}", path.display(), err);
                    }
                }
                Err(err) => warn!("Failed to serialize config: {}", err),
            }
        }
    }

    pub fn write_config_to_file(&self) {
        static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);
        static WRITE_LOCK: Mutex<()> = Mutex::new(());

        if let Some(path) = &self.path {
            let path = path.clone();
            let seq = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
            match toml::to_string_pretty(self) {
                Ok(serialized) => {
                    gtk4::gio::spawn_blocking(move || {
                        let _guard = WRITE_LOCK.lock().ok();
                        if SAVE_SEQ.load(Ordering::SeqCst) != seq {
                            return;
                        }
                        if let Err(err) = atomic_write_file(&path, serialized.as_bytes()) {
                            warn!("Failed to write config {}: {}", path.display(), err);
                        }
                    });
                }
                Err(err) => warn!("Failed to serialize config: {}", err),
            }
        }
    }
}

pub fn app_config_dir() -> Option<PathBuf> {
    if let Some(base) = dirs::config_dir() {
        return Some(base.join("keepsh"));
    }
    dirs::home_dir().map(|h| h.join(".config").join("keepsh"))
}

pub fn app_data_dir() -> Option<PathBuf> {
    if let Some(base) = dirs::data_dir() {
        return Some(base.join("keepsh"));
    }
    dirs::home_dir().map(|h| h.join(".local").join("share").join("keepsh"))
}

/// Write bytes to a sibling temporary file, fsync, and atomically rename into place.
pub fn atomic_write_file(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        file_name,
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = path.with_file_name(tmp_name);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }

    let write_res = (|| -> std::io::Result<()> {
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    drop(file);
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct IvyColor(pub RGBA);

impl<'de> Deserialize<'de> for IvyColor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let hex = String::deserialize(deserializer)?;
        RGBA::parse(&hex)
            .map(IvyColor)
            .map_err(|err| serde::de::Error::custom(format!("Invalid color '{}': {}", hex, err)))
    }
}

impl Serialize for IvyColor {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_hex())
    }
}

impl IvyColor {
    pub fn parse_or(hex: &str, fallback: RGBA) -> Self {
        Self(RGBA::parse(hex).unwrap_or(fallback))
    }

    pub fn to_hex(&self) -> String {
        let rgba = self.0;
        let red = (rgba.red() * 255.).round() as i32;
        let green = (rgba.green() * 255.).round() as i32;
        let blue = (rgba.blue() * 255.).round() as i32;
        format!("#{:02X}{:02X}{:02X}", red, green, blue)
    }

    pub fn with_alpha(&self, alpha: f32) -> RGBA {
        RGBA::new(
            self.0.red(),
            self.0.green(),
            self.0.blue(),
            alpha.clamp(0.2, 1.0),
        )
    }
}

impl From<RGBA> for IvyColor {
    fn from(value: RGBA) -> Self {
        Self(value)
    }
}

impl From<IvyColor> for RGBA {
    fn from(value: IvyColor) -> Self {
        value.0
    }
}

impl AsRef<RGBA> for IvyColor {
    fn as_ref(&self) -> &RGBA {
        &self.0
    }
}

#[derive(Clone, Default, Debug)]
pub struct IvyFont(FontDescription);

impl IvyFont {
    pub fn new(font: &str) -> Self {
        Self(FontDescription::from_string(font))
    }

    pub fn size_points(&self) -> f64 {
        let size = self.0.size();
        if size <= 0 {
            12.0
        } else {
            f64::from(size) / f64::from(gtk4::pango::SCALE)
        }
    }

    pub fn with_size_points(&self, pts: f64) -> Self {
        let mut desc = self.0.clone();
        let clamped = pts.clamp(6.0, 48.0);
        desc.set_size((clamped * f64::from(gtk4::pango::SCALE)).round() as i32);
        Self(desc)
    }
}

impl<'de> Deserialize<'de> for IvyFont {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let font_description = String::deserialize(deserializer)?;
        Ok(IvyFont(FontDescription::from_string(&font_description)))
    }
}

impl Serialize for IvyFont {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0.to_str())
    }
}

impl From<FontDescription> for IvyFont {
    fn from(value: FontDescription) -> Self {
        Self(value)
    }
}

impl From<IvyFont> for FontDescription {
    fn from(value: IvyFont) -> Self {
        value.0
    }
}

impl AsRef<FontDescription> for IvyFont {
    fn as_ref(&self) -> &FontDescription {
        &self.0
    }
}
