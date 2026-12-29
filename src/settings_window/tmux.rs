use std::{cell::RefCell, rc::Rc};

use libadwaita::{prelude::*, EntryRow, PreferencesGroup, PreferencesPage, SpinRow, SwitchRow};

use crate::{
    application::IvyApplication,
    config::{ExitBehavior, GlobalConfig},
};

use super::{create_action_row, create_segmented_buttons};

pub fn create_workspace_ssh_page(
    app: &IvyApplication,
    config: &Rc<RefCell<GlobalConfig>>,
) -> PreferencesPage {
    let page = PreferencesPage::builder()
        .title("Connection & Workspace")
        .icon_name("network-server-symbolic")
        .build();

    page.add(&create_ssh_group(app, config));
    page.add(&create_workspace_group(app, config));

    page
}

fn create_ssh_group(app: &IvyApplication, config: &Rc<RefCell<GlobalConfig>>) -> PreferencesGroup {
    let borrowed = config.borrow();
    let keepalive = borrowed.ssh.keepalive_interval_secs;
    let timeout = borrowed.ssh.connect_timeout_secs;
    let auto_reconnect = borrowed.ssh.auto_reconnect;
    let max_backoff = borrowed.ssh.max_reconnect_backoff_secs;
    drop(borrowed);

    let keepalive_row = SpinRow::with_range(0.0, 300.0, 5.0);
    keepalive_row.set_title("SSH keepalive interval (seconds)");
    keepalive_row.set_value(keepalive as f64);
    let cfg_ka = config.clone();
    keepalive_row.connect_value_notify(glib::clone!(
        #[weak]
        app,
        move |spin| {
            let updated = {
                let mut guard = cfg_ka.borrow_mut();
                guard.ssh.keepalive_interval_secs = spin.value().round().max(0.0) as u32;
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let timeout_row = SpinRow::with_range(3.0, 120.0, 1.0);
    timeout_row.set_title("Connection timeout (seconds)");
    timeout_row.set_value(timeout as f64);
    let cfg_to = config.clone();
    timeout_row.connect_value_notify(glib::clone!(
        #[weak]
        app,
        move |spin| {
            let updated = {
                let mut guard = cfg_to.borrow_mut();
                guard.ssh.connect_timeout_secs = spin.value().round().max(3.0) as u32;
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let reconnect_row = SwitchRow::builder()
        .title("Automatically reconnect on drop")
        .active(auto_reconnect)
        .build();
    let cfg_re = config.clone();
    reconnect_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_re.borrow_mut();
                guard.ssh.auto_reconnect = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let backoff_row = SpinRow::with_range(5.0, 300.0, 5.0);
    backoff_row.set_title("Maximum reconnect backoff (seconds)");
    backoff_row.set_value(max_backoff as f64);
    let cfg_bo = config.clone();
    backoff_row.connect_value_notify(glib::clone!(
        #[weak]
        app,
        move |spin| {
            let updated = {
                let mut guard = cfg_bo.borrow_mut();
                guard.ssh.max_reconnect_backoff_secs = spin.value().round().max(5.0) as u32;
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let group = PreferencesGroup::builder()
        .title("SSH and Reconnection")
        .build();
    group.add(&keepalive_row);
    group.add(&timeout_row);
    group.add(&reconnect_row);
    group.add(&backoff_row);
    group
}

fn create_workspace_group(
    app: &IvyApplication,
    config: &Rc<RefCell<GlobalConfig>>,
) -> PreferencesGroup {
    let borrowed = config.borrow();
    let exit_behavior = borrowed.workspace.exit_behavior;
    let confirm_close = borrowed.workspace.confirm_close_tab;
    let restore_geom = borrowed.workspace.restore_window_geometry;
    let inherit_cwd = borrowed.workspace.inherit_remote_cwd;
    let default_dir = borrowed.workspace.default_startup_directory.clone();
    drop(borrowed);

    let cfg_exit = config.clone();
    let (exit_box, _) = create_segmented_buttons(
        &[
            ("Save and Exit", ExitBehavior::SaveAndExit),
            ("Ask on Close", ExitBehavior::AskOnClose),
        ],
        exit_behavior,
        glib::clone!(
            #[weak]
            app,
            move |mode| {
                let updated = {
                    let mut guard = cfg_exit.borrow_mut();
                    guard.workspace.exit_behavior = mode;
                    guard.clone()
                };
                app.apply_global_config(updated);
            }
        ),
    );

    let confirm_row = SwitchRow::builder()
        .title("Confirm before closing remote tabs")
        .active(confirm_close)
        .build();
    let cfg_confirm = config.clone();
    confirm_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_confirm.borrow_mut();
                guard.workspace.confirm_close_tab = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let geom_row = SwitchRow::builder()
        .title("Restore saved window dimensions")
        .active(restore_geom)
        .build();
    let cfg_geom = config.clone();
    geom_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_geom.borrow_mut();
                guard.workspace.restore_window_geometry = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let cwd_row = SwitchRow::builder()
        .title("New tabs inherit active remote directory")
        .active(inherit_cwd)
        .build();
    let cfg_cwd = config.clone();
    cwd_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_cwd.borrow_mut();
                guard.workspace.inherit_remote_cwd = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let startup_row = EntryRow::builder()
        .title("Default startup directory")
        .text(&default_dir)
        .build();
    let cfg_dir = config.clone();
    startup_row.connect_changed(glib::clone!(
        #[weak]
        app,
        move |entry| {
            let updated = {
                let mut guard = cfg_dir.borrow_mut();
                guard.workspace.default_startup_directory = entry.text().trim().to_string();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let group = PreferencesGroup::builder()
        .title("Workspace Lifecycle")
        .build();
    create_action_row(
        &group,
        "Window close behavior",
        Some("Save and Exit detaches tmux while keeping remote processes running"),
        exit_box,
    );
    group.add(&confirm_row);
    group.add(&geom_row);
    group.add(&cwd_row);
    group.add(&startup_row);
    group
}
