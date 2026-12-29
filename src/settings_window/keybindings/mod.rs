mod imp;

use glib::{Object, Propagation};
use gtk4::{
    gdk::{Key, ModifierType},
    glib, Align, Box, EventControllerKey, GestureClick, Label, Orientation, ShortcutTrigger,
};
use libadwaita::{prelude::*, subclass::prelude::*, PreferencesGroup, PreferencesRow};

use crate::{application::IvyApplication, keyboard::Keybinding};

glib::wrapper! {
    pub struct KeybindingPage(ObjectSubclass<imp::KeybindingPage>)
        @extends libadwaita::PreferencesPage, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl KeybindingPage {
    pub fn new(app: &IvyApplication) -> Self {
        let page: Self = Object::builder().build();
        page.set_title("Keybindings");
        page.set_icon_name(Some("preferences-desktop-keyboard-shortcuts-symbolic"));

        let group = PreferencesGroup::builder()
            .title("Keyboard Shortcuts")
            .description(
                "Double-click a shortcut to rebind. Press Escape to cancel or Backspace to clear.",
            )
            .build();
        let keybindings = app.get_keybindings();
        let keybindings: Vec<(Keybinding, Label)> = keybindings
            .into_iter()
            .enumerate()
            .map(|(idx, keybinding)| {
                let (row, label) = create_keybinding_row(idx, &keybinding, &page);
                group.add(&row);
                (keybinding, label)
            })
            .collect();

        let keyboard_ctrl = EventControllerKey::new();
        keyboard_ctrl.connect_key_pressed(glib::clone!(
            #[weak]
            page,
            #[upgrade_or]
            Propagation::Stop,
            move |_, keyval, _, state| {
                match keyval {
                    Key::Escape => {
                        page.user_keyboard_input(None);
                    }
                    Key::BackSpace => {
                        page.user_keyboard_input(Some(""));
                    }
                    _ => {
                        if let Some(trigger) = key_event_to_trigger(keyval, state) {
                            page.user_keyboard_input(Some(&trigger));
                        } else {
                            page.user_keyboard_input(None);
                        }
                    }
                }
                Propagation::Stop
            }
        ));

        let imp = page.imp();
        imp.keyboard_ctrl.replace(Some(keyboard_ctrl));
        imp.keybindings.replace(keybindings);

        page.add(&group);
        page
    }

    fn row_listening_changed(&self, new_listener: usize, listen: bool) {
        let imp = self.imp();
        let old_listener = imp.listening.get();

        if !listen {
            if let Some(old_listener) = old_listener {
                imp.enable_keyboard(false);
                imp.update_label_text(old_listener, false);
                imp.listening.replace(None);
            }
            return;
        }

        if let Some(old_listener) = old_listener {
            if old_listener == new_listener {
                return;
            }
            imp.update_label_text(old_listener, false);
        }

        imp.listening.replace(Some(new_listener));
        imp.enable_keyboard(true);
        imp.update_label_text(new_listener, true);
    }

    fn user_keyboard_input(&self, new_keybinding: Option<&str>) {
        let imp = self.imp();
        let Some(listener) = imp.listening.take() else {
            return;
        };

        if let Some(new_keybinding) = new_keybinding {
            let mut keybindings = imp.keybindings.borrow_mut();
            let new_trigger = ShortcutTrigger::parse_string(new_keybinding);
            let Some((slot, _)) = keybindings.get_mut(listener) else {
                imp.enable_keyboard(false);
                return;
            };
            slot.trigger = new_trigger.clone();
            let action = slot.action;

            if let Some(trigger) = new_trigger {
                for (keybinding, label) in keybindings.iter_mut() {
                    if keybinding.action == action {
                        continue;
                    }
                    if let Some(collision) = &keybinding.trigger {
                        if trigger.equal(collision) {
                            keybinding.trigger = None;
                            set_text_from_trigger(label, &keybinding.trigger);
                        }
                    }
                }
            }
        }

        imp.enable_keyboard(false);
        imp.update_label_text(listener, false);

        if let Some(root) = self.root() {
            if let Ok(win) = root.downcast::<gtk4::Window>() {
                if let Some(app) = win
                    .application()
                    .and_then(|a| a.downcast::<IvyApplication>().ok())
                {
                    app.update_keybindings(self.get_keybindings());
                }
            }
        }
    }

    pub fn get_keybindings(&self) -> Vec<Keybinding> {
        self.imp()
            .keybindings
            .borrow()
            .iter()
            .map(|(keybinding, _)| keybinding.clone())
            .collect()
    }
}

fn create_keybinding_row(
    idx: usize,
    keybinding: &Keybinding,
    page: &KeybindingPage,
) -> (PreferencesRow, Label) {
    let row_box = Box::new(Orientation::Horizontal, 8);

    let description = Label::builder()
        .label(keybinding.description)
        .halign(Align::Start)
        .hexpand(true)
        .build();
    row_box.append(&description);

    let accelerator_label = Label::builder()
        .halign(Align::End)
        .css_classes(["monospace", "dim-label"])
        .build();
    set_text_from_trigger(&accelerator_label, &keybinding.trigger);
    row_box.append(&accelerator_label);

    let row = PreferencesRow::builder()
        .child(&row_box)
        .css_classes(["setting_row"])
        .build();

    row.connect_has_focus_notify(glib::clone!(
        #[weak]
        page,
        move |row| {
            if !row.has_focus() {
                page.row_listening_changed(idx, false);
            }
        }
    ));

    let gesture_ctrl = GestureClick::new();
    gesture_ctrl.connect_released(glib::clone!(
        #[weak]
        page,
        move |_, count, _, _| {
            if count >= 2 {
                page.row_listening_changed(idx, true);
            }
        }
    ));
    row.add_controller(gesture_ctrl);

    (row, accelerator_label)
}

#[inline]
fn set_text_from_trigger(label: &Label, trigger: &Option<ShortcutTrigger>) {
    if let Some(trigger) = trigger {
        label.set_label(trigger.to_str().as_str());
    } else {
        label.set_label("Disabled");
    }
}

#[inline]
fn key_event_to_trigger(keyval: Key, state: ModifierType) -> Option<String> {
    let mut ret = String::new();
    let mut modifier_count = 0;
    if state.contains(ModifierType::CONTROL_MASK) {
        ret.push_str("<Ctrl>");
        modifier_count += 1;
    }
    if state.contains(ModifierType::SHIFT_MASK) {
        ret.push_str("<Shift>");
        modifier_count += 1;
    }
    if state.contains(ModifierType::ALT_MASK) {
        ret.push_str("<Alt>");
        modifier_count += 1;
    }

    let is_function_key = matches!(
        keyval,
        Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    );

    if modifier_count < 1 && !is_function_key {
        return None;
    }

    let key_name = keyval.name()?;
    ret.push_str(&key_name);
    Some(ret)
}
