use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gtk4::{ListBox, SearchBar, SearchEntry, Stack};
use libadwaita::{glib, subclass::prelude::*, ApplicationWindow, Banner};
use uuid::Uuid;

use crate::profiles::ProfileSort;

#[derive(Clone, Debug)]
pub struct ProbedStatus {
    pub live_tab_count: Option<u32>,
    pub os_name: Option<String>,
    pub probing: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct VpsManagerPriv {
    pub list_box: RefCell<Option<ListBox>>,
    pub content_stack: RefCell<Option<Stack>>,
    pub search_bar: RefCell<Option<SearchBar>>,
    pub search_entry: RefCell<Option<SearchEntry>>,
    pub banner: RefCell<Option<Banner>>,
    pub search_query: RefCell<String>,
    pub sort_mode: Cell<ProfileSort>,
    pub probed: RefCell<HashMap<Uuid, ProbedStatus>>,
}

#[glib::object_subclass]
impl ObjectSubclass for VpsManagerPriv {
    const NAME: &'static str = "KeepshManagerWindow";
    type Type = super::VpsManagerWindow;
    type ParentType = ApplicationWindow;
}

impl ObjectImpl for VpsManagerPriv {
    fn dispose(&self) {
        self.list_box.take();
        self.content_stack.take();
        self.search_bar.take();
        self.search_entry.take();
        self.banner.take();
        self.probed.borrow_mut().clear();
    }
}

impl WidgetImpl for VpsManagerPriv {}
impl WindowImpl for VpsManagerPriv {}
impl ApplicationWindowImpl for VpsManagerPriv {}
impl AdwApplicationWindowImpl for VpsManagerPriv {}
