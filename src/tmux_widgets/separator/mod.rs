use glib::{subclass::types::ObjectSubclassIsExt, Object};
use gtk4::{gdk::Cursor, GestureDrag, Orientation, Separator as GtkSeparator};
use libadwaita::{glib, prelude::*};
use log::debug;

use crate::config::SPLIT_VISUAL_WIDTH;

use super::IvyTmuxWindow;

mod imp;

glib::wrapper! {
    pub struct TmuxSeparator(ObjectSubclass<imp::SeparatorPriv>)
        @extends libadwaita::Bin, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl TmuxSeparator {
    pub fn new(orientation: &Orientation, handle_size: i32, position: i32) -> Self {
        let (separator_orientation, cursor) = match orientation {
            Orientation::Horizontal => (Orientation::Vertical, "col-resize"),
            _ => (Orientation::Horizontal, "row-resize"),
        };

        let separator = GtkSeparator::new(separator_orientation);

        let bin: Self = Object::builder().build();
        bin.set_orientation(separator_orientation);
        bin.set_child(Some(&separator));
        bin.set_css_classes(&["separator_container"]);

        // Each VTE widget has 1px internal padding per side; keep margins non-negative.
        let handle_size = (handle_size - 2).max(SPLIT_VISUAL_WIDTH);
        let margin_size = (handle_size - SPLIT_VISUAL_WIDTH).max(0);
        let first_half = margin_size / 2;
        let second_half = margin_size - first_half;
        if separator_orientation == Orientation::Horizontal {
            separator.set_margin_top(first_half);
            separator.set_margin_bottom(second_half);
        } else {
            separator.set_margin_start(first_half);
            separator.set_margin_end(second_half);
        }

        bin.set_position(position);

        if let Some(cursor) = Cursor::from_name(cursor, None) {
            bin.set_cursor(Some(&cursor));
        }

        let drag = GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(
            #[weak]
            bin,
            move |_, _, _| {
                let imp = bin.imp();
                let position = imp.position.get();
                imp.position_before_drag.replace(position);
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak]
            bin,
            move |_, offset_x, offset_y| {
                drag_update(&bin, offset_x, offset_y);
            }
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak]
            bin,
            move |drag, _, _| {
                if let Some(widget) = drag.widget() {
                    if let Some(window) = widget.root() {
                        if let Ok(window) = window.downcast::<IvyTmuxWindow>() {
                            let imp = bin.imp();
                            let old_position = imp.position_before_drag.get();
                            let new_position = imp.position.get();
                            if new_position == old_position {
                                return;
                            }
                            window.separator_drag_sync(&bin, new_position - old_position);
                        }
                    }
                }
            }
        ));
        bin.add_controller(drag);

        bin
    }

    pub fn get_handle_width(&self) -> i32 {
        let orientation = get_opposite_orientation(self.orientation());
        let (_, handle_size, _, _) = self.measure(orientation, -1);
        handle_size
    }

    pub fn get_position(&self) -> i32 {
        self.imp().position.get()
    }

    pub fn set_position(&self, new: i32) {
        self.imp().position.replace(new);
    }

    pub fn adjust_position(&self, factor: f64) {
        let position = &self.imp().position;
        let old = position.get() as f64;
        let new = old * factor;
        position.replace(new as i32);
    }
}

#[inline]
fn get_opposite_orientation(orientation: Orientation) -> Orientation {
    match orientation {
        Orientation::Horizontal => Orientation::Vertical,
        _ => Orientation::Horizontal,
    }
}

#[inline]
fn drag_update(separator: &TmuxSeparator, offset_x: f64, offset_y: f64) {
    let old_position = separator.get_position();
    let handle_width = (separator.get_handle_width() + 2).max(1) as f64;

    let new_position = match separator.orientation() {
        Orientation::Vertical => old_position + ((offset_x / handle_width).round() as i32),
        _ => old_position + ((offset_y / handle_width).round() as i32),
    };

    if new_position == old_position {
        return;
    }

    let Some(prev_pane) = separator.prev_sibling() else {
        return;
    };
    if let Some(prev_separator) = prev_pane.prev_sibling() {
        if let Ok(prev_separator) = prev_separator.downcast::<TmuxSeparator>() {
            if new_position < prev_separator.get_position() + 2 {
                return;
            }
        }
    } else if new_position < 1 {
        return;
    }

    let Some(next_pane) = separator.next_sibling() else {
        return;
    };
    let Some(parent) = separator.parent() else {
        return;
    };
    if let Some(next_separator) = next_pane.next_sibling() {
        if let Ok(next_separator) = next_separator.downcast::<TmuxSeparator>() {
            if new_position > next_separator.get_position() - 2 {
                return;
            }
        }
    } else {
        let allocation = parent.allocation();
        let parent_size = match separator.orientation() {
            Orientation::Vertical => allocation.width() as f64 / handle_width,
            _ => allocation.height() as f64 / handle_width,
        };
        if new_position > (parent_size.round() as i32) - 2 {
            return;
        }
    }

    debug!("TmuxSeparator dragged to {}", new_position);
    separator.set_position(new_position);
    parent.queue_allocate();
}
