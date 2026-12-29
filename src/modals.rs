use std::rc::Rc;

use glib::Propagation;
use gtk4::{
    gdk::Key, Align, Box, Button, CheckButton, Entry, EventControllerKey, Label, Orientation,
    PasswordEntry,
};
use libadwaita::{prelude::*, ApplicationWindow, HeaderBar, Window};

use crate::ssh::HostKeyDetails;

fn attach_escape_to_close(dialog: &Window) {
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
}

pub fn spawn_rename_modal<F>(parent: &ApplicationWindow, old_name: &str, on_rename: F)
where
    F: Fn(String) + 'static,
{
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title("Rename Tab")
        .default_width(360)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let prompt = Label::builder()
        .label("New tab name")
        .halign(Align::Start)
        .build();
    let name_input = Entry::builder()
        .text(old_name)
        .placeholder_text("Tab title")
        .activates_default(true)
        .build();

    let actions = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel_btn = Button::builder()
        .label("Cancel")
        .css_classes(["action_btn"])
        .build();
    let rename_btn = Button::builder()
        .label("Rename")
        .css_classes(["suggested-action"])
        .build();
    actions.append(&cancel_btn);
    actions.append(&rename_btn);

    content.append(&prompt);
    content.append(&name_input);
    content.append(&actions);

    let window_box = Box::new(Orientation::Vertical, 0);
    window_box.append(&header_bar);
    window_box.append(&content);
    dialog.set_content(Some(&window_box));
    dialog.set_default_widget(Some(&rename_btn));

    let on_rename = Rc::new(on_rename);
    cancel_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| dialog.close()
    ));

    let submit = glib::clone!(
        #[weak]
        dialog,
        #[weak]
        name_input,
        move || {
            let new_name = name_input.text().trim().to_string();
            if !new_name.is_empty() {
                on_rename(new_name);
            }
            dialog.close();
        }
    );

    let submit_btn = submit.clone();
    rename_btn.connect_clicked(move |_| submit_btn());
    name_input.connect_activate(move |_| submit());

    dialog.present();
    name_input.grab_focus();
    name_input.select_region(0, -1);
}

pub fn spawn_host_key_unknown_dialog<F, C>(
    parent: &ApplicationWindow,
    details: &HostKeyDetails,
    on_trust: F,
    on_cancel: C,
) where
    F: Fn(String) + 'static,
    C: Fn() + 'static,
{
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title("Verify SSH Host Key")
        .default_width(480)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    let heading = Label::builder()
        .label("First connection to this server")
        .halign(Align::Start)
        .css_classes(["title-3"])
        .build();
    let msg = Label::builder()
        .label(format!(
            "The authenticity of host '{}:{}' cannot be verified yet. Confirm the fingerprint below before trusting it and adding it to ~/.ssh/known_hosts.",
            details.host, details.port
        ))
        .wrap(true)
        .xalign(0.0)
        .build();

    let fp_label = Label::builder()
        .label(format!(
            "Key type: {}\nFingerprint: {}",
            details.key_type, details.fingerprint_sha256
        ))
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace", "card", "host_key_box"])
        .build();

    let buttons = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel_btn = Button::builder()
        .label("Cancel")
        .css_classes(["action_btn"])
        .build();
    let trust_btn = Button::builder()
        .label("Trust and Connect")
        .css_classes(["suggested-action"])
        .build();
    buttons.append(&cancel_btn);
    buttons.append(&trust_btn);

    content.append(&heading);
    content.append(&msg);
    content.append(&fp_label);
    content.append(&buttons);

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header_bar);
    root.append(&content);
    dialog.set_content(Some(&root));

    let handled = Rc::new(std::cell::Cell::new(false));
    let fp = details.fingerprint_sha256.clone();

    let handled_trust = handled.clone();
    trust_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            handled_trust.set(true);
            dialog.close();
            on_trust(fp.clone());
        }
    ));

    let on_cancel = Rc::new(on_cancel);
    let cancel_cb = on_cancel.clone();
    let handled_cancel = handled.clone();
    cancel_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            handled_cancel.set(true);
            dialog.close();
            cancel_cb();
        }
    ));

    dialog.connect_close_request(move |_| {
        if !handled.get() {
            handled.set(true);
            on_cancel();
        }
        Propagation::Proceed
    });

    dialog.present();
}

pub fn spawn_host_key_mismatch_dialog(parent: &ApplicationWindow, details: &HostKeyDetails) {
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title("SSH Host Key Changed")
        .default_width(500)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    let heading = Label::builder()
        .label("Remote host identification has changed")
        .halign(Align::Start)
        .css_classes(["title-3", "error"])
        .build();
    let body = Label::builder()
        .label(format!(
            "Connection to '{}:{}' was aborted because the server's SSH host key does not match ~/.ssh/known_hosts.\n\nThis could indicate a man-in-the-middle attack or a reinstalled server. Verify the server key out-of-band before updating ~/.ssh/known_hosts manually (for example with: ssh-keygen -R {}).",
            details.host,
            details.port,
            details.known_hosts_entry_host()
        ))
        .wrap(true)
        .xalign(0.0)
        .build();
    let fp_label = Label::builder()
        .label(format!(
            "Presented key ({}):\n{}",
            details.key_type, details.fingerprint_sha256
        ))
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace", "card", "host_key_box"])
        .build();

    let close_btn = Button::builder()
        .label("Close")
        .halign(Align::End)
        .css_classes(["suggested-action"])
        .build();
    close_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| dialog.close()
    ));

    content.append(&heading);
    content.append(&body);
    content.append(&fp_label);
    content.append(&close_btn);

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header_bar);
    root.append(&content);
    dialog.set_content(Some(&root));
    dialog.present();
}

pub fn spawn_auth_prompt_dialog<F, C>(
    parent: &ApplicationWindow,
    title: &str,
    message: &str,
    is_passphrase: bool,
    on_submit: F,
    on_cancel: C,
) where
    F: Fn(String, bool) + 'static,
    C: Fn() + 'static,
{
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title(title)
        .default_width(400)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let msg_label = Label::builder()
        .label(message)
        .wrap(true)
        .xalign(0.0)
        .build();
    let secret_entry = PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text(if is_passphrase {
            "Private key passphrase"
        } else {
            "SSH password"
        })
        .build();
    let remember_check = CheckButton::builder()
        .label("Save securely on this machine")
        .active(true)
        .build();

    let actions = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel_btn = Button::builder()
        .label("Cancel")
        .css_classes(["action_btn"])
        .build();
    let connect_btn = Button::builder()
        .label("Authenticate")
        .css_classes(["suggested-action"])
        .build();
    actions.append(&cancel_btn);
    actions.append(&connect_btn);

    content.append(&msg_label);
    content.append(&secret_entry);
    content.append(&remember_check);
    content.append(&actions);

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header_bar);
    root.append(&content);
    dialog.set_content(Some(&root));

    let handled = Rc::new(std::cell::Cell::new(false));
    let on_submit = Rc::new(on_submit);
    let on_cancel = Rc::new(on_cancel);

    let submit = {
        let handled = handled.clone();
        let on_submit = on_submit.clone();
        glib::clone!(
            #[weak]
            dialog,
            #[weak]
            secret_entry,
            #[weak]
            remember_check,
            move || {
                let value = secret_entry.text().to_string();
                if value.is_empty() {
                    return;
                }
                let save = remember_check.is_active();
                handled.set(true);
                dialog.close();
                on_submit(value, save);
            }
        )
    };

    let submit_btn = submit.clone();
    connect_btn.connect_clicked(move |_| submit_btn());
    secret_entry.connect_activate(move |_| submit());

    let cancel_handled = handled.clone();
    let cancel_cb = on_cancel.clone();
    cancel_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            cancel_handled.set(true);
            dialog.close();
            cancel_cb();
        }
    ));

    dialog.connect_close_request(move |_| {
        if !handled.get() {
            handled.set(true);
            on_cancel();
        }
        Propagation::Proceed
    });

    dialog.present();
    secret_entry.grab_focus();
}

pub fn spawn_tmux_missing_dialog(
    parent: &ApplicationWindow,
    distro_name: &str,
    install_command: &str,
) {
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title("tmux Required on Remote Server")
        .default_width(480)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    let heading = Label::builder()
        .label("tmux is not installed on this VPS")
        .halign(Align::Start)
        .css_classes(["title-3"])
        .build();
    let desc = Label::builder()
        .label(format!(
            "Keepsh uses tmux on the remote server ({}) to keep tabs and running processes alive across disconnects and restarts. Packages are never installed automatically without your action.\n\nRun the command below on the server, then click Reconnect:",
            distro_name
        ))
        .wrap(true)
        .xalign(0.0)
        .build();

    let cmd_label = Label::builder()
        .label(install_command)
        .selectable(true)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["monospace", "card", "host_key_box"])
        .build();

    let actions = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let copy_btn = Button::builder()
        .label("Copy Command")
        .css_classes(["action_btn"])
        .build();
    let close_btn = Button::builder()
        .label("Close")
        .css_classes(["suggested-action"])
        .build();
    actions.append(&copy_btn);
    actions.append(&close_btn);

    let cmd_text = install_command.to_string();
    copy_btn.connect_clicked(move |btn| {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.clipboard().set_text(&cmd_text);
            btn.set_label("Copied");
        }
    });
    close_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| dialog.close()
    ));

    content.append(&heading);
    content.append(&desc);
    content.append(&cmd_label);
    content.append(&actions);

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header_bar);
    root.append(&content);
    dialog.set_content(Some(&root));
    dialog.present();
}

pub fn spawn_exit_workspace_dialog<FSave, FTerm>(
    parent: &ApplicationWindow,
    vps_name: &str,
    on_save_and_exit: FSave,
    on_terminate: FTerm,
) where
    FSave: Fn() + 'static,
    FTerm: Fn() + 'static,
{
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title("Close VPS Workspace")
        .default_width(440)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    let heading = Label::builder()
        .label(format!("Close '{}'?", vps_name))
        .halign(Align::Start)
        .css_classes(["title-3"])
        .build();
    let body = Label::builder()
        .label("Save and Exit detaches this window while keeping all remote tabs and running processes alive on the server.\n\nTerminate Workspace permanently kills this server's managed tmux session without affecting unrelated personal tmux sessions.")
        .wrap(true)
        .xalign(0.0)
        .build();

    let actions = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel_btn = Button::builder()
        .label("Cancel")
        .css_classes(["action_btn"])
        .build();
    let terminate_btn = Button::builder()
        .label("Terminate Workspace")
        .css_classes(["destructive-action"])
        .build();
    let save_btn = Button::builder()
        .label("Save and Exit")
        .css_classes(["suggested-action"])
        .build();

    actions.append(&cancel_btn);
    actions.append(&terminate_btn);
    actions.append(&save_btn);

    content.append(&heading);
    content.append(&body);
    content.append(&actions);

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header_bar);
    root.append(&content);
    dialog.set_content(Some(&root));
    dialog.set_default_widget(Some(&save_btn));

    cancel_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| dialog.close()
    ));
    save_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
            on_save_and_exit();
        }
    ));
    terminate_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
            on_terminate();
        }
    ));

    dialog.present();
}

pub fn spawn_confirm_dialog<F>(
    parent: &ApplicationWindow,
    title: &str,
    heading_text: &str,
    body_text: &str,
    confirm_label: &str,
    destructive: bool,
    on_confirm: F,
) where
    F: Fn() + 'static,
{
    let Some(app) = parent.application() else {
        return;
    };

    let dialog = Window::builder()
        .application(&app)
        .title(title)
        .default_width(420)
        .modal(true)
        .transient_for(parent)
        .build();
    attach_escape_to_close(&dialog);

    let header_bar = HeaderBar::new();
    let content = Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    let heading = Label::builder()
        .label(heading_text)
        .halign(Align::Start)
        .css_classes(["title-3"])
        .build();
    let body = Label::builder()
        .label(body_text)
        .wrap(true)
        .xalign(0.0)
        .build();

    let actions = Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel_btn = Button::builder()
        .label("Cancel")
        .css_classes(["action_btn"])
        .build();
    let confirm_btn = Button::builder()
        .label(confirm_label)
        .css_classes([if destructive {
            "destructive-action"
        } else {
            "suggested-action"
        }])
        .build();
    actions.append(&cancel_btn);
    actions.append(&confirm_btn);

    content.append(&heading);
    content.append(&body);
    content.append(&actions);

    let root = Box::new(Orientation::Vertical, 0);
    root.append(&header_bar);
    root.append(&content);
    dialog.set_content(Some(&root));

    cancel_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| dialog.close()
    ));
    confirm_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
            on_confirm();
        }
    ));

    dialog.present();
}
