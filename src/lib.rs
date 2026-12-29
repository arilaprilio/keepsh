pub mod application;
pub mod config;
pub mod credentials;
pub mod helpers;
pub mod keyboard;
pub mod modals;
pub mod profiles;
pub mod settings_window;
pub mod ssh;
pub mod tmux_api;
pub mod tmux_widgets;
pub mod vps_manager;

use application::IvyApplication;
use libadwaita::glib;
use libadwaita::prelude::*;

pub fn run() -> glib::ExitCode {
    env_logger::init();

    // Work around WSLg Wayland pointer freeze and Mesa EGL/Zink probe failures unless overridden.
    if std::env::var_os("WSL_DISTRO_NAME").is_some() {
        if std::env::var_os("GDK_BACKEND").is_none() && std::env::var_os("DISPLAY").is_some() {
            std::env::set_var("GDK_BACKEND", "x11");
        }
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
    }

    let application = IvyApplication::new();

    application.connect_startup(|app| {
        app.init_css_provider();
        app.init_keybindings();
    });

    application.connect_activate(|app| {
        app.show_vps_manager();
    });

    application.run()
}
