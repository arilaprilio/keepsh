use gtk4::{
    gdk::{Event, KeyEvent, KeyMatch, ModifierType},
    AlternativeTrigger, KeyvalTrigger, ShortcutTrigger,
};
use libadwaita::prelude::*;
use serde::{Deserialize, Serialize};

use super::{Direction, KeyboardAction};

#[derive(Clone)]
pub struct Keybinding {
    pub trigger: Option<ShortcutTrigger>,
    pub action: KeyboardAction,
    pub description: &'static str,
}

impl Keybinding {
    fn new(trigger: &str, action: KeyboardAction, description: &'static str) -> Self {
        Self {
            trigger: ShortcutTrigger::parse_string(trigger),
            action,
            description,
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Keybindings {
    #[serde(default = "default_new_tab")]
    new_tab: String,
    #[serde(default = "default_close_tab")]
    close_tab: String,
    #[serde(default = "default_new_window")]
    new_window: String,
    #[serde(default = "default_save_and_exit")]
    save_and_exit: String,
    #[serde(default = "default_copy_selection")]
    copy_selection: String,
    #[serde(default = "default_paste_clipboard")]
    paste_clipboard: String,
    #[serde(default = "default_search_terminal")]
    search_terminal: String,
    #[serde(default = "default_split_vertical")]
    split_vertical: String,
    #[serde(default = "default_split_horizontal")]
    split_horizontal: String,
    #[serde(default = "default_prev_tab")]
    prev_tab: String,
    #[serde(default = "default_next_tab")]
    next_tab: String,
    #[serde(default = "default_reconnect")]
    reconnect: String,
    #[serde(default = "default_zoom_in")]
    zoom_in: String,
    #[serde(default = "default_zoom_out")]
    zoom_out: String,
    #[serde(default = "default_zoom_reset")]
    zoom_reset: String,
    #[serde(default = "default_toggle_fullscreen")]
    toggle_fullscreen: String,
    #[serde(default = "default_close_pane")]
    close_pane: String,
    #[serde(default = "default_toggle_zoom")]
    toggle_zoom: String,
    #[serde(default = "default_move_right")]
    move_right: String,
    #[serde(default = "default_move_left")]
    move_left: String,
    #[serde(default = "default_move_up")]
    move_up: String,
    #[serde(default = "default_move_down")]
    move_down: String,
    #[serde(default = "default_rename_tab")]
    rename_tab: String,
    #[serde(default = "default_open_editor_cwd")]
    open_editor_cwd: String,
    #[serde(default = "default_clear_scrollback")]
    clear_scrollback: String,
    #[serde(default = "default_scroll_to_bottom")]
    scroll_to_bottom: String,
    #[serde(default = "default_select_tab_1")]
    select_tab_1: String,
    #[serde(default = "default_select_tab_2")]
    select_tab_2: String,
    #[serde(default = "default_select_tab_3")]
    select_tab_3: String,
    #[serde(default = "default_select_tab_4")]
    select_tab_4: String,
    #[serde(default = "default_select_tab_5")]
    select_tab_5: String,
    #[serde(default = "default_select_tab_6")]
    select_tab_6: String,
    #[serde(default = "default_select_tab_7")]
    select_tab_7: String,
    #[serde(default = "default_select_tab_8")]
    select_tab_8: String,
    #[serde(default = "default_select_tab_9")]
    select_tab_9: String,
}

impl Keybindings {
    pub fn init(&mut self) -> Vec<Keybinding> {
        vec![
            Keybinding::new(
                &self.new_tab,
                KeyboardAction::TabNew,
                "New persistent tab on current VPS",
            ),
            Keybinding::new(
                &self.close_tab,
                KeyboardAction::TabClose,
                "Close current tab",
            ),
            Keybinding::new(
                &self.new_window,
                KeyboardAction::NewWorkspaceWindow,
                "Open another window for current VPS",
            ),
            Keybinding::new(
                &self.save_and_exit,
                KeyboardAction::SaveAndExit,
                "Save and exit (detach session)",
            ),
            Keybinding::new(
                &self.copy_selection,
                KeyboardAction::CopySelected,
                "Copy selected text",
            ),
            Keybinding::new(
                &self.paste_clipboard,
                KeyboardAction::PasteClipboard,
                "Paste clipboard",
            ),
            Keybinding::new(
                &self.search_terminal,
                KeyboardAction::SearchTerminal,
                "Search terminal output",
            ),
            Keybinding::new(
                &self.split_vertical,
                KeyboardAction::PaneSplit(false),
                "Split pane vertically",
            ),
            Keybinding::new(
                &self.split_horizontal,
                KeyboardAction::PaneSplit(true),
                "Split pane horizontally",
            ),
            Keybinding::new(&self.prev_tab, KeyboardAction::PrevTab, "Previous tab"),
            Keybinding::new(&self.next_tab, KeyboardAction::NextTab, "Next tab"),
            Keybinding::new(
                &self.reconnect,
                KeyboardAction::Reconnect,
                "Reconnect to VPS",
            ),
            Keybinding::new(&self.zoom_in, KeyboardAction::ZoomIn, "Increase font size"),
            Keybinding::new(
                &self.zoom_out,
                KeyboardAction::ZoomOut,
                "Decrease font size",
            ),
            Keybinding::new(
                &self.zoom_reset,
                KeyboardAction::ZoomReset,
                "Reset font size",
            ),
            Keybinding::new(
                &self.toggle_fullscreen,
                KeyboardAction::ToggleFullscreen,
                "Toggle fullscreen",
            ),
            Keybinding::new(
                &self.close_pane,
                KeyboardAction::PaneClose,
                "Close current split pane",
            ),
            Keybinding::new(
                &self.toggle_zoom,
                KeyboardAction::ToggleZoom,
                "Toggle zoom for active pane",
            ),
            Keybinding::new(
                &self.move_right,
                KeyboardAction::MoveFocus(Direction::Right),
                "Move focus right",
            ),
            Keybinding::new(
                &self.move_left,
                KeyboardAction::MoveFocus(Direction::Left),
                "Move focus left",
            ),
            Keybinding::new(
                &self.move_up,
                KeyboardAction::MoveFocus(Direction::Up),
                "Move focus up",
            ),
            Keybinding::new(
                &self.move_down,
                KeyboardAction::MoveFocus(Direction::Down),
                "Move focus down",
            ),
            Keybinding::new(
                &self.rename_tab,
                KeyboardAction::TabRename,
                "Rename current tab",
            ),
            Keybinding::new(
                &self.clear_scrollback,
                KeyboardAction::ClearScrollback,
                "Clear scrollback",
            ),
            Keybinding::new(
                &self.scroll_to_bottom,
                KeyboardAction::ScrollToBottom,
                "Scroll terminal to bottom",
            ),
            Keybinding::new(
                &self.open_editor_cwd,
                KeyboardAction::OpenEditorCwd,
                "Open remote path in editor",
            ),
            Keybinding::new(
                &self.select_tab_1,
                KeyboardAction::SelectTab(1),
                "Select tab 1",
            ),
            Keybinding::new(
                &self.select_tab_2,
                KeyboardAction::SelectTab(2),
                "Select tab 2",
            ),
            Keybinding::new(
                &self.select_tab_3,
                KeyboardAction::SelectTab(3),
                "Select tab 3",
            ),
            Keybinding::new(
                &self.select_tab_4,
                KeyboardAction::SelectTab(4),
                "Select tab 4",
            ),
            Keybinding::new(
                &self.select_tab_5,
                KeyboardAction::SelectTab(5),
                "Select tab 5",
            ),
            Keybinding::new(
                &self.select_tab_6,
                KeyboardAction::SelectTab(6),
                "Select tab 6",
            ),
            Keybinding::new(
                &self.select_tab_7,
                KeyboardAction::SelectTab(7),
                "Select tab 7",
            ),
            Keybinding::new(
                &self.select_tab_8,
                KeyboardAction::SelectTab(8),
                "Select tab 8",
            ),
            Keybinding::new(
                &self.select_tab_9,
                KeyboardAction::SelectTab(9),
                "Select tab 9",
            ),
        ]
    }

    pub fn update(&mut self, keybindings: &[Keybinding]) {
        for keybinding in keybindings {
            let trigger = keybinding
                .trigger
                .as_ref()
                .map(|t| t.to_str().to_string())
                .unwrap_or_default();

            match keybinding.action {
                KeyboardAction::MoveFocus(Direction::Right) => self.move_right = trigger,
                KeyboardAction::MoveFocus(Direction::Left) => self.move_left = trigger,
                KeyboardAction::MoveFocus(Direction::Up) => self.move_up = trigger,
                KeyboardAction::MoveFocus(Direction::Down) => self.move_down = trigger,
                KeyboardAction::ToggleZoom => self.toggle_zoom = trigger,
                KeyboardAction::CopySelected => self.copy_selection = trigger,
                KeyboardAction::TabNew => self.new_tab = trigger,
                KeyboardAction::TabClose => self.close_tab = trigger,
                KeyboardAction::TabRename => self.rename_tab = trigger,
                KeyboardAction::PrevTab => self.prev_tab = trigger,
                KeyboardAction::NextTab => self.next_tab = trigger,
                KeyboardAction::NewWorkspaceWindow => self.new_window = trigger,
                KeyboardAction::SaveAndExit => self.save_and_exit = trigger,
                KeyboardAction::Reconnect => self.reconnect = trigger,
                KeyboardAction::SearchTerminal => self.search_terminal = trigger,
                KeyboardAction::ZoomIn => self.zoom_in = trigger,
                KeyboardAction::ZoomOut => self.zoom_out = trigger,
                KeyboardAction::ZoomReset => self.zoom_reset = trigger,
                KeyboardAction::ToggleFullscreen => self.toggle_fullscreen = trigger,
                KeyboardAction::PaneSplit(true) => self.split_horizontal = trigger,
                KeyboardAction::PaneSplit(false) => self.split_vertical = trigger,
                KeyboardAction::PaneClose => self.close_pane = trigger,
                KeyboardAction::PasteClipboard => self.paste_clipboard = trigger,
                KeyboardAction::OpenEditorCwd => self.open_editor_cwd = trigger,
                KeyboardAction::ClearScrollback => self.clear_scrollback = trigger,
                KeyboardAction::ScrollToBottom => self.scroll_to_bottom = trigger,
                KeyboardAction::SelectTab(1) => self.select_tab_1 = trigger,
                KeyboardAction::SelectTab(2) => self.select_tab_2 = trigger,
                KeyboardAction::SelectTab(3) => self.select_tab_3 = trigger,
                KeyboardAction::SelectTab(4) => self.select_tab_4 = trigger,
                KeyboardAction::SelectTab(5) => self.select_tab_5 = trigger,
                KeyboardAction::SelectTab(6) => self.select_tab_6 = trigger,
                KeyboardAction::SelectTab(7) => self.select_tab_7 = trigger,
                KeyboardAction::SelectTab(8) => self.select_tab_8 = trigger,
                KeyboardAction::SelectTab(9) => self.select_tab_9 = trigger,
                KeyboardAction::SelectTab(_) => {}
            }
        }
    }
}

const SHORTCUT_MOD_MASK: ModifierType = ModifierType::CONTROL_MASK
    .union(ModifierType::SHIFT_MASK)
    .union(ModifierType::ALT_MASK)
    .union(ModifierType::SUPER_MASK);

#[inline]
fn matches_keyval_and_mods(
    ev_key: gtk4::gdk::Key,
    ev_mods: ModifierType,
    trig_key: gtk4::gdk::Key,
    trig_mods: ModifierType,
) -> bool {
    (ev_mods & SHORTCUT_MOD_MASK) == (trig_mods & SHORTCUT_MOD_MASK)
        && ev_key.to_lower() == trig_key.to_lower()
}

fn matches_trigger_case_insensitive(trigger: &ShortcutTrigger, key_event: &KeyEvent) -> bool {
    if let Some(alt) = trigger.downcast_ref::<AlternativeTrigger>() {
        return matches_trigger_case_insensitive(&alt.first(), key_event)
            || matches_trigger_case_insensitive(&alt.second(), key_event);
    }

    if let Some(kv) = trigger.downcast_ref::<KeyvalTrigger>() {
        if matches_keyval_and_mods(
            key_event.keyval(),
            key_event.modifier_state(),
            kv.keyval(),
            kv.modifiers(),
        ) {
            return true;
        }
    }

    false
}

#[inline]
pub fn check_keybinding_match(keybindings: &[Keybinding], event: Event) -> Option<KeyboardAction> {
    let key_event = event.downcast_ref::<KeyEvent>();
    for keybinding in keybindings {
        if let Some(trigger) = &keybinding.trigger {
            if trigger.trigger(&event, true) == KeyMatch::Exact {
                return Some(keybinding.action);
            }
            // Fallback for X11/WSLg where Shift+letter arrives as uppercase keyval or
            // NumLock/CapsLock bits are active alongside Ctrl+Shift shortcuts.
            if let Some(ke) = key_event {
                if matches_trigger_case_insensitive(trigger, ke) {
                    return Some(keybinding.action);
                }
            }
        }
    }
    None
}

impl Default for Keybindings {
    fn default() -> Self {
        Self {
            new_tab: default_new_tab(),
            close_tab: default_close_tab(),
            new_window: default_new_window(),
            save_and_exit: default_save_and_exit(),
            copy_selection: default_copy_selection(),
            paste_clipboard: default_paste_clipboard(),
            search_terminal: default_search_terminal(),
            split_vertical: default_split_vertical(),
            split_horizontal: default_split_horizontal(),
            prev_tab: default_prev_tab(),
            next_tab: default_next_tab(),
            reconnect: default_reconnect(),
            zoom_in: default_zoom_in(),
            zoom_out: default_zoom_out(),
            zoom_reset: default_zoom_reset(),
            toggle_fullscreen: default_toggle_fullscreen(),
            close_pane: default_close_pane(),
            toggle_zoom: default_toggle_zoom(),
            move_right: default_move_right(),
            move_left: default_move_left(),
            move_up: default_move_up(),
            move_down: default_move_down(),
            rename_tab: default_rename_tab(),
            open_editor_cwd: default_open_editor_cwd(),
            clear_scrollback: default_clear_scrollback(),
            scroll_to_bottom: default_scroll_to_bottom(),
            select_tab_1: default_select_tab_1(),
            select_tab_2: default_select_tab_2(),
            select_tab_3: default_select_tab_3(),
            select_tab_4: default_select_tab_4(),
            select_tab_5: default_select_tab_5(),
            select_tab_6: default_select_tab_6(),
            select_tab_7: default_select_tab_7(),
            select_tab_8: default_select_tab_8(),
            select_tab_9: default_select_tab_9(),
        }
    }
}

fn default_new_tab() -> String {
    "<Ctrl><Shift>t".to_string()
}
fn default_close_tab() -> String {
    "<Ctrl><Shift>w".to_string()
}
fn default_new_window() -> String {
    "<Ctrl><Shift>n".to_string()
}
fn default_save_and_exit() -> String {
    "<Ctrl><Shift>q".to_string()
}
fn default_copy_selection() -> String {
    "<Ctrl><Shift>c".to_string()
}
fn default_paste_clipboard() -> String {
    "<Ctrl><Shift>v".to_string()
}
fn default_search_terminal() -> String {
    "<Ctrl><Shift>f".to_string()
}
fn default_split_vertical() -> String {
    "<Ctrl><Shift>d".to_string()
}
fn default_split_horizontal() -> String {
    "<Ctrl><Shift>o".to_string()
}
fn default_prev_tab() -> String {
    "<Ctrl>Page_Up".to_string()
}
fn default_next_tab() -> String {
    "<Ctrl>Page_Down".to_string()
}
fn default_reconnect() -> String {
    "<Ctrl><Shift>r".to_string()
}
fn default_zoom_in() -> String {
    "<Ctrl>plus|<Ctrl>equal|<Ctrl>KP_Add".to_string()
}
fn default_zoom_out() -> String {
    "<Ctrl>minus|<Ctrl>KP_Subtract".to_string()
}
fn default_zoom_reset() -> String {
    "<Ctrl>0|<Ctrl>KP_0".to_string()
}
fn default_toggle_fullscreen() -> String {
    "F11".to_string()
}
fn default_close_pane() -> String {
    "<Ctrl><Shift>k".to_string()
}
fn default_toggle_zoom() -> String {
    "<Ctrl><Shift>x".to_string()
}
fn default_move_right() -> String {
    "<Alt>Right".to_string()
}
fn default_move_left() -> String {
    "<Alt>Left".to_string()
}
fn default_move_up() -> String {
    "<Alt>Up".to_string()
}
fn default_move_down() -> String {
    "<Alt>Down".to_string()
}
fn default_rename_tab() -> String {
    "<Ctrl><Alt>a".to_string()
}
fn default_open_editor_cwd() -> String {
    "<Ctrl><Shift>m".to_string()
}
fn default_clear_scrollback() -> String {
    "<Ctrl><Shift>h".to_string()
}
fn default_scroll_to_bottom() -> String {
    "<Ctrl>e".to_string()
}
fn default_select_tab_1() -> String {
    "<Alt>1".to_string()
}
fn default_select_tab_2() -> String {
    "<Alt>2".to_string()
}
fn default_select_tab_3() -> String {
    "<Alt>3".to_string()
}
fn default_select_tab_4() -> String {
    "<Alt>4".to_string()
}
fn default_select_tab_5() -> String {
    "<Alt>5".to_string()
}
fn default_select_tab_6() -> String {
    "<Alt>6".to_string()
}
fn default_select_tab_7() -> String {
    "<Alt>7".to_string()
}
fn default_select_tab_8() -> String {
    "<Alt>8".to_string()
}
fn default_select_tab_9() -> String {
    "<Alt>9".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::gdk::Key;

    #[test]
    fn default_new_tab_keybinding_is_ctrl_shift_t_and_matches_uppercase_and_lock_mods() {
        let kb = Keybindings::default();
        assert_eq!(kb.new_tab, "<Ctrl><Shift>t");

        let ctrl_shift = ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK;
        assert!(matches_keyval_and_mods(
            Key::T,
            ctrl_shift | ModifierType::LOCK_MASK,
            Key::t,
            ctrl_shift,
        ));
        assert!(matches_keyval_and_mods(
            Key::t,
            ctrl_shift,
            Key::T,
            ctrl_shift,
        ));
        assert!(!matches_keyval_and_mods(
            Key::t,
            ModifierType::CONTROL_MASK,
            Key::t,
            ctrl_shift,
        ));

        assert_eq!(kb.scroll_to_bottom, "<Ctrl>e");
        assert!(matches_keyval_and_mods(
            Key::e,
            ModifierType::CONTROL_MASK,
            Key::e,
            ModifierType::CONTROL_MASK,
        ));
        assert!(matches_keyval_and_mods(
            Key::E,
            ModifierType::CONTROL_MASK | ModifierType::LOCK_MASK,
            Key::e,
            ModifierType::CONTROL_MASK,
        ));
        assert!(!matches_keyval_and_mods(
            Key::E,
            ctrl_shift,
            Key::e,
            ModifierType::CONTROL_MASK,
        ));
    }
}
