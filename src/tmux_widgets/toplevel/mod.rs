mod imp;
mod layout;
mod tmux;

use glib::{subclass::types::ObjectSubclassIsExt, Object};
use gtk4::Widget;
use libadwaita::{glib, prelude::*, TabView};
use log::debug;

use crate::{helpers::try_borrow_clone, modals::spawn_rename_modal};

use self::imp::Zoomed;

use super::{container::TmuxContainer, terminal::TmuxTerminal, IvyTmuxWindow};

glib::wrapper! {
    pub struct TmuxTopLevel(ObjectSubclass<imp::TopLevelPriv>)
        @extends libadwaita::Bin, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Actionable, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TmuxTopLevel {
    pub fn new(tab_view: &TabView, window: &IvyTmuxWindow, tab_id: u32) -> Self {
        let top_level: TmuxTopLevel = Object::builder().build();
        top_level.set_vexpand(true);
        top_level.set_hexpand(true);

        top_level.imp().init_values(tab_view, window, tab_id);

        top_level
    }

    pub fn tab_id(&self) -> u32 {
        self.imp().tab_id.get()
    }

    pub fn pane_count(&self) -> u32 {
        self.imp().terminals.borrow().len() as u32
    }

    pub fn mark_all_terminals_synced(&self) {
        for terminal in self.imp().terminals.borrow().iter() {
            terminal.initial_output_finished();
        }
    }

    pub fn active_terminal(&self) -> Option<TmuxTerminal> {
        let imp = self.imp();
        let focused = imp.focused_terminal.get();
        let terminals = imp.terminals.borrow();
        terminals
            .iter()
            .find(|t| t.id() == focused)
            .or_else(|| terminals.first())
            .cloned()
    }

    pub fn tab_title(&self) -> String {
        let Some(tab_view) = try_borrow_clone(&self.imp().tab_view) else {
            return format!("Terminal {}", self.tab_id());
        };
        tab_view.page(self).title().to_string()
    }

    pub fn zoom(&self, term_id: u32, terminal: TmuxTerminal) -> Option<Zoomed> {
        let container: TmuxContainer = terminal.parent()?.downcast().ok()?;
        let previous_sibling = terminal.prev_sibling();
        terminal.unparent();

        let root_container: TmuxContainer = self.child()?.downcast().ok()?;
        self.set_child(Some(&terminal));
        terminal.grab_focus();

        Some(Zoomed {
            term_id,
            terminal,
            root_container,
            terminal_container: container,
            previous_sibling,
        })
    }

    pub fn unzoom(&self, z: Zoomed) {
        self.set_child(None::<&Widget>);
        z.terminal
            .insert_after(&z.terminal_container, z.previous_sibling.as_ref());

        self.set_child(Some(&z.root_container));
        z.terminal.grab_focus();
    }

    pub fn register_terminal(&self, terminal: &TmuxTerminal) {
        let pane_id = terminal.id();
        let imp = self.imp();

        {
            let mut terminals_vec = imp.terminals.borrow_mut();
            if !terminals_vec.iter().any(|t| t.id() == pane_id) {
                terminals_vec.push(terminal.clone());
            }
        }

        if let Some(window) = try_borrow_clone(&imp.window) {
            window.register_terminal(pane_id, terminal);
        }
    }

    pub fn gtk_terminal_focus_changed(&self, term_id: u32) {
        let imp = self.imp();

        let old_term = imp.focused_terminal.replace(term_id);
        if old_term != term_id {
            if let Some(window) = try_borrow_clone(&imp.window) {
                window.gtk_terminal_focus_changed(term_id);
            }
        }
    }

    pub fn select_terminal_event(&self, term_id: u32) {
        let imp = self.imp();
        imp.focused_terminal.replace(term_id);

        for terminal in imp.terminals.borrow().iter() {
            if terminal.id() == term_id {
                terminal.grab_focus();
                break;
            }
        }
    }

    pub fn get_cols_rows(&self) -> (i32, i32) {
        let terminals = self.imp().terminals.borrow();
        if let Some(terminal) = terminals.first() {
            let allocation = self.allocation();
            if allocation.width() < 16 || allocation.height() < 16 {
                return (0, 0);
            }
            let (char_width, char_height) = terminal.get_char_width_height();
            let cols = ((allocation.width() - 2) / char_width.max(1)).max(2);
            let rows = ((allocation.height() - 2) / char_height.max(1)).max(2);
            return (cols, rows);
        }
        (0, 0)
    }

    pub fn layout_alloc_changed(&self) {
        if let Some(window) = try_borrow_clone(&self.imp().window) {
            window.resync_tmux_size();
        }
    }

    pub fn adjust_separator_positions(&self, x_diff: f64, y_diff: f64) {
        if (x_diff - 1.0).abs() < f64::EPSILON && (y_diff - 1.0).abs() < f64::EPSILON {
            return;
        }
        debug!(
            "Adjusting separator positions (x: {}, y: {})",
            x_diff, y_diff
        );
        if let Some(child) = self.child() {
            if let Ok(container) = child.downcast::<TmuxContainer>() {
                container.recursive_separator_adjust(x_diff, y_diff);
            }
        }
    }

    pub fn focus_current_terminal(&self) -> bool {
        let imp = self.imp();
        let focused_terminal = imp.focused_terminal.get();
        let registered_terminals = imp.terminals.borrow();
        for terminal in registered_terminals.iter() {
            if terminal.id() == focused_terminal {
                return terminal.grab_focus();
            }
        }
        if let Some(first) = registered_terminals.first() {
            return first.grab_focus();
        }
        false
    }

    pub fn open_rename_modal(&self) {
        let imp = self.imp();
        let Some(window) = try_borrow_clone(&imp.window) else {
            return;
        };
        let tab_id = imp.tab_id.get();
        let current = self.tab_title();

        spawn_rename_modal(
            window.upcast_ref(),
            &current,
            glib::clone!(
                #[weak]
                window,
                move |new_name| {
                    window.rename_tmux_tab(tab_id, &new_name);
                }
            ),
        );
    }

    pub fn tab_renamed(&self, new_name: &str) {
        if let Some(tab_view) = try_borrow_clone(&self.imp().tab_view) {
            let page = tab_view.page(self);
            page.set_title(new_name);
        }
    }
}
