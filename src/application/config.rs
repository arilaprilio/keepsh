use glib::subclass::types::ObjectSubclassIsExt;
use gtk4::gdk::Event;
use libadwaita::prelude::*;
use uuid::Uuid;

use crate::{
    config::{
        apply_color_scheme_preset, GlobalConfig, IvyFont, SshPreferences, TerminalConfig,
        WorkspaceDefaults,
    },
    credentials,
    keyboard::{check_keybinding_match, Keybinding, KeyboardAction},
    profiles::{ProfileSort, VpsProfile, WorkspaceMetadata},
};

use super::IvyApplication;

impl IvyApplication {
    pub fn get_terminal_config(&self) -> TerminalConfig {
        self.imp().config.borrow().terminal.clone()
    }

    pub fn get_terminal_config_for_profile(&self, profile: &VpsProfile) -> TerminalConfig {
        let mut cfg = self.get_terminal_config();
        if let Some(scheme) = &profile.color_scheme {
            apply_color_scheme_preset(&mut cfg, scheme);
        }
        if let Some(font) = &profile.preferences.font {
            if !font.trim().is_empty() {
                cfg.font = IvyFont::new(font);
            }
        }
        if let Some(scrollback) = profile.preferences.scrollback_lines {
            cfg.scrollback_lines = scrollback;
        }
        cfg
    }

    pub fn get_ssh_preferences(&self) -> SshPreferences {
        self.imp().config.borrow().ssh.clone()
    }

    pub fn get_workspace_defaults(&self) -> WorkspaceDefaults {
        self.imp().config.borrow().workspace.clone()
    }

    pub fn handle_keyboard_event(&self, event: Event) -> Option<KeyboardAction> {
        let keybindings = self.imp().keybindings.borrow();
        check_keybinding_match(&keybindings, event)
    }

    pub fn get_keybindings(&self) -> Vec<Keybinding> {
        self.imp().keybindings.borrow().clone()
    }

    pub fn apply_global_config(&self, mut new: GlobalConfig) {
        let keybindings = self.imp().keybindings.borrow().clone();
        new.keybindings.update(&keybindings);
        new.write_config_to_file();

        self.imp().config.replace(new);

        self.apply_appearance_mode();
        self.reload_css();
        self.refresh_terminals();
    }

    pub fn update_keybindings(&self, keybindings: Vec<Keybinding>) {
        let mut config = self.imp().config.borrow().clone();
        config.keybindings.update(&keybindings);
        config.write_config_to_file();

        let imp = self.imp();
        imp.keybindings.replace(keybindings);
        imp.config.replace(config);
    }

    pub fn update_config(&self, new: GlobalConfig, keybindings: Vec<Keybinding>) {
        new.write_config_to_file();

        let imp = self.imp();
        imp.keybindings.replace(keybindings);
        imp.config.replace(new);

        self.apply_appearance_mode();
        self.reload_css();
        self.refresh_terminals();
    }

    pub fn profile_count(&self) -> usize {
        self.imp().profiles.borrow().all().len()
    }

    pub fn list_vps_profiles(&self, query: &str, sort: ProfileSort) -> Vec<VpsProfile> {
        self.imp().profiles.borrow().list(query, sort)
    }

    pub fn get_vps_profile(&self, id: Uuid) -> Option<VpsProfile> {
        self.imp().profiles.borrow().get(id)
    }

    pub fn add_vps_profile(&self, profile: VpsProfile) -> Result<(), String> {
        self.imp().profiles.borrow_mut().add(profile)
    }

    pub fn update_vps_profile(&self, profile: VpsProfile) -> Result<(), String> {
        let id = profile.id;
        let updated_name = profile.name.clone();
        self.imp().profiles.borrow_mut().update(profile.clone())?;
        for window in self.workspace_windows_for_profile(id) {
            window.refresh_profile(&profile);
            window.set_title(Some(&format!("{} - Terminal", updated_name)));
        }
        Ok(())
    }

    pub fn duplicate_vps_profile(&self, id: Uuid) -> Result<VpsProfile, String> {
        self.imp().profiles.borrow_mut().duplicate(id)
    }

    pub fn remove_vps_profile(&self, id: Uuid) -> Result<bool, String> {
        credentials::clear_all_for_profile(id);
        self.imp().profiles.borrow_mut().remove(id)
    }

    pub fn touch_profile_connected(&self, id: Uuid) {
        self.imp().profiles.borrow_mut().touch_last_connected(id);
    }

    pub fn workspace_metadata(&self, id: Uuid) -> WorkspaceMetadata {
        self.imp().profiles.borrow().workspace_metadata(id)
    }

    pub fn update_workspace_metadata(&self, id: Uuid, metadata: WorkspaceMetadata) {
        self.imp()
            .profiles
            .borrow_mut()
            .update_workspace_metadata(id, metadata);
    }
}
