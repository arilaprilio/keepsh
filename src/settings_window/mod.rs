use std::{cell::RefCell, rc::Rc};

use general::create_general_page;
use glib::Propagation;
use gtk4::{Align, Box, ColorDialog, ColorDialogButton, Orientation, ToggleButton};
use keybindings::KeybindingPage;
use libadwaita::{prelude::*, ActionRow, PreferencesGroup, PreferencesWindow};
use tmux::create_workspace_ssh_page;

use crate::{
    application::IvyApplication,
    config::{GlobalConfig, IvyColor},
};

mod general;
mod keybindings;
mod tmux;

#[allow(deprecated)]
pub fn spawn_preferences_window(app: &IvyApplication, config: GlobalConfig) {
    let config = Rc::new(RefCell::new(config));

    let window = PreferencesWindow::builder()
        .application(app)
        .title("Preferences")
        .default_width(680)
        .default_height(620)
        .build();

    let general_page = create_general_page(app, &config);
    window.add(&general_page);

    let workspace_page = create_workspace_ssh_page(app, &config);
    window.add(&workspace_page);

    let keybinding_page = KeybindingPage::new(app);
    window.add(&keybinding_page);

    // Save in close_request while child pages are still alive.
    let config_on_close = config.clone();
    window.connect_close_request(glib::clone!(
        #[weak]
        app,
        #[weak]
        keybinding_page,
        #[upgrade_or]
        Propagation::Proceed,
        move |_| {
            let mut cfg = config_on_close.borrow().clone();
            let keybindings = keybinding_page.get_keybindings();
            cfg.keybindings.update(&keybindings);
            app.update_config(cfg, keybindings);
            Propagation::Proceed
        }
    ));

    window.present();
}

pub(super) fn create_action_row(
    pref_group: &PreferencesGroup,
    title: &str,
    subtitle: Option<&str>,
    suffix: impl IsA<gtk4::Widget>,
) {
    suffix.set_valign(Align::Center);
    let mut builder = ActionRow::builder().title(title).activatable(false);
    if let Some(sub) = subtitle {
        builder = builder.subtitle(sub);
    }
    let row = builder.build();
    row.add_suffix(&suffix);
    pref_group.add(&row);
}

pub(super) fn create_color_button(data: &IvyColor) -> ColorDialogButton {
    let dialog = ColorDialog::builder().with_alpha(false).build();
    ColorDialogButton::builder()
        .dialog(&dialog)
        .rgba(data.as_ref())
        .valign(Align::Center)
        .build()
}

/// Builds a linked segmented `ToggleButton` group to avoid Wayland/WSLg popover grab issues.
pub(super) fn create_segmented_buttons<T, F>(
    options: &[(&str, T)],
    selected: T,
    on_select: F,
) -> (Box, Vec<(T, ToggleButton)>)
where
    T: Copy + PartialEq + 'static,
    F: Fn(T) + 'static,
{
    let container = Box::builder()
        .orientation(Orientation::Horizontal)
        .valign(Align::Center)
        .css_classes(["linked", "chrome_segmented"])
        .build();

    let on_select = Rc::new(on_select);
    let mut first_btn: Option<ToggleButton> = None;
    let mut buttons = Vec::with_capacity(options.len());

    for &(label, value) in options {
        let btn = ToggleButton::builder()
            .label(label)
            .active(value == selected)
            .build();
        if let Some(group) = &first_btn {
            btn.set_group(Some(group));
        } else {
            first_btn = Some(btn.clone());
        }

        let cb = on_select.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                cb(value);
            }
        });

        container.append(&btn);
        buttons.push((value, btn));
    }

    (container, buttons)
}
