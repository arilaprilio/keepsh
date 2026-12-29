use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::{
    Adjustment, Align, ColorDialogButton, FlowBox, FontDialog, FontDialogButton, Scale,
    SelectionMode, ToggleButton,
};
use libadwaita::{prelude::*, PreferencesGroup, PreferencesPage, SpinRow, SwitchRow};

use crate::{
    application::IvyApplication,
    config::{
        apply_color_scheme_preset, color_scheme_preset_names, AppearanceMode, CursorBlinkMode,
        CursorShape, GlobalConfig, TerminalConfig,
    },
};

use super::{create_action_row, create_color_button, create_segmented_buttons};

struct ColorSwatchRefs {
    foreground: ColorDialogButton,
    background: ColorDialogButton,
    split_handle: ColorDialogButton,
    standard: Vec<ColorDialogButton>,
    bright: Vec<ColorDialogButton>,
    custom_scheme_btn: ToggleButton,
    syncing: Cell<bool>,
}

impl ColorSwatchRefs {
    fn sync_from_terminal(&self, term: &TerminalConfig) {
        self.syncing.set(true);
        self.foreground.set_rgba(term.foreground.as_ref());
        self.background.set_rgba(term.background.as_ref());
        self.split_handle.set_rgba(term.split_handle_color.as_ref());
        for (btn, color) in self.standard.iter().zip(term.standard_colors.iter()) {
            btn.set_rgba(color.as_ref());
        }
        for (btn, color) in self.bright.iter().zip(term.bright_colors.iter()) {
            btn.set_rgba(color.as_ref());
        }
        self.syncing.set(false);
    }

    fn mark_custom(&self) {
        if !self.syncing.get() {
            self.syncing.set(true);
            self.custom_scheme_btn.set_active(true);
            self.syncing.set(false);
        }
    }
}

pub fn create_general_page(
    app: &IvyApplication,
    config: &Rc<RefCell<GlobalConfig>>,
) -> PreferencesPage {
    let page = PreferencesPage::builder()
        .title("Appearance")
        .icon_name("preferences-desktop-appearance-symbolic")
        .build();

    let borrowed = config.borrow();
    let foreground_btn = create_color_button(&borrowed.terminal.foreground);
    let background_btn = create_color_button(&borrowed.terminal.background);
    let split_btn = create_color_button(&borrowed.terminal.split_handle_color);
    let standard_btns: Vec<ColorDialogButton> = borrowed
        .terminal
        .standard_colors
        .iter()
        .map(create_color_button)
        .collect();
    let bright_btns: Vec<ColorDialogButton> = borrowed
        .terminal
        .bright_colors
        .iter()
        .map(create_color_button)
        .collect();
    let current_scheme = borrowed.terminal.color_scheme.clone();
    drop(borrowed);

    let (scheme_flow, custom_scheme_btn, scheme_buttons) =
        build_color_scheme_selector(&current_scheme);

    let swatches = Rc::new(ColorSwatchRefs {
        foreground: foreground_btn,
        background: background_btn,
        split_handle: split_btn,
        standard: standard_btns,
        bright: bright_btns,
        custom_scheme_btn,
        syncing: Cell::new(false),
    });

    for (name, btn) in scheme_buttons {
        let cfg = config.clone();
        let swatches_ref = swatches.clone();
        btn.connect_toggled(glib::clone!(
            #[weak]
            app,
            move |b| {
                if !b.is_active() || swatches_ref.syncing.get() {
                    return;
                }
                let updated = {
                    let mut guard = cfg.borrow_mut();
                    if apply_color_scheme_preset(&mut guard.terminal, name) {
                        guard.tmux.window_color = guard.terminal.background.clone();
                        swatches_ref.sync_from_terminal(&guard.terminal);
                    } else {
                        guard.terminal.color_scheme = name.to_string();
                    }
                    guard.clone()
                };
                app.apply_global_config(updated);
            }
        ));
    }

    page.add(&create_appearance_prefs(app, config, &scheme_flow));
    page.add(&create_terminal_prefs(app, config, &swatches));
    page.add(&create_ansi_colors_group(
        "Standard ANSI Colors",
        app,
        config,
        &swatches,
        false,
    ));
    page.add(&create_ansi_colors_group(
        "Bright ANSI Colors",
        app,
        config,
        &swatches,
        true,
    ));

    page
}

fn build_color_scheme_selector(
    current: &str,
) -> (FlowBox, ToggleButton, Vec<(&'static str, ToggleButton)>) {
    let flow = FlowBox::builder()
        .selection_mode(SelectionMode::None)
        .row_spacing(6)
        .column_spacing(6)
        .max_children_per_line(3)
        .homogeneous(false)
        .margin_top(6)
        .margin_bottom(6)
        .build();

    let presets = color_scheme_preset_names();
    let mut group_head: Option<ToggleButton> = None;
    let mut buttons = Vec::with_capacity(presets.len());
    let mut custom_btn: Option<ToggleButton> = None;

    for &name in presets {
        let is_selected = name == current || (name == "Custom" && !presets.contains(&current));
        let btn = ToggleButton::builder()
            .label(name)
            .active(is_selected)
            .css_classes(["scheme_btn"])
            .build();
        if let Some(head) = &group_head {
            btn.set_group(Some(head));
        } else {
            group_head = Some(btn.clone());
        }
        if name == "Custom" {
            custom_btn = Some(btn.clone());
        }
        flow.insert(&btn, -1);
        buttons.push((name, btn));
    }

    let custom = custom_btn.expect("Custom preset must exist");
    (flow, custom, buttons)
}

fn create_appearance_prefs(
    app: &IvyApplication,
    config: &Rc<RefCell<GlobalConfig>>,
    scheme_flow: &FlowBox,
) -> PreferencesGroup {
    let current_appearance = config.borrow().workspace.appearance;
    let current_opacity = config.borrow().terminal.opacity;

    let cfg_theme = config.clone();
    let (theme_box, _) = create_segmented_buttons(
        &[
            ("System", AppearanceMode::System),
            ("Light", AppearanceMode::Light),
            ("Dark", AppearanceMode::Dark),
        ],
        current_appearance,
        glib::clone!(
            #[weak]
            app,
            move |mode| {
                let updated = {
                    let mut guard = cfg_theme.borrow_mut();
                    guard.workspace.appearance = mode;
                    guard.clone()
                };
                app.apply_global_config(updated);
            }
        ),
    );

    let opacity_adj = Adjustment::new(current_opacity, 0.5, 1.0, 0.05, 0.1, 0.0);
    let opacity_scale = Scale::builder()
        .adjustment(&opacity_adj)
        .digits(2)
        .draw_value(true)
        .width_request(160)
        .valign(Align::Center)
        .build();
    let cfg_opacity = config.clone();
    opacity_scale.connect_value_changed(glib::clone!(
        #[weak]
        app,
        move |scale| {
            let updated = {
                let mut guard = cfg_opacity.borrow_mut();
                guard.terminal.opacity = scale.value().clamp(0.5, 1.0);
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let group = PreferencesGroup::builder()
        .title("Theme and Color Scheme")
        .build();
    create_action_row(
        &group,
        "Application theme",
        Some("Switches window chrome between system, light, and dark mode"),
        theme_box,
    );
    create_action_row(
        &group,
        "Terminal color scheme",
        Some("Applies immediately to all open terminal tabs"),
        scheme_flow.clone(),
    );
    create_action_row(&group, "Background opacity", None, opacity_scale);
    group
}

fn create_terminal_prefs(
    app: &IvyApplication,
    config: &Rc<RefCell<GlobalConfig>>,
    swatches: &Rc<ColorSwatchRefs>,
) -> PreferencesGroup {
    let borrowed = config.borrow();
    let initial_font = borrowed.terminal.font.clone();
    let initial_font_pts = initial_font.size_points();
    let initial_cursor_shape = borrowed.terminal.cursor_shape;
    let initial_cursor_blink = borrowed.terminal.cursor_blink;
    let initial_scrollback = borrowed.terminal.scrollback_lines;
    let initial_copy_on_select = borrowed.terminal.copy_on_select;
    let initial_bracketed_paste = borrowed.terminal.bracketed_paste;
    let initial_bell = borrowed.terminal.terminal_bell;
    drop(borrowed);

    let font_syncing = Rc::new(Cell::new(false));
    let font_dialog = FontDialog::new();
    let font_button = FontDialogButton::builder()
        .dialog(&font_dialog)
        .font_desc(initial_font.as_ref())
        .valign(Align::Center)
        .build();

    let font_size_row = SpinRow::with_range(6.0, 48.0, 1.0);
    font_size_row.set_title("Terminal font size (pt)");
    font_size_row.set_value(initial_font_pts);

    let cfg_font = config.clone();
    let syncing_for_btn = font_syncing.clone();
    font_button.connect_font_desc_notify(glib::clone!(
        #[weak]
        app,
        #[weak]
        font_size_row,
        move |button| {
            if syncing_for_btn.get() {
                return;
            }
            if let Some(desc) = button.font_desc() {
                let updated = {
                    let mut guard = cfg_font.borrow_mut();
                    guard.terminal.font = desc.into();
                    let pts = guard.terminal.font.size_points();
                    syncing_for_btn.set(true);
                    font_size_row.set_value(pts);
                    syncing_for_btn.set(false);
                    guard.clone()
                };
                app.apply_global_config(updated);
            }
        }
    ));

    let cfg_size = config.clone();
    let syncing_for_size = font_syncing.clone();
    font_size_row.connect_value_notify(glib::clone!(
        #[weak]
        app,
        #[weak]
        font_button,
        move |spin| {
            if syncing_for_size.get() {
                return;
            }
            let pts = spin.value().clamp(6.0, 48.0);
            let updated = {
                let mut guard = cfg_size.borrow_mut();
                guard.terminal.font = guard.terminal.font.with_size_points(pts);
                syncing_for_size.set(true);
                font_button.set_font_desc(guard.terminal.font.as_ref());
                syncing_for_size.set(false);
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let cfg_cursor = config.clone();
    let (cursor_shape_box, _) = create_segmented_buttons(
        &[
            ("Block", CursorShape::Block),
            ("I-Beam", CursorShape::IBeam),
            ("Underline", CursorShape::Underline),
        ],
        initial_cursor_shape,
        glib::clone!(
            #[weak]
            app,
            move |shape| {
                let updated = {
                    let mut guard = cfg_cursor.borrow_mut();
                    guard.terminal.cursor_shape = shape;
                    guard.clone()
                };
                app.apply_global_config(updated);
            }
        ),
    );

    let cfg_blink = config.clone();
    let (cursor_blink_box, _) = create_segmented_buttons(
        &[
            ("System", CursorBlinkMode::System),
            ("On", CursorBlinkMode::On),
            ("Off", CursorBlinkMode::Off),
        ],
        initial_cursor_blink,
        glib::clone!(
            #[weak]
            app,
            move |blink| {
                let updated = {
                    let mut guard = cfg_blink.borrow_mut();
                    guard.terminal.cursor_blink = blink;
                    guard.clone()
                };
                app.apply_global_config(updated);
            }
        ),
    );

    let scrollback_row = SpinRow::with_range(500.0, 1_000_000.0, 500.0);
    scrollback_row.set_title("Scrollback lines");
    scrollback_row.set_value(initial_scrollback as f64);
    let cfg_scroll = config.clone();
    scrollback_row.connect_value_notify(glib::clone!(
        #[weak]
        app,
        move |spin| {
            let updated = {
                let mut guard = cfg_scroll.borrow_mut();
                guard.terminal.scrollback_lines = spin.value().round().max(500.0) as u32;
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let copy_row = SwitchRow::builder()
        .title("Copy selection automatically")
        .active(initial_copy_on_select)
        .build();
    let cfg_copy = config.clone();
    copy_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_copy.borrow_mut();
                guard.terminal.copy_on_select = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let paste_row = SwitchRow::builder()
        .title("Use bracketed paste")
        .active(initial_bracketed_paste)
        .build();
    let cfg_paste = config.clone();
    paste_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_paste.borrow_mut();
                guard.terminal.bracketed_paste = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let bell_row = SwitchRow::builder()
        .title("Audible terminal bell")
        .active(initial_bell)
        .build();
    let cfg_bell = config.clone();
    bell_row.connect_active_notify(glib::clone!(
        #[weak]
        app,
        move |row| {
            let updated = {
                let mut guard = cfg_bell.borrow_mut();
                guard.terminal.terminal_bell = row.is_active();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let cfg_fg = config.clone();
    let sw_fg = swatches.clone();
    swatches.foreground.connect_rgba_notify(glib::clone!(
        #[weak]
        app,
        move |button| {
            if sw_fg.syncing.get() {
                return;
            }
            let updated = {
                let mut guard = cfg_fg.borrow_mut();
                guard.terminal.foreground = button.rgba().into();
                guard.terminal.color_scheme = "Custom".to_string();
                guard.clone()
            };
            sw_fg.mark_custom();
            app.apply_global_config(updated);
        }
    ));

    let cfg_bg = config.clone();
    let sw_bg = swatches.clone();
    swatches.background.connect_rgba_notify(glib::clone!(
        #[weak]
        app,
        move |button| {
            if sw_bg.syncing.get() {
                return;
            }
            let updated = {
                let mut guard = cfg_bg.borrow_mut();
                guard.terminal.background = button.rgba().into();
                guard.tmux.window_color = button.rgba().into();
                guard.terminal.color_scheme = "Custom".to_string();
                guard.clone()
            };
            sw_bg.mark_custom();
            app.apply_global_config(updated);
        }
    ));

    let cfg_split = config.clone();
    let sw_split = swatches.clone();
    swatches.split_handle.connect_rgba_notify(glib::clone!(
        #[weak]
        app,
        move |button| {
            if sw_split.syncing.get() {
                return;
            }
            let updated = {
                let mut guard = cfg_split.borrow_mut();
                guard.terminal.split_handle_color = button.rgba().into();
                guard.clone()
            };
            app.apply_global_config(updated);
        }
    ));

    let group = PreferencesGroup::builder()
        .title("Terminal Font and Behavior")
        .build();
    create_action_row(&group, "Terminal font", None, font_button);
    group.add(&font_size_row);
    create_action_row(&group, "Cursor shape", None, cursor_shape_box);
    create_action_row(&group, "Cursor blinking", None, cursor_blink_box);
    group.add(&scrollback_row);
    group.add(&copy_row);
    group.add(&paste_row);
    group.add(&bell_row);
    create_action_row(
        &group,
        "Foreground color",
        None,
        swatches.foreground.clone(),
    );
    create_action_row(
        &group,
        "Background color",
        None,
        swatches.background.clone(),
    );
    create_action_row(
        &group,
        "Split divider color",
        None,
        swatches.split_handle.clone(),
    );

    group
}

fn create_ansi_colors_group(
    title: &str,
    app: &IvyApplication,
    config: &Rc<RefCell<GlobalConfig>>,
    swatches: &Rc<ColorSwatchRefs>,
    bright: bool,
) -> PreferencesGroup {
    let group = PreferencesGroup::builder().title(title).build();
    let list = if bright {
        &swatches.bright
    } else {
        &swatches.standard
    };

    for (idx, button) in list.iter().enumerate() {
        let cfg = config.clone();
        let sw = swatches.clone();
        button.connect_rgba_notify(glib::clone!(
            #[weak]
            app,
            move |btn| {
                if sw.syncing.get() {
                    return;
                }
                let updated = {
                    let mut guard = cfg.borrow_mut();
                    if bright {
                        guard.terminal.bright_colors[idx] = btn.rgba().into();
                    } else {
                        guard.terminal.standard_colors[idx] = btn.rgba().into();
                    }
                    guard.terminal.color_scheme = "Custom".to_string();
                    guard.clone()
                };
                sw.mark_custom();
                app.apply_global_config(updated);
            }
        ));

        let label = if bright {
            format!("Bright color {}", idx)
        } else {
            format!("Standard color {}", idx)
        };
        create_action_row(&group, &label, None, button.clone());
    }

    group
}
