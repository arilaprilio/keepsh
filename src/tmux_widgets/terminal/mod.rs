mod imp;

use glib::{subclass::types::ObjectSubclassIsExt, Object, Propagation};
use gtk4::{
    gdk::{ModifierType, BUTTON_MIDDLE, BUTTON_PRIMARY},
    gio, EventControllerKey, GestureClick, ScrolledWindow,
};
use libadwaita::{glib, prelude::*};
use vte4::{Regex, Terminal as Vte, TerminalExt, TerminalExtManual};

use crate::{
    application::IvyApplication,
    config::{ColorScheme, TerminalConfig},
    helpers::{try_borrow_clone, PCRE2_MULTILINE, URL_REGEX_STRINGS},
    keyboard::KeyboardAction,
    unwrap_or_return,
};

use super::{toplevel::TmuxTopLevel, IvyTmuxWindow};

const PCRE2_CASELESS: u32 = 0x00000008;

glib::wrapper! {
    pub struct TmuxTerminal(ObjectSubclass<imp::TerminalPriv>)
        @extends libadwaita::Bin, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Actionable, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TmuxTerminal {
    pub fn new(top_level: &TmuxTopLevel, window: &IvyTmuxWindow, pane_id: u32) -> Self {
        let app: IvyApplication = window
            .application()
            .expect("window must be attached to application")
            .downcast()
            .expect("application must be IvyApplication");

        let config = window.effective_terminal_config();

        let vte = Vte::builder()
            .vexpand(true)
            .hexpand(true)
            .font_desc(config.font.as_ref())
            .audible_bell(config.terminal_bell)
            .scrollback_lines(config.scrollback_lines)
            .scroll_on_keystroke(true)
            .allow_hyperlink(true)
            .build();

        let scrolled = ScrolledWindow::builder()
            .child(&vte)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Always)
            .build();

        let terminal: Self = Object::builder().build();
        terminal.set_child(Some(&scrolled));
        terminal.imp().init_values(pane_id, &vte);

        if window.initial_layout_finished() {
            terminal.imp().set_synced();
        }

        top_level.register_terminal(&terminal);
        terminal.apply_terminal_config(&config);

        vte.connect_selection_changed(glib::clone!(
            #[weak]
            window,
            move |vte| {
                if window.effective_terminal_config().copy_on_select && vte.has_selection() {
                    vte.emit_copy_clipboard();
                }
            }
        ));

        vte.connect_has_focus_notify(glib::clone!(
            #[weak]
            top_level,
            move |vte| {
                if vte.has_focus() {
                    top_level.gtk_terminal_focus_changed(pane_id);
                }
            }
        ));

        let eventctl = EventControllerKey::new();
        eventctl.connect_key_pressed(glib::clone!(
            #[weak]
            vte,
            #[weak]
            top_level,
            #[weak]
            window,
            #[upgrade_or]
            Propagation::Proceed,
            move |eventctl, keyval, keycode, state| {
                if let Some(event) = eventctl.current_event() {
                    if let Some(action) = app.handle_keyboard_event(event) {
                        log::debug!(
                            "Terminal shortcut triggered (pane=%{}): {:?}",
                            pane_id,
                            action
                        );
                        handle_keyboard_event(action, &vte, pane_id, &top_level, &window);
                        return Propagation::Stop;
                    }
                    window.tmux_keypress(pane_id, keycode, keyval, state);
                    return Propagation::Stop;
                }
                Propagation::Proceed
            }
        ));
        vte.add_controller(eventctl);

        for regex_str in URL_REGEX_STRINGS {
            if let Ok(regex) = Regex::for_match(regex_str, PCRE2_MULTILINE) {
                let tag = vte.match_add_regex(&regex, 0);
                vte.match_set_cursor_name(tag, "pointer");
            }
        }

        let click_ctrl = GestureClick::builder().button(0).build();
        click_ctrl.connect_pressed(glib::clone!(
            #[weak]
            vte,
            #[weak]
            window,
            move |click_ctrl, n_clicked, x, y| {
                match click_ctrl.current_button() {
                    BUTTON_PRIMARY => {
                        if n_clicked != 1 {
                            return;
                        }
                        let event = unwrap_or_return!(click_ctrl.current_event());
                        if !event.modifier_state().contains(ModifierType::CONTROL_MASK) {
                            return;
                        }
                        let (url, _) = vte.check_match_at(x, y);
                        let url = unwrap_or_return!(url);
                        if let Err(err) = gio::AppInfo::launch_default_for_uri(
                            &url,
                            None::<&gio::AppLaunchContext>,
                        ) {
                            log::warn!("Cannot open URL ({}): {}", url, err);
                        }
                    }
                    BUTTON_MIDDLE => {
                        window.clipboard_paste_event(pane_id);
                    }
                    _ => {}
                }
            }
        ));
        vte.add_controller(click_ctrl);

        terminal
    }

    pub fn id(&self) -> u32 {
        self.imp().id.get()
    }

    pub fn update_config(&self, config: &TerminalConfig) {
        self.apply_terminal_config(config);
    }

    fn apply_terminal_config(&self, config: &TerminalConfig) {
        let Some(vte) = try_borrow_clone(&self.imp().vte) else {
            return;
        };
        let color_scheme = ColorScheme::new(config);
        let bg = config.background.with_alpha(config.opacity as f32);

        vte.set_font(Some(config.font.as_ref()));
        vte.set_colors(
            Some(config.foreground.as_ref()),
            Some(&bg),
            &color_scheme.get(),
        );
        vte.set_scrollback_lines(config.scrollback_lines as i64);
        vte.set_audible_bell(config.terminal_bell);
        vte.set_cursor_shape(config.cursor_shape.to_vte());
        vte.set_cursor_blink_mode(config.cursor_blink.to_vte());
    }

    pub fn reset_for_resync(&self) {
        if let Some(vte) = try_borrow_clone(&self.imp().vte) {
            vte.reset(true, true);
        }
        self.imp().set_unsynced();
    }

    pub fn feed_output(&self, output: Vec<u8>, initial: bool) {
        let imp = self.imp();
        if !initial && !imp.is_synced() {
            return;
        }
        if let Some(vte) = try_borrow_clone(&imp.vte) {
            vte.feed(&output);
        }
    }

    pub fn initial_output_finished(&self) {
        self.imp().set_synced();
    }

    pub fn scroll_view(&self, empty_lines: usize) {
        if empty_lines < 1 {
            return;
        }

        let mut output = vec![b'\n'; empty_lines];
        output.extend_from_slice(b"\x1b[");
        output.extend_from_slice(empty_lines.to_string().as_bytes());
        output.push(b'A');

        self.feed_output(output, true);
    }

    pub fn get_cols_or_rows(&self) -> (i64, i64) {
        let Some(vte) = try_borrow_clone(&self.imp().vte) else {
            return (80, 24);
        };
        (vte.column_count(), vte.row_count())
    }

    pub fn get_char_width_height(&self) -> (i32, i32) {
        let Some(vte) = try_borrow_clone(&self.imp().vte) else {
            return (8, 16);
        };
        (
            (vte.char_width() as i32).max(1),
            (vte.char_height() as i32).max(1),
        )
    }

    pub fn clear_scrollback(&self) {
        if let Some(vte) = try_borrow_clone(&self.imp().vte) {
            vte.feed(b"\x1b[3J");
        }
    }

    pub fn scroll_to_bottom(&self) {
        if let Some(vte) = try_borrow_clone(&self.imp().vte) {
            if let Some(vadj) = vte.vadjustment() {
                let bottom = (vadj.upper() - vadj.page_size()).max(vadj.lower());
                if (vadj.value() - bottom).abs() > 0.5 {
                    vadj.set_value(bottom);
                }
                return;
            }
        }
        if let Some(scrolled) = self
            .child()
            .and_then(|c| c.downcast::<ScrolledWindow>().ok())
        {
            let vadj = scrolled.vadjustment();
            let bottom = (vadj.upper() - vadj.page_size()).max(vadj.lower());
            if (vadj.value() - bottom).abs() > 0.5 {
                vadj.set_value(bottom);
            }
        }
    }

    pub fn set_search_pattern(&self, pattern: &str, case_sensitive: bool, use_regex: bool) -> bool {
        let Some(vte) = try_borrow_clone(&self.imp().vte) else {
            return false;
        };
        if pattern.is_empty() {
            vte.search_set_regex(None, 0);
            return false;
        }
        let expr = if use_regex {
            pattern.to_string()
        } else {
            escape_pcre2_literal(pattern)
        };
        let mut flags = PCRE2_MULTILINE;
        if !case_sensitive {
            flags |= PCRE2_CASELESS;
        }
        match Regex::for_search(&expr, flags) {
            Ok(regex) => {
                vte.search_set_wrap_around(true);
                vte.search_set_regex(Some(&regex), 0);
                true
            }
            Err(_) => {
                vte.search_set_regex(None, 0);
                false
            }
        }
    }

    pub fn search_find_next(&self) -> bool {
        try_borrow_clone(&self.imp().vte)
            .map(|vte| vte.search_find_next())
            .unwrap_or(false)
    }

    pub fn search_find_previous(&self) -> bool {
        try_borrow_clone(&self.imp().vte)
            .map(|vte| vte.search_find_previous())
            .unwrap_or(false)
    }

    pub fn clear_search(&self) {
        if let Some(vte) = try_borrow_clone(&self.imp().vte) {
            vte.search_set_regex(None, 0);
        }
    }
}

fn escape_pcre2_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[inline]
fn handle_keyboard_event(
    action: KeyboardAction,
    vte: &Vte,
    pane_id: u32,
    top_level: &TmuxTopLevel,
    window: &IvyTmuxWindow,
) {
    match action {
        KeyboardAction::CopySelected => {
            vte.emit_copy_clipboard();
        }
        KeyboardAction::PasteClipboard => {
            window.clipboard_paste_event(pane_id);
        }
        KeyboardAction::TabRename => {
            top_level.open_rename_modal();
        }
        KeyboardAction::TabNew => {
            window.create_new_remote_tab();
        }
        KeyboardAction::TabClose => {
            window.request_close_tab(top_level.tab_id());
        }
        KeyboardAction::PrevTab => window.select_prev_tab(),
        KeyboardAction::NextTab => window.select_next_tab(),
        KeyboardAction::SelectTab(idx) => window.select_tab_by_index(idx),
        KeyboardAction::NewWorkspaceWindow => window.open_another_workspace_window(),
        KeyboardAction::SaveAndExit => window.save_and_exit(),
        KeyboardAction::Reconnect => window.reconnect_now(),
        KeyboardAction::SearchTerminal => window.toggle_search_bar(),
        KeyboardAction::ZoomIn => window.adjust_font_scale(1.0),
        KeyboardAction::ZoomOut => window.adjust_font_scale(-1.0),
        KeyboardAction::ZoomReset => window.reset_font_scale(),
        KeyboardAction::ToggleFullscreen => window.toggle_fullscreen_mode(),
        KeyboardAction::ScrollToBottom => window.scroll_active_terminal_to_bottom(),
        _ => {
            window.tmux_handle_keybinding(action, pane_id);
        }
    }
}
