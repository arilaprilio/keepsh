use gtk4::gdk::RGBA;
use serde::{Deserialize, Serialize};

use super::{IvyColor, IvyFont};

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    #[default]
    Block,
    IBeam,
    Underline,
}

impl CursorShape {
    pub fn to_vte(self) -> vte4::CursorShape {
        match self {
            Self::Block => vte4::CursorShape::Block,
            Self::IBeam => vte4::CursorShape::Ibeam,
            Self::Underline => vte4::CursorShape::Underline,
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorBlinkMode {
    #[default]
    System,
    On,
    Off,
}

impl CursorBlinkMode {
    pub fn to_vte(self) -> vte4::CursorBlinkMode {
        match self {
            Self::System => vte4::CursorBlinkMode::System,
            Self::On => vte4::CursorBlinkMode::On,
            Self::Off => vte4::CursorBlinkMode::Off,
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct TerminalConfig {
    #[serde(default = "default_color_scheme_name")]
    pub color_scheme: String,
    #[serde(default = "default_font")]
    pub font: IvyFont,
    #[serde(default = "default_scrollback_lines")]
    pub scrollback_lines: u32,
    #[serde(default = "default_foreground")]
    pub foreground: IvyColor,
    #[serde(default = "default_background")]
    pub background: IvyColor,
    #[serde(default = "default_standard_colors")]
    pub standard_colors: [IvyColor; 8],
    #[serde(default = "default_bright_colors")]
    pub bright_colors: [IvyColor; 8],
    #[serde(default = "default_split_handle_color")]
    pub split_handle_color: IvyColor,
    #[serde(default)]
    pub terminal_bell: bool,
    #[serde(default)]
    pub cursor_shape: CursorShape,
    #[serde(default)]
    pub cursor_blink: CursorBlinkMode,
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    #[serde(default)]
    pub copy_on_select: bool,
    #[serde(default = "default_true")]
    pub bracketed_paste: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            color_scheme: default_color_scheme_name(),
            font: default_font(),
            scrollback_lines: default_scrollback_lines(),
            foreground: default_foreground(),
            background: default_background(),
            standard_colors: default_standard_colors(),
            bright_colors: default_bright_colors(),
            split_handle_color: default_split_handle_color(),
            terminal_bell: false,
            cursor_shape: CursorShape::Block,
            cursor_blink: CursorBlinkMode::System,
            opacity: default_opacity(),
            copy_on_select: false,
            bracketed_paste: true,
        }
    }
}

pub struct ColorScheme {
    colors: [RGBA; 16],
}

impl ColorScheme {
    pub fn new(config: &TerminalConfig) -> Self {
        let mut colors = [RGBA::BLACK; 16];
        for (i, color) in config.standard_colors.iter().enumerate() {
            colors[i] = color.0;
        }
        for (i, color) in config.bright_colors.iter().enumerate() {
            colors[i + 8] = color.0;
        }
        Self { colors }
    }

    pub fn get(&self) -> Vec<&RGBA> {
        self.colors.iter().collect()
    }
}

pub fn color_scheme_preset_names() -> &'static [&'static str] {
    &[
        "Adwaita Dark",
        "Adwaita Light",
        "Gruvbox Dark",
        "Solarized Dark",
        "Nord",
        "Custom",
    ]
}

pub fn apply_color_scheme_preset(config: &mut TerminalConfig, name: &str) -> bool {
    let parsed = |hex: &str| IvyColor::parse_or(hex, RGBA::BLACK);
    let palette = match name {
        "Adwaita Dark" => (
            "#FFFFFF",
            "#1E1E1E",
            "#3A3A3A",
            [
                "#241F31", "#C01C28", "#2EC27E", "#F5C211", "#1E78E4", "#9841BB", "#0AB9DC",
                "#C0BFBC",
            ],
            [
                "#5E5C64", "#ED333B", "#57E389", "#F8E45C", "#51A1FF", "#C061CB", "#4FD2FD",
                "#F6F5F4",
            ],
        ),
        "Adwaita Light" => (
            "#241F31",
            "#FAFAFA",
            "#D0D0D0",
            [
                "#241F31", "#C01C28", "#26A269", "#A2734C", "#12488B", "#A347BA", "#2AA1B3",
                "#D0CFCC",
            ],
            [
                "#5E5C64", "#F66151", "#33DA7A", "#E9AD0C", "#2A7BDE", "#C061CB", "#33C7DE",
                "#FFFFFF",
            ],
        ),
        "Gruvbox Dark" => (
            "#EBDBB2",
            "#282828",
            "#504945",
            [
                "#282828", "#CC241D", "#98971A", "#D79921", "#458588", "#B16286", "#689D6A",
                "#A89984",
            ],
            [
                "#928374", "#FB4934", "#B8BB26", "#FABD2F", "#83A598", "#D3869B", "#8EC07C",
                "#EBDBB2",
            ],
        ),
        "Solarized Dark" => (
            "#839496",
            "#002B36",
            "#073642",
            [
                "#073642", "#DC322F", "#859900", "#B58900", "#268BD2", "#D33682", "#2AA198",
                "#EEE8D5",
            ],
            [
                "#002B36", "#CB4B16", "#586E75", "#657B83", "#839496", "#6C71C4", "#93A1A1",
                "#FDF6E3",
            ],
        ),
        "Nord" => (
            "#D8DEE9",
            "#2E3440",
            "#4C566A",
            [
                "#3B4252", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD", "#88C0D0",
                "#E5E9F0",
            ],
            [
                "#4C566A", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD", "#8FBCBB",
                "#ECEFF4",
            ],
        ),
        _ => return false,
    };

    config.color_scheme = name.to_string();
    config.foreground = parsed(palette.0);
    config.background = parsed(palette.1);
    config.split_handle_color = parsed(palette.2);
    config.standard_colors = palette.3.map(parsed);
    config.bright_colors = palette.4.map(parsed);
    true
}

pub fn default_color_scheme_name() -> String {
    "Adwaita Dark".to_string()
}

pub fn default_font() -> IvyFont {
    IvyFont::new("Monospace 11")
}

pub fn default_scrollback_lines() -> u32 {
    10_000
}

pub fn default_opacity() -> f64 {
    1.0
}

fn default_true() -> bool {
    true
}

pub fn default_foreground() -> IvyColor {
    IvyColor::parse_or("#FFFFFF", RGBA::WHITE)
}

pub fn default_background() -> IvyColor {
    IvyColor::parse_or("#1E1E1E", RGBA::BLACK)
}

pub fn default_split_handle_color() -> IvyColor {
    IvyColor::parse_or("#3A3A3A", RGBA::WHITE)
}

pub fn default_standard_colors() -> [IvyColor; 8] {
    [
        IvyColor::parse_or("#241F31", RGBA::BLACK),
        IvyColor::parse_or("#C01C28", RGBA::RED),
        IvyColor::parse_or("#2EC27E", RGBA::GREEN),
        IvyColor::parse_or("#F5C211", RGBA::WHITE),
        IvyColor::parse_or("#1E78E4", RGBA::BLUE),
        IvyColor::parse_or("#9841BB", RGBA::WHITE),
        IvyColor::parse_or("#0AB9DC", RGBA::WHITE),
        IvyColor::parse_or("#C0BFBC", RGBA::WHITE),
    ]
}

pub fn default_bright_colors() -> [IvyColor; 8] {
    [
        IvyColor::parse_or("#5E5C64", RGBA::BLACK),
        IvyColor::parse_or("#ED333B", RGBA::RED),
        IvyColor::parse_or("#57E389", RGBA::GREEN),
        IvyColor::parse_or("#F8E45C", RGBA::WHITE),
        IvyColor::parse_or("#51A1FF", RGBA::BLUE),
        IvyColor::parse_or("#C061CB", RGBA::WHITE),
        IvyColor::parse_or("#4FD2FD", RGBA::WHITE),
        IvyColor::parse_or("#F6F5F4", RGBA::WHITE),
    ]
}
