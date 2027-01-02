mod imp;
mod tmux;

use std::{rc::Rc, time::Duration};

use glib::{subclass::types::ObjectSubclassIsExt, Object, Propagation};
use gtk4::{
    gdk::Key, pango::EllipsizeMode, Align, Box, Button, EventControllerKey, EventControllerScroll,
    EventControllerScrollFlags, Image, Label, MenuButton, Orientation, PackType, PolicyType,
    Popover, ScrolledWindow, SearchBar, SearchEntry, Separator, Spinner, Stack, ToggleButton,
    WindowControls, WindowHandle,
};
use libadwaita::{gio, glib, prelude::*, ApplicationWindow, Banner, StatusPage, TabBar, TabView};
use log::{debug, info, warn};
use tmux::TmuxInitState;
use uuid::Uuid;

use crate::{
    application::IvyApplication,
    config::{TerminalConfig, INITIAL_HEIGHT, INITIAL_WIDTH},
    credentials::{self, SecretKind},
    helpers::try_borrow_clone,
    keyboard::KeyboardAction,
    modals::{
        spawn_auth_prompt_dialog, spawn_confirm_dialog, spawn_host_key_mismatch_dialog,
        spawn_host_key_unknown_dialog, spawn_tmux_missing_dialog,
    },
    profiles::{SavedTabMetadata, VpsProfile},
    ssh::{
        connect_and_probe, ConnectionState, RemoteTmuxProbe, SSHData, SshConnectRequest, SshError,
    },
    tmux_api::TmuxAPI,
};

use super::{terminal::TmuxTerminal, toplevel::TmuxTopLevel};

#[inline]
pub(super) fn get_tmux_ref(window: &IvyTmuxWindow) -> Option<Rc<TmuxAPI>> {
    window.imp().tmux.borrow().clone()
}

pub fn calculate_reconnect_backoff_secs(attempt: u32, max_backoff_secs: u32) -> u64 {
    let cap = max_backoff_secs.max(2) as u64;
    let shift = attempt.min(6);
    let delay = 1u64 << (shift + 1); // 2, 4, 8, 16, 32...
    delay.min(cap)
}

glib::wrapper! {
    pub struct IvyTmuxWindow(ObjectSubclass<imp::IvyWindowPriv>)
        @extends ApplicationWindow, gtk4::ApplicationWindow, gtk4::Window, gtk4::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk4::Accessible, gtk4::Buildable,
                    gtk4::ConstraintTarget, gtk4::Native, gtk4::Root, gtk4::ShortcutManager;
}

impl IvyTmuxWindow {
    pub fn new(app: &IvyApplication, profile: VpsProfile) -> Self {
        let window: Self = Object::builder().build();
        window.set_application(Some(app));
        window.set_title(Some(&format!("{} - Terminal", profile.name)));

        let saved_meta = app.workspace_metadata(profile.id);
        let defaults = app.get_workspace_defaults();
        let width = if defaults.restore_window_geometry {
            saved_meta.last_window_width.unwrap_or(INITIAL_WIDTH)
        } else {
            INITIAL_WIDTH
        };
        let height = if defaults.restore_window_geometry {
            saved_meta.last_window_height.unwrap_or(INITIAL_HEIGHT)
        } else {
            INITIAL_HEIGHT
        };
        window.set_default_width(width.max(480));
        window.set_default_height(height.max(320));
        window.add_css_class("tmux_window");

        window.imp().profile.replace(Some(profile.clone()));
        window.imp().char_size.replace((8, 16));

        let tab_view = TabView::new();
        tab_view.set_vexpand(true);
        tab_view.set_hexpand(true);

        tab_view.connect_close_page(glib::clone!(
            #[weak]
            window,
            #[upgrade_or]
            Propagation::Proceed,
            move |tab_view, closing_page| {
                let imp = window.imp();
                let Ok(closing_tab) = closing_page.child().downcast::<TmuxTopLevel>() else {
                    return Propagation::Proceed;
                };

                // If initiated by user clicking the tab close button, route through tmux kill-window.
                if !imp.closing_from_tmux.get() {
                    let tab_id = closing_tab.tab_id();
                    tab_view.close_page_finish(closing_page, false);
                    window.request_close_tab(tab_id);
                    return Propagation::Stop;
                }

                let closed_terminals = closing_tab.imp().terminals.borrow().clone();
                imp.terminals
                    .borrow_mut()
                    .retain(|terminal| !closed_terminals.iter().any(|c| terminal.terminal.eq(c)));
                imp.tabs.borrow_mut().retain(|tab| !closing_tab.eq(tab));

                if libadwaita::major_version() < 2 && libadwaita::minor_version() < 6 {
                    closing_page.child().unparent();
                }

                Propagation::Proceed
            }
        ));

        // Tier 1: Draggable Workspace Title Bar (VPS identity, live status, workspace tools, window controls).
        let server_icon = Image::from_icon_name(
            profile
                .icon_name
                .as_deref()
                .unwrap_or("network-server-symbolic"),
        );
        server_icon.set_pixel_size(16);
        server_icon.set_valign(Align::Center);

        let vps_name_label = Label::builder()
            .label(&profile.name)
            .css_classes(["workspace_title"])
            .ellipsize(EllipsizeMode::End)
            .max_width_chars(24)
            .valign(Align::Center)
            .build();

        let vps_endpoint_label = Label::builder()
            .label(profile.display_endpoint())
            .css_classes(["workspace_endpoint", "caption"])
            .ellipsize(EllipsizeMode::End)
            .max_width_chars(30)
            .valign(Align::Center)
            .build();

        let identity_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .build();
        identity_box.append(&server_icon);
        identity_box.append(&vps_name_label);
        identity_box.append(&vps_endpoint_label);

        let status_dot = Label::builder()
            .label("●")
            .css_classes(["status_dot_connecting"])
            .build();
        let status_label = Label::builder()
            .label("Connecting")
            .css_classes(["caption"])
            .build();
        let status_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(5)
            .margin_start(4)
            .valign(Align::Center)
            .css_classes(["status_badge"])
            .build();
        status_box.append(&status_dot);
        status_box.append(&status_label);

        let search_toggle_btn = Button::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Search terminal output (Ctrl+Shift+F)")
            .focus_on_click(false)
            .css_classes(["chrome_btn"])
            .build();
        search_toggle_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.toggle_search_bar()
        ));

        let menu_popover = Popover::new();
        let menu_box = Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();

        let search_btn = menu_btn("Search Terminal (Ctrl+Shift+F)");
        let new_win_btn = menu_btn("New Window for This VPS (Ctrl+Shift+N)");
        let reconnect_btn = menu_btn("Reconnect (Ctrl+Shift+R)");
        let disconnect_btn = menu_btn("Disconnect (Keep Remote Running)");
        let terminate_btn = menu_btn("Terminate Remote Workspace...");
        terminate_btn.add_css_class("error");
        let manager_btn = menu_btn("VPS Manager");
        let settings_btn = menu_btn("Preferences");

        menu_box.append(&search_btn);
        menu_box.append(&new_win_btn);
        menu_box.append(&Separator::new(Orientation::Horizontal));
        menu_box.append(&reconnect_btn);
        menu_box.append(&disconnect_btn);
        menu_box.append(&terminate_btn);
        menu_box.append(&Separator::new(Orientation::Horizontal));
        menu_box.append(&manager_btn);
        menu_box.append(&settings_btn);
        menu_popover.set_child(Some(&menu_box));
        menu_popover.connect_closed(glib::clone!(
            #[weak]
            window,
            move |_| window.focus_active_terminal_deferred()
        ));

        let menu_button = MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .popover(&menu_popover)
            .tooltip_text("Workspace menu")
            .focus_on_click(false)
            .css_classes(["chrome_btn"])
            .build();

        search_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.toggle_search_bar();
            }
        ));
        new_win_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.open_another_workspace_window();
            }
        ));
        reconnect_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.reconnect_now();
            }
        ));
        disconnect_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.disconnect_keeping_remote();
            }
        ));
        terminate_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.confirm_and_terminate_workspace();
            }
        ));
        manager_btn.connect_clicked(glib::clone!(
            #[weak]
            app,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                app.show_vps_manager();
            }
        ));
        settings_btn.connect_clicked(glib::clone!(
            #[weak]
            app,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                app.show_settings();
            }
        ));

        let titlebar_spacer = Box::builder().hexpand(true).build();
        let left_controls = WindowControls::new(PackType::Start);
        let right_controls = WindowControls::new(PackType::End);
        let titlebar_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .build();
        titlebar_box.append(&left_controls);
        titlebar_box.append(&identity_box);
        titlebar_box.append(&status_box);
        titlebar_box.append(&titlebar_spacer);
        titlebar_box.append(&search_toggle_btn);
        titlebar_box.append(&menu_button);
        titlebar_box.append(&right_controls);

        let window_handle = WindowHandle::builder()
            .child(&titlebar_box)
            .css_classes(vec!["workspace_titlebar"])
            .build();

        // Tier 2: Dedicated full-width Tab Strip (kept outside WindowHandle so tab clicks
        // and wheel scrolling never conflict with window dragging).
        let prev_tab_btn = Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text("Previous tab (Ctrl+Page Up)")
            .focus_on_click(false)
            .sensitive(false)
            .css_classes(["chrome_btn", "tab_nav_btn"])
            .build();
        prev_tab_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.select_prev_tab()
        ));

        let next_tab_btn = Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text("Next tab (Ctrl+Page Down)")
            .focus_on_click(false)
            .sensitive(false)
            .css_classes(["chrome_btn", "tab_nav_btn"])
            .build();
        next_tab_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.select_next_tab()
        ));

        let nav_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .valign(Align::Center)
            .build();
        nav_box.append(&prev_tab_btn);
        nav_box.append(&next_tab_btn);

        let new_tab_spinner = Spinner::builder()
            .spinning(false)
            .visible(false)
            .valign(Align::Center)
            .tooltip_text("Creating remote tab on VPS...")
            .build();

        let new_tab_btn = Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text("New persistent tab (Ctrl+Shift+T)")
            .focus_on_click(false)
            .sensitive(false)
            .css_classes(["chrome_btn", "tab_new_btn"])
            .build();
        new_tab_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.create_new_remote_tab()
        ));

        let tab_switcher_search = SearchEntry::builder()
            .placeholder_text("Filter open tabs...")
            .hexpand(true)
            .build();
        let tab_switcher_list = Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .build();
        let tab_switcher_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .max_content_height(340)
            .propagate_natural_height(true)
            .child(&tab_switcher_list)
            .build();
        let switcher_new_tab_btn = Button::builder()
            .label("New Persistent Tab (Ctrl+Shift+T)")
            .halign(Align::Fill)
            .css_classes(["action_btn"])
            .build();

        let tab_switcher_box = Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(8)
            .margin_end(8)
            .width_request(300)
            .build();
        tab_switcher_box.append(&tab_switcher_search);
        tab_switcher_box.append(&tab_switcher_scroll);
        tab_switcher_box.append(&Separator::new(Orientation::Horizontal));
        tab_switcher_box.append(&switcher_new_tab_btn);

        let tab_switcher_popover = Popover::builder()
            .child(&tab_switcher_box)
            .autohide(true)
            .build();

        let tab_count_label = Label::builder()
            .label("Tabs (0)")
            .css_classes(["caption"])
            .build();
        let tab_dropdown_icon = Image::from_icon_name("pan-down-symbolic");
        tab_dropdown_icon.set_pixel_size(14);
        let tab_switcher_btn_content = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .valign(Align::Center)
            .build();
        tab_switcher_btn_content.append(&tab_count_label);
        tab_switcher_btn_content.append(&tab_dropdown_icon);

        let tab_switcher_btn = MenuButton::builder()
            .child(&tab_switcher_btn_content)
            .popover(&tab_switcher_popover)
            .tooltip_text("View and switch between all open tabs")
            .focus_on_click(false)
            .css_classes(["chrome_btn", "tab_switcher_btn"])
            .build();

        tab_switcher_popover.connect_show(glib::clone!(
            #[weak]
            window,
            #[weak]
            tab_switcher_search,
            move |_| {
                tab_switcher_search.set_text("");
                window.rebuild_tab_switcher_list();
                tab_switcher_search.grab_focus();
            }
        ));
        tab_switcher_popover.connect_closed(glib::clone!(
            #[weak]
            window,
            move |_| window.focus_active_terminal_deferred()
        ));
        tab_switcher_search.connect_search_changed(glib::clone!(
            #[weak]
            window,
            move |_| window.rebuild_tab_switcher_list()
        ));
        tab_switcher_search.connect_activate(glib::clone!(
            #[weak]
            window,
            move |_| window.activate_first_matching_tab_in_switcher()
        ));
        switcher_new_tab_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            #[weak]
            tab_switcher_popover,
            move |_| {
                tab_switcher_popover.popdown();
                window.create_new_remote_tab();
            }
        ));

        let tab_bar = TabBar::builder()
            .margin_top(0)
            .margin_bottom(0)
            .halign(Align::Fill)
            .hexpand(true)
            .autohide(false)
            .can_focus(false)
            .focus_on_click(false)
            .expand_tabs(false)
            .view(&tab_view)
            .build();

        // Allow mouse-wheel scrolling over the tab bar to step between tabs.
        let scroll_ctl = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
        scroll_ctl.connect_scroll(glib::clone!(
            #[weak]
            window,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, _, dy| {
                if dy < 0.0 {
                    window.select_prev_tab();
                    return Propagation::Stop;
                } else if dy > 0.0 {
                    window.select_next_tab();
                    return Propagation::Stop;
                }
                Propagation::Proceed
            }
        ));
        tab_bar.add_controller(scroll_ctl);

        let tab_strip_actions = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .build();
        tab_strip_actions.append(&new_tab_spinner);
        tab_strip_actions.append(&new_tab_btn);
        tab_strip_actions.append(&tab_switcher_btn);

        let tab_strip_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .css_classes(["workspace_tab_strip"])
            .build();
        tab_strip_box.append(&nav_box);
        tab_strip_box.append(&tab_bar);
        tab_strip_box.append(&tab_strip_actions);

        tab_view.connect_n_pages_notify(glib::clone!(
            #[weak]
            window,
            move |_| window.update_tab_strip_controls()
        ));
        tab_view.connect_selected_page_notify(glib::clone!(
            #[weak]
            window,
            move |_| {
                window.update_tab_strip_controls();
                window.focus_active_terminal_deferred();
            }
        ));

        // Connection status banner (reconnect / cancel / error).
        let banner = Banner::builder().revealed(false).build();
        banner.connect_button_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.on_banner_button_clicked()
        ));

        // Reboot recovery banner (shown when a previously active tmux session disappeared).
        let reboot_banner = Banner::builder()
            .revealed(false)
            .button_label("Restore Tab Names")
            .build();
        reboot_banner.connect_button_clicked(glib::clone!(
            #[weak]
            window,
            move |b| {
                b.set_revealed(false);
                window.restore_saved_tab_names();
            }
        ));

        // Collapsible terminal search bar (Ctrl+Shift+F).
        let search_entry = SearchEntry::builder()
            .placeholder_text("Search terminal output...")
            .width_chars(28)
            .build();
        let prev_btn = Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text("Previous match")
            .css_classes(["chrome_btn"])
            .build();
        let next_btn = Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text("Next match")
            .css_classes(["chrome_btn"])
            .build();
        let case_btn = ToggleButton::builder()
            .label("Aa")
            .tooltip_text("Case sensitive")
            .css_classes(["chrome_btn"])
            .build();
        let regex_btn = ToggleButton::builder()
            .label(".*")
            .tooltip_text("Regular expression")
            .css_classes(["chrome_btn"])
            .build();

        let search_box = Box::new(Orientation::Horizontal, 4);
        search_box.append(&search_entry);
        search_box.append(&prev_btn);
        search_box.append(&next_btn);
        search_box.append(&case_btn);
        search_box.append(&regex_btn);

        let search_bar = SearchBar::builder()
            .child(&search_box)
            .show_close_button(true)
            .css_classes(["workspace_search_bar"])
            .build();
        search_bar.connect_entry(&search_entry);

        search_entry.connect_search_changed(glib::clone!(
            #[weak]
            window,
            move |_| window.apply_search(false)
        ));
        search_entry.connect_activate(glib::clone!(
            #[weak]
            window,
            move |_| window.apply_search(true)
        ));
        prev_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.search_step(false)
        ));
        next_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.search_step(true)
        ));
        case_btn.connect_toggled(glib::clone!(
            #[weak]
            window,
            move |_| window.apply_search(false)
        ));
        regex_btn.connect_toggled(glib::clone!(
            #[weak]
            window,
            move |_| window.apply_search(false)
        ));
        search_bar.connect_search_mode_enabled_notify(glib::clone!(
            #[weak]
            window,
            move |bar| {
                if !bar.is_search_mode() {
                    window.clear_active_search();
                }
            }
        ));

        // Initial connection / error StatusPage (never falls back to a local shell).
        let retry_btn = Button::builder()
            .label("Reconnect")
            .halign(Align::Center)
            .css_classes(["suggested-action", "pill"])
            .build();
        retry_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.reconnect_now()
        ));

        let status_page = StatusPage::builder()
            .icon_name("network-server-symbolic")
            .title(format!("Connecting to {}...", profile.name))
            .description(format!(
                "Establishing SSH session to {} and attaching persistent tmux workspace.",
                profile.display_endpoint()
            ))
            .child(&retry_btn)
            .vexpand(true)
            .build();

        let content_stack = Stack::new();
        content_stack.set_vexpand(true);
        content_stack.add_named(&status_page, Some("status"));
        content_stack.add_named(&tab_view, Some("terminal"));
        content_stack.set_visible_child_name("status");

        let window_box = Box::new(Orientation::Vertical, 0);
        window_box.append(&window_handle);
        window_box.append(&tab_strip_box);
        window_box.append(&banner);
        window_box.append(&reboot_banner);
        window_box.append(&search_bar);
        window_box.append(&content_stack);
        window.set_content(Some(&window_box));

        let imp = window.imp();
        imp.tab_view.replace(Some(tab_view));
        imp.content_stack.replace(Some(content_stack));
        imp.status_page.replace(Some(status_page));
        imp.status_dot.replace(Some(status_dot));
        imp.status_label.replace(Some(status_label));
        imp.vps_name_label.replace(Some(vps_name_label));
        imp.vps_endpoint_label.replace(Some(vps_endpoint_label));
        imp.tab_count_label.replace(Some(tab_count_label));
        imp.prev_tab_btn.replace(Some(prev_tab_btn));
        imp.next_tab_btn.replace(Some(next_tab_btn));
        imp.new_tab_btn.replace(Some(new_tab_btn));
        imp.new_tab_spinner.replace(Some(new_tab_spinner));
        imp.tab_switcher_popover.replace(Some(tab_switcher_popover));
        imp.tab_switcher_list.replace(Some(tab_switcher_list));
        imp.tab_switcher_search.replace(Some(tab_switcher_search));
        imp.banner.replace(Some(banner));
        imp.reboot_banner.replace(Some(reboot_banner));
        imp.search_bar.replace(Some(search_bar));
        imp.search_entry.replace(Some(search_entry));
        imp.search_case_btn.replace(Some(case_btn));
        imp.search_regex_btn.replace(Some(regex_btn));

        // Capture-phase window shortcut controller so tab/workspace shortcuts work
        // regardless of which widget currently holds focus.
        let key_ctl = EventControllerKey::new();
        key_ctl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        key_ctl.connect_key_pressed(glib::clone!(
            #[weak]
            window,
            #[weak]
            app,
            #[upgrade_or]
            Propagation::Proceed,
            move |ctl, keyval, _, _| {
                if keyval == Key::Escape {
                    if let Some(sb) = try_borrow_clone(&window.imp().search_bar) {
                        if sb.is_search_mode() {
                            sb.set_search_mode(false);
                            return Propagation::Stop;
                        }
                    }
                }
                if let Some(event) = ctl.current_event() {
                    if let Some(action) = app.handle_keyboard_event(event) {
                        debug!("Workspace shortcut triggered: {:?}", action);
                        match action {
                            KeyboardAction::Reconnect => {
                                window.reconnect_now();
                                return Propagation::Stop;
                            }
                            KeyboardAction::SaveAndExit => {
                                window.save_and_exit();
                                return Propagation::Stop;
                            }
                            KeyboardAction::NewWorkspaceWindow => {
                                window.open_another_workspace_window();
                                return Propagation::Stop;
                            }
                            KeyboardAction::ToggleFullscreen => {
                                window.toggle_fullscreen_mode();
                                return Propagation::Stop;
                            }
                            KeyboardAction::SearchTerminal => {
                                window.toggle_search_bar();
                                return Propagation::Stop;
                            }
                            KeyboardAction::PrevTab => {
                                window.select_prev_tab();
                                return Propagation::Stop;
                            }
                            KeyboardAction::NextTab => {
                                window.select_next_tab();
                                return Propagation::Stop;
                            }
                            KeyboardAction::SelectTab(i) => {
                                window.select_tab_by_index(i);
                                return Propagation::Stop;
                            }
                            KeyboardAction::TabNew => {
                                window.create_new_remote_tab();
                                return Propagation::Stop;
                            }
                            KeyboardAction::TabClose => {
                                window.request_close_active_tab();
                                return Propagation::Stop;
                            }
                            KeyboardAction::ZoomIn => {
                                window.adjust_font_scale(1.0);
                                return Propagation::Stop;
                            }
                            KeyboardAction::ZoomOut => {
                                window.adjust_font_scale(-1.0);
                                return Propagation::Stop;
                            }
                            KeyboardAction::ZoomReset => {
                                window.reset_font_scale();
                                return Propagation::Stop;
                            }
                            KeyboardAction::ScrollToBottom if !window.is_search_input_focused() => {
                                window.scroll_active_terminal_to_bottom();
                                return Propagation::Stop;
                            }
                            _ => {}
                        }
                    }
                }
                Propagation::Proceed
            }
        ));
        window.add_controller(key_ctl);

        window.start_connect(None);
        window
    }

    pub fn app(&self) -> Option<IvyApplication> {
        self.application()?.downcast::<IvyApplication>().ok()
    }

    pub fn profile(&self) -> VpsProfile {
        self.imp()
            .profile
            .borrow()
            .clone()
            .expect("workspace window must hold a VPS profile")
    }

    pub fn profile_id(&self) -> Uuid {
        self.profile().id
    }

    pub fn refresh_profile(&self, updated: &VpsProfile) {
        self.imp().profile.replace(Some(updated.clone()));
        if let Some(lbl) = try_borrow_clone(&self.imp().vps_name_label) {
            lbl.set_label(&updated.name);
        }
        if let Some(lbl) = try_borrow_clone(&self.imp().vps_endpoint_label) {
            lbl.set_label(&updated.display_endpoint());
        }
        if let Some(app) = self.app() {
            let cfg = app.get_terminal_config_for_profile(updated);
            self.update_terminal_config(&cfg);
        }
    }

    fn is_search_input_focused(&self) -> bool {
        let imp = self.imp();
        if let Some(entry) = try_borrow_clone(&imp.search_entry) {
            if entry.has_focus() {
                return true;
            }
        }
        if let Some(entry) = try_borrow_clone(&imp.tab_switcher_search) {
            if entry.has_focus() {
                return true;
            }
        }
        false
    }

    pub fn scroll_active_terminal_to_bottom(&self) {
        if let Some(term) = self.active_terminal() {
            term.scroll_to_bottom();
            let _ = term.grab_focus();
        }
    }

    pub fn focus_active_terminal_now(&self) -> bool {
        let imp = self.imp();
        if let Some(sb) = try_borrow_clone(&imp.search_bar) {
            if sb.is_search_mode() {
                return false;
            }
        }
        if let Some(pop) = try_borrow_clone(&imp.tab_switcher_popover) {
            if pop.is_visible() {
                return false;
            }
        }
        let Some(tab_view) = try_borrow_clone(&imp.tab_view) else {
            return false;
        };
        let Some(page) = tab_view.selected_page() else {
            return false;
        };
        if let Ok(tl) = page.child().downcast::<TmuxTopLevel>() {
            return tl.focus_current_terminal();
        }
        false
    }

    /// Focuses the active tab's VTE terminal both immediately and on the next main-loop idle
    /// tick so focus reliably lands after GTK finishes click, page-map, or popover-close cycles.
    pub fn focus_active_terminal_deferred(&self) {
        let _ = self.focus_active_terminal_now();
        glib::idle_add_local_once(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move || {
                let _ = window.focus_active_terminal_now();
            }
        ));
    }

    pub fn update_tab_strip_controls(&self) {
        let imp = self.imp();
        let count = try_borrow_clone(&imp.tab_view)
            .map(|tv| tv.n_pages().max(0) as u32)
            .unwrap_or(0);

        if let Some(lbl) = try_borrow_clone(&imp.tab_count_label) {
            lbl.set_label(&format!("Tabs ({})", count));
        }
        let can_step = count > 1;
        if let Some(prev) = try_borrow_clone(&imp.prev_tab_btn) {
            prev.set_sensitive(can_step);
        }
        if let Some(next) = try_borrow_clone(&imp.next_tab_btn) {
            next.set_sensitive(can_step);
        }
        if let Some(new_btn) = try_borrow_clone(&imp.new_tab_btn) {
            let ready = imp.tmux.borrow().is_some()
                && imp.init_layout_finished.get() != TmuxInitState::SyncingLayout
                && !imp.pending_new_tab.get();
            new_btn.set_sensitive(ready);
        }
    }

    pub(super) fn set_new_tab_pending(&self, pending: bool) {
        let imp = self.imp();
        imp.pending_new_tab.set(pending);
        let gen = imp.pending_new_tab_gen.get().wrapping_add(1);
        imp.pending_new_tab_gen.set(gen);

        if let Some(spinner) = try_borrow_clone(&imp.new_tab_spinner) {
            spinner.set_visible(pending);
            spinner.set_spinning(pending);
        }
        if let Some(btn) = try_borrow_clone(&imp.new_tab_btn) {
            btn.set_tooltip_text(Some(if pending {
                "Waiting for remote VPS to create tab..."
            } else {
                "New persistent tab (Ctrl+Shift+T)"
            }));
        }
        self.update_tab_strip_controls();

        if pending {
            // Safety release if the VPS stalls or drops the new-window reply.
            glib::spawn_future_local(glib::clone!(
                #[weak(rename_to = window)]
                self,
                async move {
                    glib::timeout_future(Duration::from_secs(8)).await;
                    if window.imp().pending_new_tab.get()
                        && window.imp().pending_new_tab_gen.get() == gen
                    {
                        warn!(
                            "Timed out waiting 8s for remote new-window reply on '{}'; unlocking new-tab button and syncing windows",
                            window.profile().name
                        );
                        window.set_new_tab_pending(false);
                        window.request_sync_windows();
                    }
                }
            ));
        }
    }

    pub(super) fn request_initial_layout_once(&self) {
        let imp = self.imp();
        if imp.initial_layout_requested.replace(true) {
            return;
        }
        if let Some(tmux) = get_tmux_ref(self) {
            debug!(
                "Requesting authoritative initial tmux window list for '{}'",
                self.profile().name
            );
            if let Err(err) = tmux.get_initial_layout() {
                self.handle_transport_error(&err.to_string());
            }
        }
    }

    pub(super) fn request_sync_windows(&self) {
        let imp = self.imp();
        if imp.init_layout_finished.get() == TmuxInitState::SyncingLayout {
            return;
        }
        if imp.sync_in_flight.replace(true) {
            debug!("Skipping duplicate sync_windows request while one is already in flight");
            return;
        }
        if let Some(tmux) = get_tmux_ref(self) {
            if let Err(err) = tmux.sync_windows() {
                imp.sync_in_flight.set(false);
                self.handle_transport_error(&err.to_string());
            }
        } else {
            imp.sync_in_flight.set(false);
        }
    }

    fn rebuild_tab_switcher_list(&self) {
        let imp = self.imp();
        let Some(list_box) = try_borrow_clone(&imp.tab_switcher_list) else {
            return;
        };
        let Some(tab_view) = try_borrow_clone(&imp.tab_view) else {
            return;
        };
        let popover = try_borrow_clone(&imp.tab_switcher_popover);
        let query = try_borrow_clone(&imp.tab_switcher_search)
            .map(|e| e.text().trim().to_lowercase())
            .unwrap_or_default();

        while let Some(child) = list_box.first_child() {
            list_box.remove(&child);
        }

        let n_pages = tab_view.n_pages();
        if n_pages == 0 {
            let empty = Label::builder()
                .label("No open tabs yet.")
                .css_classes(["dim-label", "caption"])
                .margin_top(8)
                .margin_bottom(8)
                .build();
            list_box.append(&empty);
            return;
        }

        let selected = tab_view.selected_page();
        let mut shown = 0usize;

        for idx in 0..n_pages {
            let page = tab_view.nth_page(idx);
            let title = page.title().to_string();
            let pos_display = (idx + 1).to_string();
            if !query.is_empty()
                && !title.to_lowercase().contains(&query)
                && !pos_display.contains(&query)
            {
                continue;
            }
            shown += 1;

            let is_selected = selected.as_ref() == Some(&page);
            let top_level = page.child().downcast::<TmuxTopLevel>().ok();
            let pane_count = top_level.as_ref().map(|t| t.pane_count()).unwrap_or(1);
            let tab_id = top_level.as_ref().map(|t| t.tab_id());

            let row_box = Box::builder()
                .orientation(Orientation::Horizontal)
                .spacing(4)
                .build();

            let inner = Box::builder()
                .orientation(Orientation::Horizontal)
                .spacing(8)
                .valign(Align::Center)
                .build();

            let index_lbl = Label::builder()
                .label(&pos_display)
                .css_classes(["tab_index_badge", "caption"])
                .valign(Align::Center)
                .build();
            let title_lbl = Label::builder()
                .label(&title)
                .halign(Align::Start)
                .hexpand(true)
                .ellipsize(EllipsizeMode::End)
                .valign(Align::Center)
                .build();
            inner.append(&index_lbl);
            inner.append(&title_lbl);

            if pane_count > 1 {
                let panes_lbl = Label::builder()
                    .label(format!("{} panes", pane_count))
                    .css_classes(["dim-label", "caption"])
                    .valign(Align::Center)
                    .build();
                inner.append(&panes_lbl);
            }

            if idx < 9 {
                let hint_lbl = Label::builder()
                    .label(format!("Alt+{}", idx + 1))
                    .css_classes(["dim-label", "caption", "monospace"])
                    .valign(Align::Center)
                    .build();
                inner.append(&hint_lbl);
            }

            let select_btn = Button::builder()
                .child(&inner)
                .hexpand(true)
                .css_classes(if is_selected {
                    vec!["tab_switcher_item", "tab_switcher_item_active"]
                } else {
                    vec!["tab_switcher_item"]
                })
                .build();
            let page_for_select = page.clone();
            let pop_for_select = popover.clone();
            select_btn.connect_clicked(glib::clone!(
                #[weak(rename_to = window)]
                self,
                #[weak]
                tab_view,
                move |_| {
                    tab_view.set_selected_page(&page_for_select);
                    if let Some(pop) = &pop_for_select {
                        pop.popdown();
                    }
                    window.update_tab_strip_controls();
                    window.focus_active_terminal_deferred();
                }
            ));
            row_box.append(&select_btn);

            if let Some(tid) = tab_id {
                let close_btn = Button::builder()
                    .icon_name("window-close-symbolic")
                    .tooltip_text(format!("Close '{}'", title))
                    .valign(Align::Center)
                    .css_classes(["chrome_btn", "tab_switcher_close_btn"])
                    .build();
                let pop_for_close = popover.clone();
                close_btn.connect_clicked(glib::clone!(
                    #[weak(rename_to = window)]
                    self,
                    move |_| {
                        if let Some(pop) = &pop_for_close {
                            pop.popdown();
                        }
                        window.request_close_tab(tid);
                    }
                ));
                row_box.append(&close_btn);
            }

            list_box.append(&row_box);
        }

        if shown == 0 {
            let empty = Label::builder()
                .label("No tabs match your filter.")
                .css_classes(["dim-label", "caption"])
                .margin_top(8)
                .margin_bottom(8)
                .build();
            list_box.append(&empty);
        }
    }

    fn activate_first_matching_tab_in_switcher(&self) {
        let imp = self.imp();
        let Some(tab_view) = try_borrow_clone(&imp.tab_view) else {
            return;
        };
        let query = try_borrow_clone(&imp.tab_switcher_search)
            .map(|e| e.text().trim().to_lowercase())
            .unwrap_or_default();

        for idx in 0..tab_view.n_pages() {
            let page = tab_view.nth_page(idx);
            let title = page.title().to_string();
            let pos_display = (idx + 1).to_string();
            if query.is_empty()
                || title.to_lowercase().contains(&query)
                || pos_display.contains(&query)
            {
                tab_view.set_selected_page(&page);
                if let Some(pop) = try_borrow_clone(&imp.tab_switcher_popover) {
                    pop.popdown();
                }
                self.focus_active_terminal_deferred();
                break;
            }
        }
    }

    pub fn effective_terminal_config(&self) -> TerminalConfig {
        let mut cfg = if let Some(app) = self.app() {
            app.get_terminal_config_for_profile(&self.profile())
        } else {
            TerminalConfig::default()
        };
        let delta = self.imp().font_scale_delta.get();
        if delta.abs() > f64::EPSILON {
            let pts = cfg.font.size_points() + delta;
            cfg.font = cfg.font.with_size_points(pts);
        }
        cfg
    }

    pub fn connection_state(&self) -> ConnectionState {
        self.imp().connection_state.get()
    }

    pub fn tab_count(&self) -> u32 {
        self.imp().tabs.borrow().len() as u32
    }

    pub fn set_connection_state(&self, state: ConnectionState, detail: Option<&str>) {
        let imp = self.imp();
        let prev = imp.connection_state.replace(state);
        if prev != state || detail.is_some() {
            info!(
                "Workspace '{}' state: {:?} -> {:?}{}",
                self.profile().name,
                prev,
                state,
                detail.map(|d| format!(" ({})", d)).unwrap_or_default()
            );
        }

        if let Some(dot) = try_borrow_clone(&imp.status_dot) {
            for cls in [
                "status_dot_connected",
                "status_dot_connecting",
                "status_dot_error",
                "status_dot_idle",
            ] {
                dot.remove_css_class(cls);
            }
            let next_cls = match state {
                ConnectionState::Connected => "status_dot_connected",
                ConnectionState::Connecting
                | ConnectionState::Authenticating
                | ConnectionState::Reconnecting => "status_dot_connecting",
                ConnectionState::ConnectionFailed => "status_dot_error",
                ConnectionState::Disconnected | ConnectionState::Detached => "status_dot_idle",
            };
            dot.add_css_class(next_cls);
        }

        if let Some(lbl) = try_borrow_clone(&imp.status_label) {
            lbl.set_label(state.label());
        }

        if let Some(banner) = try_borrow_clone(&imp.banner) {
            match state {
                ConnectionState::Connected => {
                    banner.set_revealed(false);
                }
                ConnectionState::Reconnecting => {
                    banner.set_title(detail.unwrap_or("Connection lost. Reconnecting..."));
                    banner.set_button_label(Some("Cancel"));
                    banner.set_revealed(true);
                }
                ConnectionState::Disconnected | ConnectionState::Detached => {
                    banner.set_title(
                        detail.unwrap_or("Disconnected. Remote tmux sessions remain running."),
                    );
                    banner.set_button_label(Some("Reconnect"));
                    banner.set_revealed(true);
                }
                ConnectionState::ConnectionFailed => {
                    banner.set_title(detail.unwrap_or("Connection failed."));
                    banner.set_button_label(Some("Reconnect"));
                    banner.set_revealed(true);
                }
                ConnectionState::Connecting | ConnectionState::Authenticating => {
                    if self.tab_count() > 0 {
                        banner.set_title(detail.unwrap_or("Reconnecting to VPS..."));
                        banner.set_button_label(Some("Cancel"));
                        banner.set_revealed(true);
                    } else {
                        banner.set_revealed(false);
                    }
                }
            }
        }

        if self.tab_count() == 0 {
            if let Some(page) = try_borrow_clone(&imp.status_page) {
                let profile = self.profile();
                page.set_title(&format!("{}: {}", profile.name, state.label()));
                if let Some(msg) = detail {
                    page.set_description(Some(msg));
                }
            }
        }

        if let Some(app) = self.app() {
            app.refresh_vps_manager();
        }
    }

    fn on_banner_button_clicked(&self) {
        match self.connection_state() {
            ConnectionState::Reconnecting
            | ConnectionState::Connecting
            | ConnectionState::Authenticating => {
                self.cancel_reconnect();
            }
            _ => {
                self.reconnect_now();
            }
        }
    }

    pub fn cancel_reconnect(&self) {
        let imp = self.imp();
        imp.reconnect_generation
            .set(imp.reconnect_generation.get().wrapping_add(1));
        imp.reconnect_attempt.set(0);
        self.set_connection_state(
            ConnectionState::Disconnected,
            Some("Reconnection cancelled. Remote tmux sessions remain running."),
        );
    }

    pub fn reconnect_now(&self) {
        let imp = self.imp();
        imp.detaching.set(false);
        imp.reconnect_attempt.set(0);
        imp.tmux.take();
        self.start_connect(None);
    }

    pub fn disconnect_keeping_remote(&self) {
        let imp = self.imp();
        imp.detaching.set(true);
        imp.reconnect_generation
            .set(imp.reconnect_generation.get().wrapping_add(1));
        if let Some(tmux) = imp.tmux.take() {
            tmux.graceful_detach();
        }
        self.persist_workspace_metadata(true);
        self.set_connection_state(
            ConnectionState::Detached,
            Some("Detached from remote workspace. All remote tabs and processes remain running."),
        );
    }

    pub fn save_and_exit(&self) {
        self.imp().allow_immediate_close.set(true);
        self.close();
    }

    pub fn close_immediately_without_prompt(&self) {
        self.imp().allow_immediate_close.set(true);
        self.close();
    }

    pub fn confirm_and_terminate_workspace(&self) {
        let name = self.profile().name;
        spawn_confirm_dialog(
            self.upcast_ref(),
            "Terminate Remote Workspace",
            &format!("Terminate '{}' on the remote server?", name),
            "This permanently kills this workspace's managed tmux session and terminates running processes inside its tabs. Unrelated personal tmux sessions on the server will not be touched.",
            "Terminate Workspace",
            true,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move || window.terminate_workspace_and_close()
            ),
        );
    }

    pub fn terminate_workspace_and_close(&self) {
        let imp = self.imp();
        imp.detaching.set(true);
        imp.allow_immediate_close.set(true);
        imp.reconnect_generation
            .set(imp.reconnect_generation.get().wrapping_add(1));

        if let Some(tmux) = imp.tmux.borrow().clone() {
            let _ = tmux.kill_current_session();
        }
        self.persist_workspace_metadata(false);
        self.close();
    }

    pub fn start_connect(&self, trust_fingerprint_once: Option<String>) {
        let Some(app) = self.app() else {
            return;
        };
        let profile = self.profile();
        let ssh_prefs = app.get_ssh_preferences();
        let imp = self.imp();

        let generation = imp.reconnect_generation.get().wrapping_add(1);
        imp.reconnect_generation.set(generation);
        imp.detaching.set(false);

        self.set_connection_state(
            ConnectionState::Connecting,
            Some(&format!("Connecting to {}...", profile.display_endpoint())),
        );

        let password = imp
            .transient_password
            .borrow()
            .clone()
            .or_else(|| credentials::lookup_secret(profile.id, SecretKind::SshPassword));
        let passphrase =
            imp.transient_passphrase.borrow().clone().or_else(|| {
                credentials::lookup_secret(profile.id, SecretKind::PrivateKeyPassphrase)
            });

        let keepalive_secs = profile
            .preferences
            .keepalive_interval_secs
            .unwrap_or(ssh_prefs.keepalive_interval_secs);

        let req = SshConnectRequest {
            profile: profile.clone(),
            password,
            passphrase,
            keepalive_secs,
            connect_timeout_secs: ssh_prefs.connect_timeout_secs,
            trust_fingerprint_once,
        };

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let result = gio::spawn_blocking(move || connect_and_probe(&req)).await;
                if window.imp().reconnect_generation.get() != generation {
                    return;
                }

                match result {
                    Ok(Ok((ssh_data, probe))) => {
                        window.on_ssh_connected(ssh_data, probe);
                    }
                    Ok(Err(err)) => {
                        window.on_ssh_error(err);
                    }
                    Err(_) => {
                        window.set_connection_state(
                            ConnectionState::ConnectionFailed,
                            Some("Connection task stopped unexpectedly."),
                        );
                    }
                }
            }
        ));
    }

    fn on_ssh_connected(&self, ssh_data: SSHData, probe: RemoteTmuxProbe) {
        let profile = self.profile();
        let imp = self.imp();
        imp.reconnect_attempt.set(0);

        if let Some(app) = self.app() {
            app.touch_profile_connected(profile.id);
            let prev_meta = app.workspace_metadata(profile.id);

            if !probe.session_exists && prev_meta.session_was_active {
                let saved_names: Vec<String> = prev_meta
                    .last_known_tabs
                    .iter()
                    .map(|t| t.name.clone())
                    .filter(|n| !n.trim().is_empty())
                    .collect();
                if let Some(rb) = try_borrow_clone(&imp.reboot_banner) {
                    rb.set_title(
                        "Previous remote tmux session is unavailable (the VPS may have rebooted). Started a fresh workspace.",
                    );
                    if saved_names.len() > 1 {
                        imp.pending_restore_tab_names.replace(saved_names);
                        rb.set_button_label(Some("Restore Tab Names"));
                    } else {
                        imp.pending_restore_tab_names.borrow_mut().clear();
                        rb.set_button_label(Some("Dismiss"));
                    }
                    rb.set_revealed(true);
                }
            }

            let mut updated_meta = prev_meta;
            if probe.os_pretty_name.is_some() {
                updated_meta.last_known_os = probe.os_pretty_name.clone();
            }
            updated_meta.session_was_active = true;
            app.update_workspace_metadata(profile.id, updated_meta);
        }

        let startup_dir = profile
            .startup_directory
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.app()
                    .map(|a| a.get_workspace_defaults().default_startup_directory)
                    .filter(|s| !s.trim().is_empty())
            });

        self.initialize_tmux(
            &profile.tmux_session_name(),
            startup_dir.as_deref(),
            ssh_data,
        );
    }

    fn on_ssh_error(&self, err: SshError) {
        warn!("Workspace '{}' SSH error: {}", self.profile().name, err);
        let profile = self.profile();
        match err {
            SshError::HostKeyUnknown(_, details) => {
                self.set_connection_state(
                    ConnectionState::Authenticating,
                    Some("Waiting for SSH host key verification..."),
                );
                spawn_host_key_unknown_dialog(
                    self.upcast_ref(),
                    &details,
                    glib::clone!(
                        #[weak(rename_to = window)]
                        self,
                        move |approved_fp| {
                            window.start_connect(Some(approved_fp));
                        }
                    ),
                    glib::clone!(
                        #[weak(rename_to = window)]
                        self,
                        move || {
                            window.set_connection_state(
                                ConnectionState::Disconnected,
                                Some("Host key verification cancelled."),
                            );
                        }
                    ),
                );
            }
            SshError::HostKeyMismatch(_, details) => {
                self.set_connection_state(
                    ConnectionState::ConnectionFailed,
                    Some("Aborted: remote SSH host key changed."),
                );
                spawn_host_key_mismatch_dialog(self.upcast_ref(), &details);
            }
            SshError::AuthRequired {
                needs_password: _,
                needs_passphrase,
                message,
            } => {
                self.set_connection_state(ConnectionState::Authenticating, Some(&message));
                let title = if needs_passphrase {
                    "Unlock SSH Private Key"
                } else {
                    "SSH Authentication"
                };
                spawn_auth_prompt_dialog(
                    self.upcast_ref(),
                    title,
                    &message,
                    needs_passphrase,
                    glib::clone!(
                        #[weak(rename_to = window)]
                        self,
                        move |secret, save| {
                            if needs_passphrase {
                                window
                                    .imp()
                                    .transient_passphrase
                                    .replace(Some(secret.clone()));
                                if save {
                                    let _ = credentials::store_secret(
                                        profile.id,
                                        &profile.name,
                                        SecretKind::PrivateKeyPassphrase,
                                        &secret,
                                    );
                                }
                            } else {
                                window
                                    .imp()
                                    .transient_password
                                    .replace(Some(secret.clone()));
                                if save {
                                    let _ = credentials::store_secret(
                                        profile.id,
                                        &profile.name,
                                        SecretKind::SshPassword,
                                        &secret,
                                    );
                                }
                            }
                            window.start_connect(None);
                        }
                    ),
                    glib::clone!(
                        #[weak(rename_to = window)]
                        self,
                        move || {
                            window.set_connection_state(
                                ConnectionState::Disconnected,
                                Some("Authentication cancelled."),
                            );
                        }
                    ),
                );
            }
            SshError::TmuxMissing {
                distro_name,
                install_command,
            } => {
                self.set_connection_state(
                    ConnectionState::ConnectionFailed,
                    Some("tmux is not installed on the remote server."),
                );
                spawn_tmux_missing_dialog(self.upcast_ref(), &distro_name, &install_command);
            }
            SshError::AuthenticationFailed(msg) => {
                self.imp().transient_password.take();
                self.imp().transient_passphrase.take();
                credentials::clear_secret(profile.id, SecretKind::SshPassword);
                credentials::clear_secret(profile.id, SecretKind::PrivateKeyPassphrase);
                self.set_connection_state(ConnectionState::ConnectionFailed, Some(&msg));
            }
            SshError::InvalidProfile(msg) | SshError::TmuxIncompatible(msg) => {
                self.set_connection_state(ConnectionState::ConnectionFailed, Some(&msg));
            }
            other => {
                let msg = other.to_string();
                if self.tab_count() > 0 {
                    self.schedule_reconnect(&msg);
                } else {
                    self.set_connection_state(ConnectionState::ConnectionFailed, Some(&msg));
                }
            }
        }
    }

    pub(super) fn schedule_reconnect(&self, reason: &str) {
        let imp = self.imp();
        if imp.detaching.get() {
            return;
        }
        let Some(app) = self.app() else {
            return;
        };
        let ssh_prefs = app.get_ssh_preferences();
        if !ssh_prefs.auto_reconnect {
            self.set_connection_state(ConnectionState::Disconnected, Some(reason));
            return;
        }

        let attempt = imp.reconnect_attempt.get();
        if ssh_prefs.max_reconnect_attempts > 0 && attempt >= ssh_prefs.max_reconnect_attempts {
            self.set_connection_state(
                ConnectionState::ConnectionFailed,
                Some(&format!(
                    "{} (stopped after {} reconnect attempts)",
                    reason, attempt
                )),
            );
            return;
        }

        let delay = calculate_reconnect_backoff_secs(attempt, ssh_prefs.max_reconnect_backoff_secs);
        imp.reconnect_attempt.set(attempt.saturating_add(1));

        let generation = imp.reconnect_generation.get().wrapping_add(1);
        imp.reconnect_generation.set(generation);

        self.set_connection_state(
            ConnectionState::Reconnecting,
            Some(&format!(
                "{} - reconnecting in {}s (attempt {})...",
                reason,
                delay,
                attempt + 1
            )),
        );

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                glib::timeout_future_seconds(delay as u32).await;
                if window.imp().reconnect_generation.get() != generation
                    || window.imp().detaching.get()
                {
                    return;
                }
                window.start_connect(None);
            }
        ));
    }

    fn initialize_tmux(&self, tmux_session: &str, startup_dir: Option<&str>, ssh_data: SSHData) {
        let imp = self.imp();
        imp.init_layout_finished
            .replace(TmuxInitState::SyncingLayout);
        imp.initial_layout_requested.set(false);
        imp.sync_in_flight.set(false);
        self.set_new_tab_pending(false);

        let sync_gen = imp.layout_sync_gen.get().wrapping_add(1);
        imp.layout_sync_gen.set(sync_gen);

        // Mark existing terminals unsynced so reconnect refreshes clean screen state.
        for sorted in imp.terminals.borrow().iter() {
            sorted.terminal.reset_for_resync();
        }

        if self.tab_count() == 0 {
            if let Some(page) = try_borrow_clone(&imp.status_page) {
                page.set_title(&format!("Loading {}...", self.profile().name));
                page.set_description(Some(
                    "Attached to remote tmux session. Synchronizing persistent tabs...",
                ));
            }
        }

        match TmuxAPI::new_remote(tmux_session, startup_dir, ssh_data, self) {
            Ok(tmux) => {
                imp.tmux.replace(Some(Rc::new(tmux)));
                self.update_tab_strip_controls();

                // Wait for tmux's %session-changed notification to send list-windows,
                // with fallback timers for slow/laggy VPS startup.
                glib::spawn_future_local(glib::clone!(
                    #[weak(rename_to = window)]
                    self,
                    async move {
                        glib::timeout_future(Duration::from_millis(1500)).await;
                        let imp = window.imp();
                        if imp.layout_sync_gen.get() != sync_gen
                            || imp.init_layout_finished.get() != TmuxInitState::SyncingLayout
                        {
                            return;
                        }
                        if !imp.initial_layout_requested.get() {
                            debug!(
                                "No %session-changed within 1.5s; sending fallback list-windows"
                            );
                            window.request_initial_layout_once();
                        }

                        glib::timeout_future(Duration::from_millis(5000)).await;
                        let imp = window.imp();
                        if imp.layout_sync_gen.get() != sync_gen
                            || imp.init_layout_finished.get() != TmuxInitState::SyncingLayout
                        {
                            return;
                        }
                        warn!(
                            "Initial tmux layout still pending after 6.5s on '{}'; retrying list-windows",
                            window.profile().name
                        );
                        if let Some(tmux) = get_tmux_ref(&window) {
                            if let Err(err) = tmux.get_initial_layout() {
                                window.handle_transport_error(&err.to_string());
                            }
                        }
                    }
                ));
            }
            Err(err) => {
                self.set_connection_state(
                    ConnectionState::ConnectionFailed,
                    Some(&err.to_string()),
                );
            }
        }
    }

    pub(super) fn handle_transport_error(&self, reason: &str) {
        let imp = self.imp();
        if imp.detaching.get() {
            return;
        }
        imp.tmux.take();
        imp.sync_in_flight.set(false);
        self.set_new_tab_pending(false);
        self.update_tab_strip_controls();
        self.schedule_reconnect(reason);
    }

    pub fn persist_workspace_metadata(&self, session_was_active: bool) {
        let Some(app) = self.app() else {
            return;
        };
        let imp = self.imp();
        let profile = self.profile();
        let mut meta = app.workspace_metadata(profile.id);

        let w = self.width();
        let h = self.height();
        if w > 0 && h > 0 {
            meta.last_window_width = Some(w);
            meta.last_window_height = Some(h);
        }

        let tabs = imp.tabs.borrow();
        if !tabs.is_empty() || !session_was_active {
            meta.last_known_tab_count = Some(tabs.len() as u32);
            meta.last_known_tabs = tabs
                .iter()
                .map(|t| SavedTabMetadata {
                    window_id: t.tab_id(),
                    name: t.tab_title(),
                    pane_count: t.pane_count(),
                })
                .collect();
        }
        if imp.focused_tab.get() > 0 || !tabs.is_empty() {
            meta.last_selected_tab_id = Some(imp.focused_tab.get());
        }
        meta.session_was_active = session_was_active;
        app.update_workspace_metadata(profile.id, meta);
    }

    fn restore_saved_tab_names(&self) {
        let names = self.imp().pending_restore_tab_names.take();
        if names.is_empty() {
            return;
        }
        let Some(tmux) = get_tmux_ref(self) else {
            return;
        };
        let startup_dir = self.profile().startup_directory;

        // Rename the initial tab to the first saved title, and create empty tabs for the rest.
        if let Some(first_tab) = self.imp().tabs.borrow().first().cloned() {
            let _ = tmux.rename_tab(first_tab.tab_id(), &names[0]);
        }
        for name in names.iter().skip(1) {
            let _ = tmux.create_named_tab(name, startup_dir.as_deref());
        }
    }

    pub fn new_tab(&self, id: u32) -> TmuxTopLevel {
        let imp = self.imp();
        let tab_view = try_borrow_clone(&imp.tab_view).expect("tab_view initialized");

        let top_level = TmuxTopLevel::new(&tab_view, self, id);
        imp.tabs.borrow_mut().push(top_level.clone());

        let page = tab_view.append(&top_level);
        page.connect_selected_notify(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |page| {
                if page.is_selected() {
                    window.gtk_tab_focus_changed(id);
                }
            }
        ));

        page.set_title(&format!("Shell {}", id));
        tab_view.set_selected_page(&page);

        if let Some(stack) = try_borrow_clone(&imp.content_stack) {
            stack.set_visible_child_name("terminal");
        }

        top_level
    }

    pub fn close_tab_from_tmux(&self, closing_tab: &TmuxTopLevel) {
        let imp = self.imp();
        if let Some(tab_view) = try_borrow_clone(&imp.tab_view) {
            imp.closing_from_tmux.set(true);
            let page = tab_view.page(closing_tab);
            tab_view.close_page(&page);
            imp.closing_from_tmux.set(false);
        }
        self.persist_workspace_metadata(self.tab_count() > 0);
        if let Some(app) = self.app() {
            app.refresh_vps_manager();
        }
    }

    pub fn create_new_remote_tab(&self) {
        let imp = self.imp();
        let Some(tmux) = get_tmux_ref(self) else {
            warn!(
                "Ignoring create_new_remote_tab for '{}': tmux not connected (state={:?})",
                self.profile().name,
                self.connection_state()
            );
            return;
        };
        if imp.init_layout_finished.get() == TmuxInitState::SyncingLayout {
            debug!(
                "Ignoring create_new_remote_tab for '{}': initial layout still syncing",
                self.profile().name
            );
            return;
        }
        if imp.pending_new_tab.get() {
            debug!(
                "Ignoring duplicate create_new_remote_tab for '{}': previous request still awaiting remote VPS",
                self.profile().name
            );
            return;
        }
        let inherit_cwd = self
            .app()
            .map(|a| a.get_workspace_defaults().inherit_remote_cwd)
            .unwrap_or(true);
        let fallback_dir = self.profile().startup_directory;
        debug!(
            "Requesting new remote tab for '{}' (inherit_cwd={}, fallback_dir={:?})",
            self.profile().name,
            inherit_cwd,
            fallback_dir
        );
        self.set_new_tab_pending(true);
        if let Err(err) = tmux.new_remote_tab(inherit_cwd, fallback_dir.as_deref()) {
            warn!("Failed to send new_remote_tab command: {}", err);
            self.set_new_tab_pending(false);
            self.handle_transport_error(&err.to_string());
        }
    }

    pub fn request_close_active_tab(&self) {
        let Some(tab_view) = try_borrow_clone(&self.imp().tab_view) else {
            return;
        };
        let Some(page) = tab_view.selected_page() else {
            return;
        };
        if let Ok(top_level) = page.child().downcast::<TmuxTopLevel>() {
            self.request_close_tab(top_level.tab_id());
        }
    }

    pub fn request_close_tab(&self, tab_id: u32) {
        let Some(tmux) = get_tmux_ref(self) else {
            return;
        };
        let confirm = self
            .app()
            .map(|a| a.get_workspace_defaults().confirm_close_tab)
            .unwrap_or(true);

        if !confirm {
            if let Err(err) = tmux.close_tab_by_id(tab_id) {
                self.handle_transport_error(&err.to_string());
            }
            return;
        }

        let tab_title = self
            .get_top_level(tab_id)
            .map(|t| t.tab_title())
            .unwrap_or_else(|| format!("Tab {}", tab_id));

        spawn_confirm_dialog(
            self.upcast_ref(),
            "Close Remote Tab",
            &format!("Close tab '{}'?", tab_title),
            "Closing this tab terminates the corresponding remote tmux window and any foreground processes running inside it.",
            "Close Tab",
            true,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move || {
                    if let Some(tmux) = get_tmux_ref(&window) {
                        if let Err(err) = tmux.close_tab_by_id(tab_id) {
                            window.handle_transport_error(&err.to_string());
                        }
                    }
                }
            ),
        );
    }

    pub fn select_prev_tab(&self) {
        let Some(tab_view) = try_borrow_clone(&self.imp().tab_view) else {
            return;
        };
        let n = tab_view.n_pages();
        if n <= 1 {
            return;
        }
        if let Some(current) = tab_view.selected_page() {
            let pos = tab_view.page_position(&current);
            let prev = if pos <= 0 { n - 1 } else { pos - 1 };
            let page = tab_view.nth_page(prev);
            tab_view.set_selected_page(&page);
            self.focus_active_terminal_deferred();
        }
    }

    pub fn select_next_tab(&self) {
        let Some(tab_view) = try_borrow_clone(&self.imp().tab_view) else {
            return;
        };
        let n = tab_view.n_pages();
        if n <= 1 {
            return;
        }
        if let Some(current) = tab_view.selected_page() {
            let pos = tab_view.page_position(&current);
            let next = (pos + 1) % n;
            let page = tab_view.nth_page(next);
            tab_view.set_selected_page(&page);
            self.focus_active_terminal_deferred();
        }
    }

    pub fn select_tab_by_index(&self, one_based_index: u8) {
        let Some(tab_view) = try_borrow_clone(&self.imp().tab_view) else {
            return;
        };
        let idx = (one_based_index as i32) - 1;
        if idx >= 0 && idx < tab_view.n_pages() {
            let page = tab_view.nth_page(idx);
            tab_view.set_selected_page(&page);
            self.focus_active_terminal_deferred();
        }
    }

    pub fn open_another_workspace_window(&self) {
        if let Some(app) = self.app() {
            app.open_vps_workspace(self.profile_id(), true);
        }
    }

    pub fn adjust_font_scale(&self, delta_points: f64) {
        let current = self.imp().font_scale_delta.get();
        let next = (current + delta_points).clamp(-6.0, 24.0);
        self.imp().font_scale_delta.set(next);
        let cfg = self.effective_terminal_config();
        self.update_terminal_config(&cfg);
        self.resync_tmux_size();
    }

    pub fn reset_font_scale(&self) {
        self.imp().font_scale_delta.set(0.0);
        let cfg = self.effective_terminal_config();
        self.update_terminal_config(&cfg);
        self.resync_tmux_size();
    }

    pub fn toggle_fullscreen_mode(&self) {
        let next = !self.imp().is_fullscreen.get();
        self.imp().is_fullscreen.set(next);
        if next {
            self.fullscreen();
        } else {
            self.unfullscreen();
        }
    }

    pub fn toggle_search_bar(&self) {
        let Some(search_bar) = try_borrow_clone(&self.imp().search_bar) else {
            return;
        };
        let next = !search_bar.is_search_mode();
        search_bar.set_search_mode(next);
        if next {
            if let Some(entry) = try_borrow_clone(&self.imp().search_entry) {
                entry.grab_focus();
                entry.select_region(0, -1);
            }
        }
    }

    fn active_terminal(&self) -> Option<TmuxTerminal> {
        let tab_view = try_borrow_clone(&self.imp().tab_view)?;
        let page = tab_view.selected_page()?;
        let top_level: TmuxTopLevel = page.child().downcast().ok()?;
        top_level.active_terminal()
    }

    fn apply_search(&self, jump_next: bool) {
        let Some(term) = self.active_terminal() else {
            return;
        };
        let query = try_borrow_clone(&self.imp().search_entry)
            .map(|e| e.text().to_string())
            .unwrap_or_default();
        let case_sensitive = try_borrow_clone(&self.imp().search_case_btn)
            .map(|b| b.is_active())
            .unwrap_or(false);
        let use_regex = try_borrow_clone(&self.imp().search_regex_btn)
            .map(|b| b.is_active())
            .unwrap_or(false);

        if term.set_search_pattern(&query, case_sensitive, use_regex) {
            if jump_next {
                term.search_find_next();
            } else {
                term.search_find_previous();
            }
        }
    }

    fn search_step(&self, forward: bool) {
        let Some(term) = self.active_terminal() else {
            return;
        };
        if forward {
            term.search_find_next();
        } else {
            term.search_find_previous();
        }
    }

    fn clear_active_search(&self) {
        for sorted in self.imp().terminals.borrow().iter() {
            sorted.terminal.clear_search();
        }
        if let Some(term) = self.active_terminal() {
            term.grab_focus();
        }
    }

    pub fn register_terminal(&self, pane_id: u32, terminal: &TmuxTerminal) {
        let imp = self.imp();
        imp.terminals.borrow_mut().insert(pane_id, terminal);
        debug!("Terminal with ID {} registered", pane_id);

        let char_size = terminal.get_char_width_height();
        imp.char_size.replace(char_size);
    }

    pub fn unregister_terminal(&self, pane_id: u32) {
        self.imp().terminals.borrow_mut().remove(pane_id);
        debug!("Terminal with ID {} unregistered", pane_id);
    }

    pub(super) fn get_top_level(&self, id: u32) -> Option<TmuxTopLevel> {
        self.imp()
            .tabs
            .borrow()
            .iter()
            .find(|t| t.tab_id() == id)
            .cloned()
    }

    pub fn get_terminal_by_id(&self, id: u32) -> Option<TmuxTerminal> {
        self.imp().terminals.borrow().get(id)
    }

    pub fn update_terminal_config(&self, config: &TerminalConfig) {
        let terminals = self.imp().terminals.borrow();
        for sorted in terminals.iter() {
            sorted.terminal.update_config(config);
        }
    }

    #[inline]
    pub fn tmux_handle_keybinding(&self, action: KeyboardAction, pane_id: u32) {
        let inherit_cwd = self
            .app()
            .map(|a| a.get_workspace_defaults().inherit_remote_cwd)
            .unwrap_or(true);
        let startup_dir = self.profile().startup_directory;
        if let Some(tmux) = get_tmux_ref(self) {
            if let Err(err) =
                tmux.send_keybinding(action, pane_id, inherit_cwd, startup_dir.as_deref())
            {
                self.handle_transport_error(&err.to_string());
            }
        }
    }

    pub fn gtk_terminal_focus_changed(&self, term_id: u32) {
        if let Some(tmux) = get_tmux_ref(self) {
            if let Err(err) = tmux.select_terminal(term_id) {
                self.handle_transport_error(&err.to_string());
            }
        }
    }

    pub fn gtk_tab_focus_changed(&self, tab_id: u32) {
        let imp = self.imp();
        if imp.init_layout_finished.get() == TmuxInitState::Done {
            imp.focused_tab.replace(tab_id);
            if let Some(tmux) = get_tmux_ref(self) {
                if let Err(err) = tmux.select_tab(tab_id) {
                    self.handle_transport_error(&err.to_string());
                }
            }
        }
    }

    pub fn clipboard_paste_event(&self, pane_id: u32) {
        let Some(display) = gtk4::gdk::Display::default() else {
            return;
        };
        let clipboard = display.clipboard();
        let future = clipboard.read_text_future();

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                if let Ok(Some(output)) = future.await {
                    window.send_clipboard(pane_id, output.as_str());
                }
            }
        ));
    }
}

fn menu_btn(label: &str) -> Button {
    let btn = Button::builder()
        .label(label)
        .halign(Align::Fill)
        .css_classes(["menu_item_btn"])
        .build();
    if let Some(child) = btn.child() {
        child.set_halign(Align::Start);
    }
    btn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_reconnect_backoff_is_bounded() {
        assert_eq!(calculate_reconnect_backoff_secs(0, 30), 2);
        assert_eq!(calculate_reconnect_backoff_secs(1, 30), 4);
        assert_eq!(calculate_reconnect_backoff_secs(2, 30), 8);
        assert_eq!(calculate_reconnect_backoff_secs(3, 30), 16);
        assert_eq!(calculate_reconnect_backoff_secs(4, 30), 30);
        assert_eq!(calculate_reconnect_backoff_secs(10, 30), 30);
    }
}
