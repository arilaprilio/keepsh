pub mod application;
pub mod config;
pub mod credentials;
pub mod debug;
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
    debug::init();

    // Work around WSLg Wayland pointer freeze and Mesa EGL/Zink probe failures unless overridden.
    let mut wsl_overrides = Vec::new();
    if std::env::var_os("WSL_DISTRO_NAME").is_some() {
        if std::env::var_os("GDK_BACKEND").is_none() && std::env::var_os("DISPLAY").is_some() {
            std::env::set_var("GDK_BACKEND", "x11");
            wsl_overrides.push("GDK_BACKEND=x11");
        }
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
            wsl_overrides.push("GSK_RENDERER=cairo");
        }
    }

    debug::log_startup_diagnostics(&wsl_overrides);

    let application = IvyApplication::new();

    application.connect_startup(|app| {
        log::debug!("GTK application startup signal received");
        debug::log_toolkit_diagnostics();
        app.init_css_provider();
        app.init_keybindings();
    });

    application.connect_activate(|app| {
        log::debug!(
            "GTK application activate signal received (profiles={})",
            app.profile_count()
        );
        app.show_vps_manager();
    });

    application.run()
}
