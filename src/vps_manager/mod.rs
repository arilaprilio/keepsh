mod imp;
mod profile_dialog;

use glib::{subclass::types::ObjectSubclassIsExt, Object, Propagation};
use gtk4::{
    gdk::{Key, ModifierType},
    Align, Box, Button, EventControllerKey, Image, Label, ListBox, ListBoxRow, MenuButton,
    Orientation, Popover, ScrolledWindow, SearchBar, SearchEntry, SelectionMode, Separator,
    Spinner, Stack, ToggleButton,
};
use libadwaita::{gio, glib, prelude::*, ApplicationWindow, Banner, Clamp, HeaderBar, StatusPage};

use crate::{
    application::IvyApplication,
    credentials::{self, SecretKind},
    modals::spawn_confirm_dialog,
    profiles::{ProfileSort, VpsProfile},
    ssh::{probe_workspace_status, terminate_remote_workspace, ConnectionState, SshConnectRequest},
};

use imp::ProbedStatus;
use profile_dialog::spawn_profile_dialog;

glib::wrapper! {
    pub struct VpsManagerWindow(ObjectSubclass<imp::VpsManagerPriv>)
        @extends ApplicationWindow, gtk4::ApplicationWindow, gtk4::Window, gtk4::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk4::Accessible, gtk4::Buildable,
                    gtk4::ConstraintTarget, gtk4::Native, gtk4::Root, gtk4::ShortcutManager;
}

impl VpsManagerWindow {
    pub fn new(app: &IvyApplication) -> Self {
        let window: Self = Object::builder().build();
        window.set_application(Some(app));
        window.set_title(Some("Keepsh"));
        window.set_default_width(760);
        window.set_default_height(560);

        let header = HeaderBar::new();

        let search_toggle = ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Search servers (Ctrl+F)")
            .css_classes(["chrome_btn", "raised"])
            .build();
        header.pack_start(&search_toggle);

        let sort_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["linked", "chrome_segmented"])
            .build();
        let sort_recent = ToggleButton::builder().label("Recent").active(true).build();
        let sort_name = ToggleButton::builder()
            .label("Name")
            .group(&sort_recent)
            .build();
        let sort_host = ToggleButton::builder()
            .label("Host")
            .group(&sort_recent)
            .build();
        sort_box.append(&sort_recent);
        sort_box.append(&sort_name);
        sort_box.append(&sort_host);
        header.pack_start(&sort_box);

        let add_btn = Button::builder()
            .label("Add VPS")
            .icon_name("list-add-symbolic")
            .css_classes(["suggested-action"])
            .tooltip_text("Add a new VPS profile")
            .build();
        let settings_btn = Button::builder()
            .icon_name("preferences-system-symbolic")
            .tooltip_text("Preferences")
            .css_classes(["chrome_btn", "raised"])
            .build();
        header.pack_end(&add_btn);
        header.pack_end(&settings_btn);

        let search_entry = SearchEntry::builder()
            .placeholder_text("Filter by server name, host, username, or alias...")
            .hexpand(true)
            .build();
        let search_bar = SearchBar::builder()
            .child(&search_entry)
            .show_close_button(true)
            .build();
        search_bar.connect_entry(&search_entry);
        search_toggle
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();

        let banner = Banner::builder()
            .revealed(false)
            .button_label("Dismiss")
            .build();
        banner.connect_button_clicked(|b| b.set_revealed(false));

        let empty_add_btn = Button::builder()
            .label("Add Your First VPS")
            .halign(Align::Center)
            .css_classes(["suggested-action", "pill"])
            .build();
        let empty_page = StatusPage::builder()
            .icon_name("network-server-symbolic")
            .title("My Servers")
            .description("Save a VPS profile to launch a dedicated, persistent remote terminal workspace backed by tmux.")
            .child(&empty_add_btn)
            .build();

        let no_results_page = StatusPage::builder()
            .icon_name("system-search-symbolic")
            .title("No Matching Servers")
            .description("Try a different search filter or clear the search box.")
            .build();

        let list_box = ListBox::builder()
            .selection_mode(SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();

        let list_header = Label::builder()
            .label("My Servers")
            .halign(Align::Start)
            .css_classes(["title-4"])
            .margin_bottom(8)
            .build();

        let list_container = Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .margin_top(20)
            .margin_bottom(24)
            .margin_start(16)
            .margin_end(16)
            .build();
        list_container.append(&list_header);
        list_container.append(&list_box);

        let clamp = Clamp::builder()
            .maximum_size(720)
            .child(&list_container)
            .build();
        let scrolled = ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&clamp)
            .build();

        let stack = Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&empty_page, Some("empty"));
        stack.add_named(&no_results_page, Some("no-results"));
        stack.add_named(&scrolled, Some("list"));

        let root = Box::new(Orientation::Vertical, 0);
        root.append(&header);
        root.append(&search_bar);
        root.append(&banner);
        root.append(&stack);
        window.set_content(Some(&root));

        let imp = window.imp();
        imp.list_box.replace(Some(list_box));
        imp.content_stack.replace(Some(stack));
        imp.search_bar.replace(Some(search_bar.clone()));
        imp.search_entry.replace(Some(search_entry.clone()));
        imp.banner.replace(Some(banner));

        add_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.open_add_dialog()
        ));
        empty_add_btn.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.open_add_dialog()
        ));
        settings_btn.connect_clicked(glib::clone!(
            #[weak]
            app,
            move |_| app.show_settings()
        ));

        search_entry.connect_search_changed(glib::clone!(
            #[weak]
            window,
            move |entry| {
                window.imp().search_query.replace(entry.text().to_string());
                window.refresh_list();
            }
        ));

        for (btn, mode) in [
            (sort_recent, ProfileSort::LastConnectedDesc),
            (sort_name, ProfileSort::NameAsc),
            (sort_host, ProfileSort::HostAsc),
        ] {
            btn.connect_toggled(glib::clone!(
                #[weak]
                window,
                move |b| {
                    if b.is_active() {
                        window.imp().sort_mode.replace(mode);
                        window.refresh_list();
                    }
                }
            ));
        }

        let key_ctl = EventControllerKey::new();
        key_ctl.connect_key_pressed(glib::clone!(
            #[weak]
            search_toggle,
            #[weak]
            search_entry,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, keyval, _, state| {
                if state.contains(ModifierType::CONTROL_MASK) && matches!(keyval, Key::f | Key::F) {
                    search_toggle.set_active(true);
                    search_entry.grab_focus();
                    return Propagation::Stop;
                }
                Propagation::Proceed
            }
        ));
        window.add_controller(key_ctl);

        window.refresh_list();
        window
    }

    fn app(&self) -> Option<IvyApplication> {
        self.application()?.downcast::<IvyApplication>().ok()
    }

    pub fn show_banner(&self, message: &str) {
        if let Some(banner) = self.imp().banner.borrow().as_ref() {
            banner.set_title(message);
            banner.set_revealed(true);
        }
    }

    fn open_add_dialog(&self) {
        spawn_profile_dialog(
            self.upcast_ref(),
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |profile| {
                    if let Some(app) = window.app() {
                        if let Err(err) = app.add_vps_profile(profile) {
                            window.show_banner(&err);
                        } else {
                            window.refresh_list();
                        }
                    }
                }
            ),
        );
    }

    fn open_edit_dialog(&self, profile: VpsProfile) {
        spawn_profile_dialog(
            self.upcast_ref(),
            Some(profile),
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |updated| {
                    if let Some(app) = window.app() {
                        if let Err(err) = app.update_vps_profile(updated) {
                            window.show_banner(&err);
                        } else {
                            window.refresh_list();
                        }
                    }
                }
            ),
        );
    }

    pub fn refresh_list(&self) {
        let Some(app) = self.app() else {
            return;
        };
        let imp = self.imp();
        let Some(list_box) = imp.list_box.borrow().clone() else {
            return;
        };
        let Some(stack) = imp.content_stack.borrow().clone() else {
            return;
        };

        while let Some(child) = list_box.first_child() {
            list_box.remove(&child);
        }

        let total_profiles = app.profile_count();
        if total_profiles == 0 {
            stack.set_visible_child_name("empty");
            return;
        }

        let query = imp.search_query.borrow().clone();
        let sort = imp.sort_mode.get();
        let profiles = app.list_vps_profiles(&query, sort);

        if profiles.is_empty() {
            stack.set_visible_child_name("no-results");
            return;
        }

        stack.set_visible_child_name("list");
        for profile in profiles {
            let row = self.build_profile_row(&app, profile);
            list_box.append(&row);
        }
    }

    fn build_profile_row(&self, app: &IvyApplication, profile: VpsProfile) -> ListBoxRow {
        let id = profile.id;
        let meta = app.workspace_metadata(id);
        let live_state = app.live_workspace_state(id);
        let live_tabs = app.live_workspace_tab_count(id);
        let probed = self.imp().probed.borrow().get(&id).cloned();

        let outer = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(14)
            .margin_end(14)
            .build();

        let status_dot = Label::builder().label("●").valign(Align::Center).build();
        match live_state {
            Some(ConnectionState::Connected) => status_dot.add_css_class("status_dot_connected"),
            Some(ConnectionState::Connecting)
            | Some(ConnectionState::Authenticating)
            | Some(ConnectionState::Reconnecting) => {
                status_dot.add_css_class("status_dot_connecting");
            }
            Some(ConnectionState::ConnectionFailed) => {
                status_dot.add_css_class("status_dot_error");
            }
            _ => status_dot.add_css_class("status_dot_idle"),
        }

        let icon = Image::from_icon_name(
            profile
                .icon_name
                .as_deref()
                .unwrap_or("network-server-symbolic"),
        );
        icon.set_pixel_size(24);
        icon.set_valign(Align::Center);

        let info_box = Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .valign(Align::Center)
            .build();

        let title = Label::builder()
            .label(&profile.name)
            .halign(Align::Start)
            .css_classes(["heading"])
            .build();

        let os_text = probed
            .as_ref()
            .and_then(|p| p.os_name.as_deref())
            .or(meta.last_known_os.as_deref());
        let endpoint = profile.display_endpoint();
        let subtitle_text = if let Some(os) = os_text {
            format!("{} | {}", os, endpoint)
        } else {
            endpoint
        };
        let subtitle = Label::builder()
            .label(&subtitle_text)
            .halign(Align::Start)
            .css_classes(["dim-label", "caption"])
            .build();

        let status_line = match (live_state, live_tabs, &probed) {
            (Some(ConnectionState::Connected), Some(tabs), _) => {
                format!(
                    "Connected - {} active {}",
                    tabs,
                    if tabs == 1 { "tab" } else { "tabs" }
                )
            }
            (Some(state), _, _) => state.label().to_string(),
            (None, _, Some(p)) if p.probing => "Checking remote tmux session...".to_string(),
            (None, _, Some(p)) if p.live_tab_count.is_some() => {
                let n = p.live_tab_count.unwrap_or(0);
                if n > 0 {
                    format!(
                        "{} persistent {} running on server",
                        n,
                        if n == 1 { "tab" } else { "tabs" }
                    )
                } else {
                    "No active remote session".to_string()
                }
            }
            (None, _, Some(p)) if p.error.is_some() => {
                format!("Check failed: {}", p.error.as_deref().unwrap_or(""))
            }
            _ => {
                if let Some(last_tabs) = meta
                    .last_known_tab_count
                    .filter(|&c| c > 0 && meta.session_was_active)
                {
                    format!(
                        "Last known: {} persistent {}",
                        last_tabs,
                        if last_tabs == 1 { "tab" } else { "tabs" }
                    )
                } else {
                    "Not connected".to_string()
                }
            }
        };

        let status_label = Label::builder()
            .label(&status_line)
            .halign(Align::Start)
            .css_classes(["caption"])
            .build();

        info_box.append(&title);
        info_box.append(&subtitle);
        info_box.append(&status_label);

        let is_resumable = live_state.is_some()
            || probed.as_ref().and_then(|p| p.live_tab_count).unwrap_or(0) > 0
            || meta.session_was_active;

        let action_box = Box::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .valign(Align::Center)
            .build();

        if probed.as_ref().is_some_and(|p| p.probing) {
            let spinner = Spinner::builder().spinning(true).build();
            action_box.append(&spinner);
        }

        let open_btn = Button::builder()
            .label(if is_resumable { "Resume" } else { "Connect" })
            .css_classes([if live_state == Some(ConnectionState::Connected) {
                "suggested-action"
            } else {
                "action_btn"
            }])
            .build();
        open_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                if let Some(app) = window.app() {
                    app.open_vps_workspace(id, false);
                }
            }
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

        let new_win_btn = menu_action_button("Open New Window");
        let check_btn = menu_action_button("Check Remote Status");
        let edit_btn = menu_action_button("Edit Profile");
        let dup_btn = menu_action_button("Duplicate Profile");
        let terminate_btn = menu_action_button("Terminate Remote Workspace");
        terminate_btn.add_css_class("error");
        let remove_btn = menu_action_button("Remove Local Profile");
        remove_btn.add_css_class("error");

        menu_box.append(&new_win_btn);
        menu_box.append(&check_btn);
        menu_box.append(&Separator::new(Orientation::Horizontal));
        menu_box.append(&edit_btn);
        menu_box.append(&dup_btn);
        menu_box.append(&Separator::new(Orientation::Horizontal));
        menu_box.append(&terminate_btn);
        menu_box.append(&remove_btn);
        menu_popover.set_child(Some(&menu_box));

        let menu_btn = MenuButton::builder()
            .icon_name("view-more-symbolic")
            .popover(&menu_popover)
            .tooltip_text("Server actions")
            .css_classes(["chrome_btn"])
            .build();

        new_win_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                if let Some(app) = window.app() {
                    app.open_vps_workspace(id, true);
                }
            }
        ));

        let profile_for_probe = profile.clone();
        check_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.probe_profile_remote_status(profile_for_probe.clone());
            }
        ));

        let profile_for_edit = profile.clone();
        edit_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                window.open_edit_dialog(profile_for_edit.clone());
            }
        ));

        dup_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                if let Some(app) = window.app() {
                    if let Err(err) = app.duplicate_vps_profile(id) {
                        window.show_banner(&err);
                    } else {
                        window.refresh_list();
                    }
                }
            }
        ));

        let profile_for_term = profile.clone();
        terminate_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                let target = profile_for_term.clone();
                spawn_confirm_dialog(
                    window.upcast_ref(),
                    "Terminate Remote Workspace",
                    &format!("Terminate '{}' on remote server?", target.name),
                    "This will permanently kill this workspace's managed tmux session and stop processes running inside its tabs. Unrelated personal tmux sessions on the server will not be touched.",
                    "Terminate Workspace",
                    true,
                    glib::clone!(
                        #[weak]
                        window,
                        move || window.terminate_profile_remote_workspace(target.clone())
                    ),
                );
            }
        ));

        let name_for_rm = profile.name.clone();
        remove_btn.connect_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[weak]
            menu_popover,
            move |_| {
                menu_popover.popdown();
                spawn_confirm_dialog(
                    window.upcast_ref(),
                    "Remove VPS Profile",
                    &format!("Remove '{}' from saved servers?", name_for_rm),
                    "Removing a local VPS profile deletes saved profile settings and stored keyring credentials on this machine. Any running remote tmux sessions on the VPS will remain untouched.",
                    "Remove Profile",
                    true,
                    glib::clone!(
                        #[weak]
                        window,
                        move || {
                            if let Some(app) = window.app() {
                                if let Err(err) = app.remove_vps_profile(id) {
                                    window.show_banner(&err);
                                } else {
                                    window.refresh_list();
                                }
                            }
                        }
                    ),
                );
            }
        ));

        action_box.append(&open_btn);
        action_box.append(&menu_btn);

        outer.append(&status_dot);
        outer.append(&icon);
        outer.append(&info_box);
        outer.append(&action_box);

        let row = ListBoxRow::builder()
            .child(&outer)
            .activatable(true)
            .build();
        row.connect_activate(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                if let Some(app) = window.app() {
                    app.open_vps_workspace(id, false);
                }
            }
        ));
        row
    }

    fn probe_profile_remote_status(&self, profile: VpsProfile) {
        let Some(app) = self.app() else {
            return;
        };
        let id = profile.id;
        let ssh_prefs = app.get_ssh_preferences();

        self.imp().probed.borrow_mut().insert(
            id,
            ProbedStatus {
                live_tab_count: None,
                os_name: None,
                probing: true,
                error: None,
            },
        );
        self.refresh_list();

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let req = SshConnectRequest {
                    password: credentials::lookup_secret(id, SecretKind::SshPassword),
                    passphrase: credentials::lookup_secret(id, SecretKind::PrivateKeyPassphrase),
                    keepalive_secs: profile
                        .preferences
                        .keepalive_interval_secs
                        .unwrap_or(ssh_prefs.keepalive_interval_secs),
                    connect_timeout_secs: ssh_prefs.connect_timeout_secs,
                    trust_fingerprint_once: None,
                    profile,
                };

                let result = gio::spawn_blocking(move || probe_workspace_status(&req)).await;
                let status = match result {
                    Ok(Ok(probe)) => {
                        log::debug!(
                            "Status probe succeeded for {}: session_exists={} windows={}",
                            id,
                            probe.session_exists,
                            probe.window_count
                        );
                        if let Some(app) = window.app() {
                            let mut meta = app.workspace_metadata(id);
                            if probe.os_pretty_name.is_some() {
                                meta.last_known_os = probe.os_pretty_name.clone();
                            }
                            meta.last_known_tab_count = Some(probe.window_count);
                            meta.session_was_active = probe.session_exists;
                            app.update_workspace_metadata(id, meta);
                        }
                        ProbedStatus {
                            live_tab_count: Some(probe.window_count),
                            os_name: probe.os_pretty_name,
                            probing: false,
                            error: None,
                        }
                    }
                    Ok(Err(err)) => {
                        log::warn!("Status probe failed for {}: {}", id, err);
                        ProbedStatus {
                            live_tab_count: None,
                            os_name: None,
                            probing: false,
                            error: Some(err.to_string()),
                        }
                    }
                    Err(_) => ProbedStatus {
                        live_tab_count: None,
                        os_name: None,
                        probing: false,
                        error: Some("Background probe canceled".to_string()),
                    },
                };

                window.imp().probed.borrow_mut().insert(id, status);
                window.refresh_list();
            }
        ));
    }

    fn terminate_profile_remote_workspace(&self, profile: VpsProfile) {
        let Some(app) = self.app() else {
            return;
        };
        let id = profile.id;
        let name = profile.name.clone();
        let ssh_prefs = app.get_ssh_preferences();

        app.close_workspace_windows_for_profile(id);

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let req = SshConnectRequest {
                    password: credentials::lookup_secret(id, SecretKind::SshPassword),
                    passphrase: credentials::lookup_secret(id, SecretKind::PrivateKeyPassphrase),
                    keepalive_secs: ssh_prefs.keepalive_interval_secs,
                    connect_timeout_secs: ssh_prefs.connect_timeout_secs,
                    trust_fingerprint_once: None,
                    profile,
                };
                let res = gio::spawn_blocking(move || terminate_remote_workspace(&req)).await;
                match res {
                    Ok(Ok(())) => {
                        if let Some(app) = window.app() {
                            let mut meta = app.workspace_metadata(id);
                            meta.session_was_active = false;
                            meta.last_known_tab_count = Some(0);
                            meta.last_known_tabs.clear();
                            app.update_workspace_metadata(id, meta);
                        }
                        window.imp().probed.borrow_mut().remove(&id);
                        window.show_banner(&format!(
                            "Terminated remote workspace '{}'. Unrelated tmux sessions were not affected.",
                            name
                        ));
                    }
                    Ok(Err(err)) => {
                        window.show_banner(&format!("Failed to terminate '{}': {}", name, err));
                    }
                    Err(_) => {
                        window.show_banner("Termination task failed unexpectedly.");
                    }
                }
                window.refresh_list();
            }
        ));
    }
}

fn menu_action_button(label: &str) -> Button {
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
