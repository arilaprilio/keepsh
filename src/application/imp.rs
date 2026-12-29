use std::cell::RefCell;

use gtk4::CssProvider;
use libadwaita::glib;
use libadwaita::subclass::prelude::*;

use crate::config::GlobalConfig;
use crate::keyboard::Keybinding;
use crate::profiles::ProfileStore;

#[derive(Default)]
pub struct IvyApplicationPriv {
    pub css_provider: RefCell<Option<CssProvider>>,
    pub config: RefCell<GlobalConfig>,
    pub profiles: RefCell<ProfileStore>,
    pub keybindings: RefCell<Vec<Keybinding>>,
}

#[glib::object_subclass]
impl ObjectSubclass for IvyApplicationPriv {
    const NAME: &'static str = "KeepshApplication";
    type Type = super::IvyApplication;
    type ParentType = libadwaita::Application;
}

impl ObjectImpl for IvyApplicationPriv {
    fn dispose(&self) {
        self.css_provider.take();
        self.keybindings.borrow_mut().clear();
    }
}

impl ApplicationImpl for IvyApplicationPriv {}
impl GtkApplicationImpl for IvyApplicationPriv {}
impl AdwApplicationImpl for IvyApplicationPriv {}
