mod config;
mod imp;

use glib::Object;
use gtk4::gdk::Display;
use gtk4::CssProvider;
use libadwaita::subclass::prelude::*;
use libadwaita::{gio, glib, prelude::*, ColorScheme, PreferencesWindow, StyleManager};
use log::{debug, warn};
use uuid::Uuid;

use crate::config::{AppearanceMode, APPLICATION_ID};
use crate::settings_window::spawn_preferences_window;
use crate::ssh::ConnectionState;
use crate::tmux_widgets::IvyTmuxWindow;
use crate::vps_manager::VpsManagerWindow;

static BASE_CSS: &str = include_str!("style.css");

glib::wrapper! {
    pub struct IvyApplication(ObjectSubclass<imp::IvyApplicationPriv>)
        @extends libadwaita::Application, gtk4::Application, gio::Application,
        @implements gio::ActionGroup, gio::ActionMap;
}

impl Default for IvyApplication {
    fn default() -> Self {
        Self::new()
    }
}

impl IvyApplication {
    pub fn new() -> Self {
        let app: IvyApplication = Object::builder().build();
        app.set_application_id(Some(APPLICATION_ID));
        app
    }

    pub fn init_css_provider(&self) {
        let css_provider = CssProvider::new();
        css_provider.connect_parsing_error(|_, section, error| {
            warn!(
                "GTK CSS parsing error at {}:{} ({})",
                section.start_location().lines() + 1,
                section.start_location().line_chars() + 1,
                error
            );
        });
        self.parse_css(&css_provider);

        if let Some(display) = Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            debug!(
                "CSS provider attached to display '{}' (backend={:?})",
                display.name(),
                display.backend()
            );
        } else {
            warn!("No default GDK display found while initializing CSS provider");
        }

        self.imp().css_provider.replace(Some(css_provider));
        self.apply_appearance_mode();
        debug!("CSS provider initialized");
    }

    pub fn init_keybindings(&self) {
        let imp = self.imp();
        let mut config = imp.config.borrow_mut();
        let parsed_keybindings = config.keybindings.init();
        imp.keybindings.replace(parsed_keybindings);
    }

    pub fn apply_appearance_mode(&self) {
        let mode = self.imp().config.borrow().workspace.appearance;
        let scheme = match mode {
            AppearanceMode::System => ColorScheme::Default,
            AppearanceMode::Dark => ColorScheme::ForceDark,
            AppearanceMode::Light => ColorScheme::ForceLight,
        };
        StyleManager::default().set_color_scheme(scheme);
    }

    pub fn show_vps_manager(&self) {
        for window in self.windows() {
            if let Ok(manager) = window.downcast::<VpsManagerWindow>() {
                manager.refresh_list();
                manager.present();
                return;
            }
        }
        let manager = VpsManagerWindow::new(self);
        manager.present();
    }

    pub fn refresh_vps_manager(&self) {
        for window in self.windows() {
            if let Ok(manager) = window.downcast::<VpsManagerWindow>() {
                manager.refresh_list();
            }
        }
    }

    pub fn workspace_windows_for_profile(&self, profile_id: Uuid) -> Vec<IvyTmuxWindow> {
        self.windows()
            .into_iter()
            .filter_map(|w| w.downcast::<IvyTmuxWindow>().ok())
            .filter(|w| w.profile_id() == profile_id)
            .collect()
    }

    pub fn live_workspace_state(&self, profile_id: Uuid) -> Option<ConnectionState> {
        self.workspace_windows_for_profile(profile_id)
            .into_iter()
            .map(|w| w.connection_state())
            .next()
    }

    pub fn live_workspace_tab_count(&self, profile_id: Uuid) -> Option<u32> {
        self.workspace_windows_for_profile(profile_id)
            .into_iter()
            .find(|w| w.connection_state() == ConnectionState::Connected)
            .map(|w| w.tab_count())
    }

    pub fn open_vps_workspace(&self, profile_id: Uuid, force_new_window: bool) {
        if !force_new_window {
            if let Some(existing) = self
                .workspace_windows_for_profile(profile_id)
                .into_iter()
                .next()
            {
                existing.present();
                return;
            }
        }

        let Some(profile) = self.get_vps_profile(profile_id) else {
            return;
        };
        let window = IvyTmuxWindow::new(self, profile);
        window.present();
        self.refresh_vps_manager();
    }

    pub fn close_workspace_windows_for_profile(&self, profile_id: Uuid) {
        for window in self.workspace_windows_for_profile(profile_id) {
            window.close_immediately_without_prompt();
        }
    }

    fn reload_css(&self) {
        if let Some(css_provider) = self.imp().css_provider.borrow().clone() {
            self.parse_css(&css_provider);
        }
        self.refresh_terminals();
    }

    pub fn show_settings(&self) {
        for window in self.windows() {
            if let Ok(window) = window.downcast::<PreferencesWindow>() {
                window.present();
                return;
            }
        }

        let config = self.imp().config.borrow().clone();
        spawn_preferences_window(self, config);
    }

    fn refresh_terminals(&self) {
        for window in self.windows() {
            if let Ok(window) = window.downcast::<IvyTmuxWindow>() {
                let profile = window.profile();
                let cfg = self.get_terminal_config_for_profile(&profile);
                window.update_terminal_config(&cfg);
            }
        }
    }

    #[inline]
    fn parse_css(&self, css_provider: &CssProvider) {
        let config = self.imp().config.borrow();
        let background_hex = config.terminal.background.to_hex();
        let tmux_window_hex = config.tmux.window_color.to_hex();
        let split_handle_hex = config.terminal.split_handle_color.to_hex();

        let css = BASE_CSS
            .replace("#3A3A3A", &split_handle_hex)
            .replace("#000000", &background_hex)
            .replace("#1E1E1E", &tmux_window_hex);

        css_provider.load_from_data(&css);
    }
}
