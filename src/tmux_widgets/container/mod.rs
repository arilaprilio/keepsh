mod imp;
mod layout;

use glib::{subclass::types::ObjectSubclassIsExt, Object};
use gtk4::{Orientation, Widget};
use libadwaita::{glib, prelude::*};

pub use layout::TmuxLayout;

use super::{separator::TmuxSeparator, terminal::TmuxTerminal};

glib::wrapper! {
    pub struct TmuxContainer(ObjectSubclass<imp::ContainerPriv>)
        @extends Widget,
        @implements gtk4::Orientable;
}

impl TmuxContainer {
    pub fn new(orientation: &Orientation) -> Self {
        let container: Self = Object::builder().build();
        container.set_orientation(orientation);
        container.set_vexpand(true);
        container.set_hexpand(true);

        let imp = container.imp();

        let layout = TmuxLayout::new();
        container.set_layout_manager(Some(layout.clone()));
        imp.layout.replace(Some(layout));

        container
    }

    #[allow(dead_code)]
    pub fn recursive_size_measure(&self) -> (i64, i64) {
        let parent_orientation = self.orientation();

        let (mut total_cols, mut total_rows) = if parent_orientation == Orientation::Horizontal {
            (0, i64::MAX)
        } else {
            (i64::MAX, 0)
        };

        let mut next_child = self.first_child();
        while let Some(child) = next_child {
            let (cols, rows) = if let Ok(terminal) = child.clone().downcast::<TmuxTerminal>() {
                terminal.get_cols_or_rows()
            } else if let Ok(container) = child.clone().downcast::<TmuxContainer>() {
                container.recursive_size_measure()
            } else {
                if parent_orientation == Orientation::Horizontal {
                    total_cols += 1;
                } else {
                    total_rows += 1;
                }
                next_child = child.next_sibling();
                continue;
            };

            if parent_orientation == Orientation::Horizontal {
                total_cols += cols;
                total_rows = total_rows.min(rows);
            } else {
                total_cols = total_cols.min(cols);
                total_rows += rows;
            }

            next_child = child.next_sibling();
        }

        (total_cols, total_rows)
    }

    pub fn recursive_separator_adjust(&self, x_diff: f64, y_diff: f64) {
        let mut next_child = self.first_child();
        let orientation = self.orientation();

        while let Some(child) = next_child {
            next_child = child.next_sibling();

            let child = match child.downcast::<TmuxSeparator>() {
                Ok(separator) => {
                    match orientation {
                        Orientation::Horizontal => separator.adjust_position(x_diff),
                        _ => separator.adjust_position(y_diff),
                    }
                    continue;
                }
                Err(child) => child,
            };

            if let Ok(container) = child.downcast::<TmuxContainer>() {
                container.recursive_separator_adjust(x_diff, y_diff);
            }
        }
    }
}
