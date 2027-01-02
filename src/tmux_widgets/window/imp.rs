use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glib::Propagation;
use gtk4::{
    Box as GtkBox, Button, Label, Popover, SearchBar, SearchEntry, Spinner, Stack, ToggleButton,
};
use libadwaita::subclass::prelude::*;
use libadwaita::{glib, prelude::*, ApplicationWindow, Banner, StatusPage, TabView};

use crate::application::IvyApplication;
use crate::config::ExitBehavior;
use crate::helpers::SortedVec;
use crate::modals::spawn_exit_workspace_dialog;
use crate::profiles::VpsProfile;
use crate::ssh::ConnectionState;
use crate::tmux_api::TmuxAPI;
use crate::tmux_widgets::terminal::TmuxTerminal;
use crate::tmux_widgets::toplevel::TmuxTopLevel;

use super::tmux::TmuxInitState;

#[derive(Default)]
pub struct IvyWindowPriv {
    pub profile: RefCell<Option<VpsProfile>>,
    pub tmux: RefCell<Option<Rc<TmuxAPI>>>,
    pub tab_view: RefCell<Option<TabView>>,
    pub content_stack: RefCell<Option<Stack>>,
    pub status_page: RefCell<Option<StatusPage>>,
    pub status_dot: RefCell<Option<Label>>,
    pub status_label: RefCell<Option<Label>>,
    pub vps_name_label: RefCell<Option<Label>>,
    pub vps_endpoint_label: RefCell<Option<Label>>,
    pub tab_count_label: RefCell<Option<Label>>,
    pub prev_tab_btn: RefCell<Option<Button>>,
    pub next_tab_btn: RefCell<Option<Button>>,
    pub new_tab_btn: RefCell<Option<Button>>,
    pub new_tab_spinner: RefCell<Option<Spinner>>,
    pub tab_switcher_popover: RefCell<Option<Popover>>,
    pub tab_switcher_list: RefCell<Option<GtkBox>>,
    pub tab_switcher_search: RefCell<Option<SearchEntry>>,
    pub banner: RefCell<Option<Banner>>,
    pub reboot_banner: RefCell<Option<Banner>>,
    pub search_bar: RefCell<Option<SearchBar>>,
    pub search_entry: RefCell<Option<SearchEntry>>,
    pub search_case_btn: RefCell<Option<ToggleButton>>,
    pub search_regex_btn: RefCell<Option<ToggleButton>>,
    pub tabs: RefCell<Vec<TmuxTopLevel>>,
    pub terminals: RefCell<SortedVec<TmuxTerminal>>,
    pub char_size: Cell<(i32, i32)>,
    pub focused_tab: Cell<u32>,
    pub session: RefCell<Option<(u32, String)>>,
    pub init_layout_finished: Cell<TmuxInitState>,
    pub connection_state: Cell<ConnectionState>,
    pub reconnect_attempt: Cell<u32>,
    pub reconnect_generation: Cell<u64>,
    pub detaching: Cell<bool>,
    pub allow_immediate_close: Cell<bool>,
    pub closing_from_tmux: Cell<bool>,
    pub initial_layout_requested: Cell<bool>,
    pub sync_in_flight: Cell<bool>,
    pub pending_new_tab: Cell<bool>,
    pub pending_new_tab_gen: Cell<u64>,
    pub layout_sync_gen: Cell<u64>,
    pub pending_restore_tab_names: RefCell<Vec<String>>,
    pub transient_password: RefCell<Option<String>>,
    pub transient_passphrase: RefCell<Option<String>>,
    pub font_scale_delta: Cell<f64>,
    pub is_fullscreen: Cell<bool>,
}

#[glib::object_subclass]
impl ObjectSubclass for IvyWindowPriv {
    const NAME: &'static str = "KeepshWorkspaceWindow";
    type Type = super::IvyTmuxWindow;
    type ParentType = ApplicationWindow;
}

impl ObjectImpl for IvyWindowPriv {
    fn dispose(&self) {
        self.tmux.take();
        self.tabs.borrow_mut().clear();
        self.terminals.borrow_mut().clear();
        self.tab_view.take();
        self.content_stack.take();
        self.status_page.take();
        self.status_dot.take();
        self.status_label.take();
        self.vps_name_label.take();
        self.vps_endpoint_label.take();
        self.tab_count_label.take();
        self.prev_tab_btn.take();
        self.next_tab_btn.take();
        self.new_tab_btn.take();
        self.new_tab_spinner.take();
        self.tab_switcher_popover.take();
        self.tab_switcher_list.take();
        self.tab_switcher_search.take();
        self.banner.take();
        self.reboot_banner.take();
        self.search_bar.take();
        self.search_entry.take();
        self.search_case_btn.take();
        self.search_regex_btn.take();
        self.transient_password.take();
        self.transient_passphrase.take();
    }
}

impl WidgetImpl for IvyWindowPriv {}

impl WindowImpl for IvyWindowPriv {
    fn close_request(&self) -> Propagation {
        let obj = self.obj();
        if !self.allow_immediate_close.get() {
            if let Some(app) = obj
                .application()
                .and_then(|a| a.downcast::<IvyApplication>().ok())
            {
                if app.get_workspace_defaults().exit_behavior == ExitBehavior::AskOnClose {
                    let vps_name = self
                        .profile
                        .borrow()
                        .as_ref()
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "VPS".to_string());
                    spawn_exit_workspace_dialog(
                        obj.upcast_ref(),
                        &vps_name,
                        glib::clone!(
                            #[weak]
                            obj,
                            move || obj.save_and_exit()
                        ),
                        glib::clone!(
                            #[weak]
                            obj,
                            move || obj.terminate_workspace_and_close()
                        ),
                    );
                    return Propagation::Stop;
                }
            }
        }

        // Default Save & Exit: preserve remote tmux session and detach cleanly.
        obj.persist_workspace_metadata(true);
        self.detaching.set(true);
        self.reconnect_generation
            .set(self.reconnect_generation.get().wrapping_add(1));
        if let Some(tmux) = self.tmux.take() {
            tmux.graceful_detach();
        }
        self.terminals.borrow_mut().clear();
        self.tabs.borrow_mut().clear();

        if let Some(tab_view) = self.tab_view.take() {
            self.closing_from_tmux.set(true);
            while tab_view.n_pages() > 0 {
                let page = tab_view.nth_page(0);
                tab_view.close_page(&page);
            }
            self.closing_from_tmux.set(false);
        }

        if let Some(app) = obj
            .application()
            .and_then(|a| a.downcast::<IvyApplication>().ok())
        {
            glib::idle_add_local_once(move || app.refresh_vps_manager());
        }

        Propagation::Proceed
    }
}

impl ApplicationWindowImpl for IvyWindowPriv {}
impl AdwApplicationWindowImpl for IvyWindowPriv {}
