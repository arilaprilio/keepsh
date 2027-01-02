use std::time::Duration;

use glib::subclass::types::ObjectSubclassIsExt;
use gtk4::{
    gdk::{Key, ModifierType},
    Orientation,
};
use libadwaita::{glib, prelude::*};
use log::{debug, warn};

use crate::{
    helpers::try_borrow_clone,
    keyboard::Direction,
    tmux_api::{LayoutFlags, LayoutSync, TmuxEvent},
    tmux_widgets::{
        separator::TmuxSeparator, terminal::TmuxTerminal, toplevel::TmuxTopLevel,
        window::get_tmux_ref,
    },
};

use super::IvyTmuxWindow;

const RESIZE_TIMEOUT: Duration = Duration::from_millis(25);
const INITIAL_SIZE_FALLBACK_TIMEOUT: Duration = Duration::from_millis(2000);
const INITIAL_OUTPUT_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(5000);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum TmuxInitState {
    #[default]
    SyncingLayout,
    SyncingSize,
    Done,
}

impl IvyTmuxWindow {
    pub fn get_char_size(&self) -> (i32, i32) {
        self.imp().char_size.get()
    }

    pub fn tmux_keypress(&self, pane_id: u32, keycode: u32, keyval: Key, state: ModifierType) {
        if let Some(tmux) = get_tmux_ref(self) {
            match tmux.send_keypress(pane_id, keycode, keyval, state) {
                Ok(true) => {
                    if let Some(term) = self.get_terminal_by_id(pane_id) {
                        term.scroll_to_bottom();
                    }
                }
                Ok(false) => {}
                Err(err) => {
                    self.handle_transport_error(&err.to_string());
                }
            }
        }
    }

    pub fn send_clipboard(&self, pane_id: u32, text: &str) {
        let bracketed = self.effective_terminal_config().bracketed_paste;
        if let Some(tmux) = get_tmux_ref(self) {
            if !text.is_empty() {
                if let Some(term) = self.get_terminal_by_id(pane_id) {
                    term.scroll_to_bottom();
                }
            }
            if let Err(err) = tmux.send_quoted_text(pane_id, text, bracketed) {
                self.handle_transport_error(&err.to_string());
            }
        }
    }

    fn tmux_sync_size(&self) {
        let imp = self.imp();
        let Some(tab_view) = try_borrow_clone(&imp.tab_view) else {
            return;
        };

        let mut allocated = false;
        let mut sent_resize = false;
        if let Some(selected_page) = tab_view.selected_page() {
            if let Ok(top_level) = selected_page.child().downcast::<TmuxTopLevel>() {
                let (cols, rows) = top_level.get_cols_rows();
                if let Some(tmux) = get_tmux_ref(self) {
                    tmux.update_resize_future(false);
                    if cols > 0 && rows > 0 {
                        allocated = true;
                        match tmux.change_size(cols, rows) {
                            Ok(sent) => sent_resize = sent,
                            Err(err) => {
                                self.handle_transport_error(&err.to_string());
                                return;
                            }
                        }
                    }
                }
            }
        }

        // Only capture immediately when the widget is already allocated and size did not change.
        if allocated && !sent_resize && imp.init_layout_finished.get() == TmuxInitState::SyncingSize
        {
            self.begin_initial_output_capture();
        }
    }

    pub fn resync_tmux_size(&self) {
        if let Some(tmux) = get_tmux_ref(self) {
            if tmux.update_resize_future(true) {
                return;
            }

            glib::spawn_future_local(glib::clone!(
                #[weak(rename_to = window)]
                self,
                async move {
                    glib::timeout_future(RESIZE_TIMEOUT).await;
                    window.tmux_sync_size();
                }
            ));
        }
    }

    fn sync_tmux_layout(&self, layout_sync: LayoutSync) {
        let tab_id = layout_sync.tab_id;
        let flags = layout_sync.flags;

        let top_level = if let Some(top_level) = self.get_top_level(tab_id) {
            debug!("Reusing tab {}", top_level.tab_id());
            top_level
        } else {
            debug!("Creating tab {}", tab_id);
            self.new_tab(tab_id)
        };

        top_level.sync_tmux_layout(self, layout_sync);

        if flags.contains(LayoutFlags::HasFocus) {
            self.imp().focused_tab.replace(tab_id);
        }
    }

    fn prune_missing_tabs(&self, keep_ids: &[u32]) {
        let stale: Vec<TmuxTopLevel> = self
            .imp()
            .tabs
            .borrow()
            .iter()
            .filter(|t| !keep_ids.contains(&t.tab_id()))
            .cloned()
            .collect();
        for tab in stale {
            self.close_tab_from_tmux(&tab);
        }
    }

    pub fn rename_tmux_tab(&self, tab_id: u32, name: &str) {
        if let Some(tmux) = get_tmux_ref(self) {
            if let Err(err) = tmux.rename_tab(tab_id, name) {
                self.handle_transport_error(&err.to_string());
            }
        }
    }

    pub fn tmux_event_callback(&self, event: TmuxEvent) {
        let imp = self.imp();
        if imp.tmux.borrow().is_none() {
            return;
        }

        match event {
            TmuxEvent::Output(pane_id, output, initial) => {
                let terminals = imp.terminals.borrow();
                if let Some(pane) = terminals.get(pane_id) {
                    pane.feed_output(output, initial);
                }
            }
            TmuxEvent::PaneFocusChanged(tab_id, term_id) => {
                if let Some(top_level) = self.get_top_level(tab_id) {
                    top_level.select_terminal_event(term_id);
                }
            }
            TmuxEvent::TabFocusChanged(tab_id) => {
                let old = imp.focused_tab.replace(tab_id);
                if old != tab_id {
                    if let (Some(top_level), Some(tab_view)) =
                        (self.get_top_level(tab_id), try_borrow_clone(&imp.tab_view))
                    {
                        let page = tab_view.page(&top_level);
                        tab_view.set_selected_page(&page);
                    }
                }
                self.focus_active_terminal_deferred();
            }
            TmuxEvent::TabNew(layout_sync) => {
                let tab_id = layout_sync.tab_id;
                debug!("Workspace received TmuxEvent::TabNew for tab @{}", tab_id);
                self.set_new_tab_pending(false);
                self.sync_tmux_layout(layout_sync);
                if let (Some(top_level), Some(tab_view)) =
                    (self.get_top_level(tab_id), try_borrow_clone(&imp.tab_view))
                {
                    // Newly created tabs have no prior scrollback to capture; accept live prompt output immediately.
                    top_level.mark_all_terminals_synced();
                    let page = tab_view.page(&top_level);
                    tab_view.set_selected_page(&page);
                }
                self.focus_active_terminal_deferred();
                self.persist_workspace_metadata(true);
                if let Some(app) = self.app() {
                    app.refresh_vps_manager();
                }
            }
            TmuxEvent::TabNewFailed(detail) => {
                warn!("Remote new-window failed: {}", detail);
                self.set_new_tab_pending(false);
                if let Some(banner) = try_borrow_clone(&imp.banner) {
                    banner.set_title(&format!("Failed to create new remote tab: {}", detail));
                    banner.set_button_label(Some("Reconnect"));
                    banner.set_revealed(true);
                }
                self.request_sync_windows();
            }
            TmuxEvent::WindowAdded(tab_id) => {
                // Ignore initial attach %window-add burst while InitialLayout is still syncing.
                if imp.init_layout_finished.get() == TmuxInitState::SyncingLayout {
                    debug!(
                        "Deferring TmuxEvent::WindowAdded(@{}) until InitialLayout finishes",
                        tab_id
                    );
                    return;
                }
                if self.get_top_level(tab_id).is_none() {
                    debug!(
                        "TmuxEvent::WindowAdded(@{}) not yet present locally; syncing windows",
                        tab_id
                    );
                    self.request_sync_windows();
                }
            }
            TmuxEvent::TabClosed(tab_id) => {
                if let Some(top_level) = self.get_top_level(tab_id) {
                    self.close_tab_from_tmux(&top_level);
                }
            }
            TmuxEvent::TabRenamed(tab_id, name) => {
                if let Some(top_level) = self.get_top_level(tab_id) {
                    top_level.tab_renamed(&name);
                }
                self.persist_workspace_metadata(true);
            }
            TmuxEvent::InitialLayoutSnapshot(layouts) => {
                debug!(
                    "Applying atomic InitialLayoutSnapshot ({} tabs) for '{}'",
                    layouts.len(),
                    self.profile().name
                );
                if layouts.is_empty() {
                    warn!("InitialLayoutSnapshot returned 0 windows; scheduling window sync retry");
                    imp.sync_in_flight.set(false);
                    if let Some(tmux) = get_tmux_ref(self) {
                        let _ = tmux.sync_windows();
                    }
                    return;
                }

                let mut seen = Vec::with_capacity(layouts.len());
                for layout_sync in layouts {
                    seen.push(layout_sync.tab_id);
                    self.sync_tmux_layout(layout_sync);
                }
                self.prune_missing_tabs(&seen);

                if let Some(stack) = try_borrow_clone(&imp.content_stack) {
                    stack.set_visible_child_name("terminal");
                }
                self.set_connection_state(crate::ssh::ConnectionState::Connected, None);

                // Prefer tmux's focused tab, falling back to saved metadata if still valid.
                let mut target_tab = imp.focused_tab.get();
                if self.get_top_level(target_tab).is_none() {
                    if let Some(app) = self.app() {
                        if let Some(saved) = app
                            .workspace_metadata(self.profile_id())
                            .last_selected_tab_id
                        {
                            if self.get_top_level(saved).is_some() {
                                target_tab = saved;
                            }
                        }
                    }
                }
                if let (Some(top_level), Some(tab_view)) = (
                    self.get_top_level(target_tab),
                    try_borrow_clone(&imp.tab_view),
                ) {
                    let page = tab_view.page(&top_level);
                    tab_view.set_selected_page(&page);
                }
                self.focus_active_terminal_deferred();

                imp.init_layout_finished.replace(TmuxInitState::SyncingSize);
                self.update_tab_strip_controls();
                self.resync_tmux_size();

                // Generous fallback timeout for high-latency VPS connections if SizeChanged
                // does not arrive promptly.
                let sync_gen = imp.layout_sync_gen.get();
                glib::spawn_future_local(glib::clone!(
                    #[weak(rename_to = window)]
                    self,
                    async move {
                        glib::timeout_future(INITIAL_SIZE_FALLBACK_TIMEOUT).await;
                        if window.imp().layout_sync_gen.get() == sync_gen
                            && window.imp().init_layout_finished.get() == TmuxInitState::SyncingSize
                        {
                            debug!(
                                "SizeChanged fallback timer fired; capturing initial pane output"
                            );
                            window.begin_initial_output_capture();
                        }
                    }
                ));

                self.persist_workspace_metadata(true);
                if let Some(app) = self.app() {
                    app.refresh_vps_manager();
                }
            }
            TmuxEvent::SyncWindowsSnapshot(layouts) => {
                imp.sync_in_flight.set(false);
                debug!(
                    "Applying atomic SyncWindowsSnapshot ({} tabs) for '{}'",
                    layouts.len(),
                    self.profile().name
                );
                if layouts.is_empty() {
                    return;
                }
                let mut seen = Vec::with_capacity(layouts.len());
                for layout_sync in layouts {
                    let tab_id = layout_sync.tab_id;
                    let is_new = self.get_top_level(tab_id).is_none();
                    seen.push(tab_id);
                    self.sync_tmux_layout(layout_sync);
                    if is_new && self.initial_layout_finished() {
                        if let Some(tl) = self.get_top_level(tab_id) {
                            tl.mark_all_terminals_synced();
                        }
                    }
                }
                self.prune_missing_tabs(&seen);
                if let Some(stack) = try_borrow_clone(&imp.content_stack) {
                    stack.set_visible_child_name("terminal");
                }
                self.set_new_tab_pending(false);
                self.update_tab_strip_controls();
                self.persist_workspace_metadata(true);
                if let Some(app) = self.app() {
                    app.refresh_vps_manager();
                }
            }
            TmuxEvent::InitialOutputFinished(pane_id) => {
                let terminals = imp.terminals.borrow();
                if let Some(pane) = terminals.get(pane_id) {
                    pane.initial_output_finished();
                }
            }
            TmuxEvent::LayoutChanged(layout_sync) => {
                self.sync_tmux_layout(layout_sync);
                self.persist_workspace_metadata(true);
            }
            TmuxEvent::SizeChanged => {
                if imp.init_layout_finished.get() == TmuxInitState::SyncingSize {
                    self.begin_initial_output_capture();
                }
            }
            TmuxEvent::Exit(reason) => {
                debug!("tmux exited: {}", reason);
                imp.tmux.take();
                self.set_new_tab_pending(false);
                if imp.detaching.get() {
                    return;
                }
                // If user exited the last shell in the session, tmux terminates the session cleanly.
                self.persist_workspace_metadata(false);
                self.set_connection_state(
                    crate::ssh::ConnectionState::Disconnected,
                    Some("Remote tmux session ended. Click Reconnect to start a new session."),
                );
            }
            TmuxEvent::Disconnected(reason) => {
                warn!("TmuxEvent::Disconnected: {}", reason);
                self.handle_transport_error(&reason);
            }
            TmuxEvent::ScrollOutput(pane_id, empty_lines) => {
                if let Some(pane) = imp.terminals.borrow().get(pane_id) {
                    pane.scroll_view(empty_lines);
                }
            }
            TmuxEvent::SessionChanged(id, name) => {
                debug!(
                    "Remote tmux session attached (id=${}, name='{}'); triggering initial layout sync",
                    id, name
                );
                imp.session.replace(Some((id, name)));
                self.request_initial_layout_once();
            }
            TmuxEvent::ScrollbackCleared(term_id) => {
                if let Some(terminal) = imp.terminals.borrow().get(term_id) {
                    terminal.clear_scrollback();
                }
            }
        }
    }

    fn begin_initial_output_capture(&self) {
        let imp = self.imp();
        imp.init_layout_finished.replace(TmuxInitState::Done);
        self.update_tab_strip_controls();

        if let Some(tmux) = get_tmux_ref(self) {
            let pane_ids: Vec<u32> = imp.terminals.borrow().iter().map(|s| s.id).collect();
            debug!(
                "Capturing initial scrollback/screen history for {} panes",
                pane_ids.len()
            );
            for id in pane_ids {
                if let Err(err) = tmux.get_initial_output(id) {
                    self.handle_transport_error(&err.to_string());
                    return;
                }
            }
        }

        // Safety watchdog: ensure no terminal pane remains permanently muted if a capture-pane
        // response is delayed or lost on an unstable link.
        let sync_gen = imp.layout_sync_gen.get();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                glib::timeout_future(INITIAL_OUTPUT_WATCHDOG_TIMEOUT).await;
                if window.imp().layout_sync_gen.get() == sync_gen {
                    for sorted in window.imp().terminals.borrow().iter() {
                        sorted.terminal.initial_output_finished();
                    }
                }
            }
        ));
    }

    pub fn initial_layout_finished(&self) -> bool {
        self.imp().init_layout_finished.get() == TmuxInitState::Done
    }

    pub fn separator_drag_sync(&self, separator: &TmuxSeparator, amount: i32) {
        let orientation = separator.orientation();
        let direction = match (amount < 0, orientation) {
            (true, Orientation::Horizontal) => Direction::Up,
            (false, Orientation::Horizontal) => Direction::Down,
            (true, _) => Direction::Left,
            (false, _) => Direction::Right,
        };
        let amount = amount.unsigned_abs();

        if let Some(tmux) = get_tmux_ref(self) {
            let Some(mut widget) = separator.next_sibling() else {
                return;
            };
            loop {
                match widget.downcast::<TmuxTerminal>() {
                    Ok(terminal) => {
                        let id = terminal.id();
                        if let Err(err) = tmux.resize_pane(id, direction, amount) {
                            self.handle_transport_error(&err.to_string());
                        }
                        return;
                    }
                    Err(container) => {
                        let Some(first) = container.first_child() else {
                            return;
                        };
                        widget = first;
                    }
                }
            }
        }
    }
}
