use std::{cell::Cell, rc::Rc};

use glib::Propagation;
use gtk4::{
    gdk::Key, Adjustment, Align, Box, Button, Entry, EventControllerKey, FileDialog, FlowBox,
    Label, Orientation, PasswordEntry, ScrolledWindow, SelectionMode, SpinButton, ToggleButton,
};
use libadwaita::{prelude::*, ApplicationWindow, Clamp, HeaderBar, PreferencesGroup, Window};

use crate::{
    config::color_scheme_preset_names,
    credentials::{self, SecretKind},
    profiles::{AuthMethod, VpsProfile, WorkspacePreferences},
};

pub fn spawn_profile_dialog<F>(parent: &ApplicationWindow, existing: Option<VpsProfile>, on_save: F)
where
    F: Fn(VpsProfile) + 'static,
{
    let Some(app) = parent.application() else {
        return;
    };

    let is_edit = existing.is_some();
    let base_profile = existing.unwrap_or_else(|| VpsProfile::new("", "", ""));
    let profile_id = base_profile.id;
    let last_connected = base_profile.last_connected;

    let dialog = Window::builder()
        .application(&app)
        .title(if is_edit {
            "Edit VPS Profile"
        } else {
            "Add VPS Profile"
        })
        .default_width(520)
        .default_height(640)
        .modal(true)
        .transient_for(parent)
        .build();

    let key_ctl = EventControllerKey::new();
    key_ctl.connect_key_pressed(glib::clone!(
        #[weak]
        dialog,
        #[upgrade_or]
        Propagation::Proceed,
        move |_, keyval, _, _| {
            if keyval == Key::Escape {
                dialog.close();
                return Propagation::Stop;
            }
            Propagation::Proceed
        }
    ));
    dialog.add_controller(key_ctl);

    let header = HeaderBar::new();
    let cancel_btn = Button::builder()
        .label("Cancel")
        .css_classes(["action_btn", "raised"])
        .build();
    let save_btn = Button::builder()
        .label(if is_edit { "Save" } else { "Add VPS" })
        .css_classes(["suggested-action"])
        .build();
    header.pack_start(&cancel_btn);
    header.pack_end(&save_btn);

    let error_label = Label::builder()
        .halign(Align::Start)
        .wrap(true)
        .visible(false)
        .css_classes(["error"])
        .build();

    let name_entry = Entry::builder()
        .text(&base_profile.name)
        .placeholder_text("Production VPS")
        .hexpand(true)
        .build();
    let host_entry = Entry::builder()
        .text(&base_profile.host)
        .placeholder_text("192.0.2.10 or server.example.com")
        .hexpand(true)
        .build();
    let port_adj = Adjustment::new(base_profile.port as f64, 1.0, 65535.0, 1.0, 10.0, 0.0);
    let port_spin = SpinButton::new(Some(&port_adj), 1.0, 0);
    let user_entry = Entry::builder()
        .text(&base_profile.username)
        .placeholder_text("ubuntu")
        .hexpand(true)
        .build();
    let alias_entry = Entry::builder()
        .text(base_profile.ssh_config_alias.as_deref().unwrap_or(""))
        .placeholder_text("Optional ~/.ssh/config Host alias")
        .hexpand(true)
        .build();

    let selected_auth = Rc::new(Cell::new(base_profile.auth_method));
    let auth_box = Box::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["linked", "chrome_segmented"])
        .build();
    let mut auth_head: Option<ToggleButton> = None;
    for &(label, method) in &[
        ("Auto", AuthMethod::Auto),
        ("Agent", AuthMethod::SshAgent),
        ("Key File", AuthMethod::PrivateKey),
        ("Password", AuthMethod::Password),
    ] {
        let btn = ToggleButton::builder()
            .label(label)
            .active(method == base_profile.auth_method)
            .build();
        if let Some(head) = &auth_head {
            btn.set_group(Some(head));
        } else {
            auth_head = Some(btn.clone());
        }
        let sel = selected_auth.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                sel.set(method);
            }
        });
        auth_box.append(&btn);
    }

    let key_entry = Entry::builder()
        .text(base_profile.private_key_path.as_deref().unwrap_or(""))
        .placeholder_text("~/.ssh/id_ed25519")
        .hexpand(true)
        .build();
    let browse_key_btn = Button::builder()
        .label("Browse...")
        .css_classes(["action_btn"])
        .build();
    let key_row_box = Box::new(Orientation::Horizontal, 6);
    key_row_box.append(&key_entry);
    key_row_box.append(&browse_key_btn);

    browse_key_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        key_entry,
        move |_| {
            let file_dialog = FileDialog::builder()
                .title("Select SSH Private Key")
                .modal(true)
                .build();
            file_dialog.open(
                Some(&dialog),
                None::<&gtk4::gio::Cancellable>,
                glib::clone!(
                    #[weak]
                    key_entry,
                    move |res| {
                        if let Ok(file) = res {
                            if let Some(path) = file.path() {
                                key_entry.set_text(&path.display().to_string());
                            }
                        }
                    }
                ),
            );
        }
    ));

    let has_saved_password =
        is_edit && credentials::lookup_secret(profile_id, SecretKind::SshPassword).is_some();
    let has_saved_passphrase = is_edit
        && credentials::lookup_secret(profile_id, SecretKind::PrivateKeyPassphrase).is_some();

    let password_entry = PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(if has_saved_password {
            "Saved securely (leave blank to keep current password)"
        } else {
            "Optional (saved securely via Secret Service or encrypted vault)"
        })
        .hexpand(true)
        .build();
    let passphrase_entry = PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(if has_saved_passphrase {
            "Saved securely (leave blank to keep current passphrase)"
        } else {
            "Optional key passphrase (saved securely)"
        })
        .hexpand(true)
        .build();

    let startup_dir_entry = Entry::builder()
        .text(base_profile.startup_directory.as_deref().unwrap_or(""))
        .placeholder_text("Optional, e.g. /srv/app")
        .hexpand(true)
        .build();

    let mut scheme_names = vec!["Global"];
    scheme_names.extend_from_slice(color_scheme_preset_names());
    let selected_scheme_idx = Rc::new(Cell::new(
        base_profile
            .color_scheme
            .as_deref()
            .and_then(|s| scheme_names.iter().position(|n| *n == s))
            .unwrap_or(0),
    ));
    let scheme_flow = FlowBox::builder()
        .selection_mode(SelectionMode::None)
        .row_spacing(4)
        .column_spacing(4)
        .max_children_per_line(3)
        .build();
    let mut scheme_head: Option<ToggleButton> = None;
    for (idx, &name) in scheme_names.iter().enumerate() {
        let btn = ToggleButton::builder()
            .label(name)
            .active(idx == selected_scheme_idx.get())
            .css_classes(["scheme_btn"])
            .build();
        if let Some(head) = &scheme_head {
            btn.set_group(Some(head));
        } else {
            scheme_head = Some(btn.clone());
        }
        let sel = selected_scheme_idx.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                sel.set(idx);
            }
        });
        scheme_flow.insert(&btn, -1);
    }

    let accent_entry = Entry::builder()
        .text(base_profile.accent_color.as_deref().unwrap_or(""))
        .placeholder_text("Optional hex tag, e.g. #3584E4")
        .hexpand(true)
        .build();

    let font_override_entry = Entry::builder()
        .text(base_profile.preferences.font.as_deref().unwrap_or(""))
        .placeholder_text("Optional, e.g. JetBrains Mono 11")
        .hexpand(true)
        .build();

    let scrollback_override_entry = Entry::builder()
        .text(
            base_profile
                .preferences
                .scrollback_lines
                .map(|v| v.to_string())
                .unwrap_or_default(),
        )
        .placeholder_text("Global default")
        .hexpand(true)
        .build();

    let keepalive_override_entry = Entry::builder()
        .text(
            base_profile
                .preferences
                .keepalive_interval_secs
                .map(|v| v.to_string())
                .unwrap_or_default(),
        )
        .placeholder_text("Global default (seconds)")
        .hexpand(true)
        .build();

    let conn_group = PreferencesGroup::builder()
        .title("Server Connection")
        .build();
    conn_group.add(&labeled_row("Display Name", &name_entry));
    conn_group.add(&labeled_row("Host / IP Address", &host_entry));
    conn_group.add(&labeled_row("SSH Port", &port_spin));
    conn_group.add(&labeled_row("Username", &user_entry));
    conn_group.add(&labeled_row("SSH Config Alias", &alias_entry));

    let auth_group = PreferencesGroup::builder()
        .title("Authentication")
        .description(
            "Passwords and passphrases are stored via Linux Secret Service, or an AES-256-GCM encrypted local vault when no keyring daemon is running.",
        )
        .build();
    auth_group.add(&labeled_row("Method", &auth_box));
    auth_group.add(&labeled_row("Private Key Path", &key_row_box));
    auth_group.add(&labeled_row("SSH Password", &password_entry));
    auth_group.add(&labeled_row("Key Passphrase", &passphrase_entry));

    let ws_group = PreferencesGroup::builder()
        .title("Workspace Preferences")
        .build();
    ws_group.add(&labeled_row("Startup Directory", &startup_dir_entry));
    ws_group.add(&labeled_row("Color Scheme", &scheme_flow));
    ws_group.add(&labeled_row("Server Color", &accent_entry));
    ws_group.add(&labeled_row("Font Override", &font_override_entry));
    ws_group.add(&labeled_row("Scrollback Lines", &scrollback_override_entry));
    ws_group.add(&labeled_row("SSH Keepalive (s)", &keepalive_override_entry));

    let form_box = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(16)
        .margin_top(16)
        .margin_bottom(24)
        .margin_start(16)
        .margin_end(16)
        .build();
    form_box.append(&error_label);
    form_box.append(&conn_group);
    form_box.append(&auth_group);
    form_box.append(&ws_group);

    let clamp = Clamp::builder().maximum_size(560).child(&form_box).build();
    let scrolled = ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&clamp)
        .build();

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header);
    root.append(&scrolled);
    dialog.set_content(Some(&root));

    cancel_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| dialog.close()
    ));

    let name_entry_focus = name_entry.clone();
    save_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        error_label,
        move |_| {
            let auth_method = selected_auth.get();

            let opt_trimmed = |s: String| {
                let t = s.trim().to_string();
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            };

            let scrollback_text = scrollback_override_entry.text().trim().to_string();
            let scrollback_lines = if scrollback_text.is_empty() {
                None
            } else {
                match scrollback_text.parse::<u32>() {
                    Ok(v) => Some(v),
                    Err(_) => {
                        error_label.set_label("Scrollback lines must be a positive whole number.");
                        error_label.set_visible(true);
                        return;
                    }
                }
            };

            let keepalive_text = keepalive_override_entry.text().trim().to_string();
            let keepalive_interval_secs = if keepalive_text.is_empty() {
                None
            } else {
                match keepalive_text.parse::<u32>() {
                    Ok(v) => Some(v),
                    Err(_) => {
                        error_label
                            .set_label("Keepalive interval must be a whole number of seconds.");
                        error_label.set_visible(true);
                        return;
                    }
                }
            };

            let scheme_idx = selected_scheme_idx.get();
            let color_scheme = if scheme_idx == 0 {
                None
            } else {
                color_scheme_preset_names()
                    .get(scheme_idx - 1)
                    .map(|s| (*s).to_string())
            };

            let profile = VpsProfile {
                id: profile_id,
                name: name_entry.text().trim().to_string(),
                host: host_entry.text().trim().to_string(),
                port: port_spin.value_as_int().clamp(1, 65535) as u16,
                username: user_entry.text().trim().to_string(),
                auth_method,
                private_key_path: opt_trimmed(key_entry.text().to_string()),
                ssh_config_alias: opt_trimmed(alias_entry.text().to_string()),
                startup_directory: opt_trimmed(startup_dir_entry.text().to_string()),
                color_scheme,
                accent_color: opt_trimmed(accent_entry.text().to_string()),
                icon_name: base_profile.icon_name.clone(),
                last_connected,
                preferences: WorkspacePreferences {
                    font: opt_trimmed(font_override_entry.text().to_string()),
                    scrollback_lines,
                    keepalive_interval_secs,
                },
            };

            if let Err(err) = profile.validate() {
                error_label.set_label(&err);
                error_label.set_visible(true);
                return;
            }

            let pw = password_entry.text().to_string();
            if !pw.is_empty() {
                let _ = credentials::store_secret(
                    profile.id,
                    &profile.name,
                    SecretKind::SshPassword,
                    &pw,
                );
            }
            let pp = passphrase_entry.text().to_string();
            if !pp.is_empty() {
                let _ = credentials::store_secret(
                    profile.id,
                    &profile.name,
                    SecretKind::PrivateKeyPassphrase,
                    &pp,
                );
            }

            dialog.close();
            on_save(profile);
        }
    ));

    dialog.present();
    name_entry_focus.grab_focus();
}

fn labeled_row(label: &str, widget: &impl IsA<gtk4::Widget>) -> Box {
    let row = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let lbl = Label::builder()
        .label(label)
        .width_chars(18)
        .xalign(0.0)
        .build();
    row.append(&lbl);
    row.append(widget);
    row
}
