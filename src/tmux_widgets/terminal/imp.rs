use std::cell::{Cell, RefCell};

use libadwaita::{glib, prelude::*, subclass::prelude::*};
use vte4::Terminal as Vte;

#[derive(Default)]
pub struct TerminalPriv {
    pub vte: RefCell<Option<Vte>>,
    pub id: Cell<u32>,
    initial_output: Cell<bool>,
}

#[glib::object_subclass]
impl ObjectSubclass for TerminalPriv {
    const NAME: &'static str = "KeepshPane";
    type Type = super::TmuxTerminal;
    type ParentType = libadwaita::Bin;
}

impl ObjectImpl for TerminalPriv {
    fn dispose(&self) {
        self.vte.take();
    }
}

impl WidgetImpl for TerminalPriv {
    fn grab_focus(&self) -> bool {
        self.parent_grab_focus();
        if let Some(vte) = self.vte.borrow().as_ref() {
            vte.grab_focus()
        } else {
            false
        }
    }
}

impl BinImpl for TerminalPriv {}

impl TerminalPriv {
    pub fn init_values(&self, id: u32, terminal: &Vte) {
        self.id.replace(id);
        self.vte.borrow_mut().replace(terminal.clone());
    }

    pub fn is_synced(&self) -> bool {
        self.initial_output.get()
    }

    pub fn set_synced(&self) {
        self.initial_output.replace(true);
    }

    pub fn set_unsynced(&self) {
        self.initial_output.replace(false);
    }
}
