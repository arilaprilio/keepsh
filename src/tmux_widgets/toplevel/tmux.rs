use super::{imp::Zoomed, TmuxTopLevel};

use glib::subclass::types::ObjectSubclassIsExt;
use gtk4::{Orientation, Widget};
use libadwaita::prelude::*;
use log::{debug, warn};

use crate::{
    tmux_api::{LayoutFlags, LayoutSync, Rectangle, TmuxPane},
    tmux_widgets::{container::TmuxContainer, separator::TmuxSeparator, terminal::TmuxTerminal},
};

use super::IvyTmuxWindow;

struct ParentContainer {
    c: TmuxContainer,
    bounds: Rectangle,
}

impl TmuxTopLevel {
    fn close_removed_terminals(&self, window: &IvyTmuxWindow, layout: &[TmuxPane]) {
        let mut registered_terminals = self.imp().terminals.borrow_mut();
        let original_len = registered_terminals.len();

        registered_terminals.retain(|terminal| {
            let term_id = terminal.id();
            let still_exists = layout
                .iter()
                .any(|pane| matches!(pane, TmuxPane::Terminal(pane_id, _) if *pane_id == term_id));
            if still_exists {
                return true;
            }

            debug!("Terminal {} closed by tmux", term_id);

            let parent = terminal.parent();
            remove_pane(terminal);

            if original_len > 1 {
                if let Some(container) = parent {
                    if let (Some(first_child), Some(last_child)) =
                        (container.first_child(), container.last_child())
                    {
                        if first_child.eq(&last_child) {
                            replace_container(&container, &first_child);
                        }
                    }
                }
            }

            window.unregister_terminal(term_id);
            false
        });
    }

    fn handle_zoomed_terminal(
        &self,
        window: &IvyTmuxWindow,
        visible_layout: &[TmuxPane],
    ) -> Option<Zoomed> {
        let Some(TmuxPane::Terminal(term_id, _)) = visible_layout.first() else {
            warn!("Tab flagged zoomed, but visible_layout has no root terminal");
            return None;
        };
        let Some(terminal) = window.get_terminal_by_id(*term_id) else {
            warn!("Zoomed terminal {} not found in window", term_id);
            return None;
        };
        self.zoom(*term_id, terminal)
    }

    pub fn sync_tmux_layout(&self, window: &IvyTmuxWindow, layout_sync: LayoutSync) {
        let layout = layout_sync.layout;

        if let Some(name) = layout_sync.name {
            if !name.is_empty() {
                self.tab_renamed(&name);
            }
        }

        let imp = self.imp();
        if let Some(zoomed) = imp.zoomed.take() {
            self.unzoom(zoomed);
        }

        self.close_removed_terminals(window, &layout);

        let mut iter = layout.iter();
        let Some(first) = iter.next() else {
            warn!("Ignoring empty tmux layout for tab {}", self.tab_id());
            return;
        };

        match first {
            TmuxPane::Terminal(term_id, _) => {
                let term_id = *term_id;
                if let Some(existing) = window.get_terminal_by_id(term_id) {
                    if let Some(child) = self.child() {
                        if !existing.eq(&child) {
                            if existing.parent().is_some() {
                                remove_pane(&existing);
                            }
                            self.set_child(Some(&existing));
                        }
                    } else {
                        if existing.parent().is_some() {
                            remove_pane(&existing);
                        }
                        self.set_child(Some(&existing));
                    }
                } else {
                    let new_terminal = TmuxTerminal::new(self, window, term_id);
                    self.set_child(Some(&new_terminal));
                    self.select_terminal_event(term_id);
                }
            }
            TmuxPane::Container(orientation, allocation) => {
                let container = if let Some(child) = self.child() {
                    if let Ok(container) = child.downcast::<TmuxContainer>() {
                        if container.orientation() == *orientation {
                            container
                        } else {
                            let fresh = TmuxContainer::new(orientation);
                            self.set_child(Some(&fresh));
                            fresh
                        }
                    } else {
                        let fresh = TmuxContainer::new(orientation);
                        self.set_child(Some(&fresh));
                        fresh
                    }
                } else {
                    let fresh = TmuxContainer::new(orientation);
                    self.set_child(Some(&fresh));
                    fresh
                };

                let parent = ParentContainer {
                    c: container,
                    bounds: *allocation,
                };
                sync_layout_recursive(&mut iter, window, self, &parent);
            }
            TmuxPane::Return => {
                warn!("Unexpected Return token at layout root");
                return;
            }
        }

        if layout_sync.flags.contains(LayoutFlags::IsZoomed) {
            if let Some(zoomed) = self.handle_zoomed_terminal(window, &layout_sync.visible_layout) {
                imp.zoomed.replace(Some(zoomed));
            }
        }

        self.focus_current_terminal();
    }
}

#[inline]
fn move_sibling_pointer(pointer: &mut Option<Widget>, widget: &impl IsA<Widget>) {
    *pointer = widget.next_sibling();
    if let Some(maybe_sep) = pointer.clone() {
        if let Ok(separator) = maybe_sep.downcast::<TmuxSeparator>() {
            *pointer = separator.next_sibling();
        }
    }
}

fn sync_layout_recursive(
    layout: &mut std::slice::Iter<TmuxPane>,
    window: &IvyTmuxWindow,
    top_level: &TmuxTopLevel,
    parent: &ParentContainer,
) {
    let mut current_sibling = parent.c.first_child();

    while let Some(tmux_pane) = layout.next() {
        match tmux_pane {
            TmuxPane::Return => break,
            TmuxPane::Terminal(term_id, allocation) => {
                let terminal = terminal_callback(
                    *term_id,
                    window,
                    top_level,
                    parent,
                    allocation,
                    &current_sibling,
                );
                move_sibling_pointer(&mut current_sibling, &terminal);
            }
            TmuxPane::Container(orientation, allocation) => {
                let container =
                    container_callback(orientation, window, parent, allocation, &current_sibling);

                let nested_parent = ParentContainer {
                    c: container,
                    bounds: *allocation,
                };
                sync_layout_recursive(layout, window, top_level, &nested_parent);
                move_sibling_pointer(&mut current_sibling, &nested_parent.c);
            }
        }
    }

    while let Some(child) = current_sibling {
        current_sibling = child.next_sibling();
        child.unparent();
    }

    parent.c.queue_allocate();
}

struct Position {
    next: i32,
    prev: i32,
}

#[inline]
fn container_callback(
    orientation: &Orientation,
    window: &IvyTmuxWindow,
    parent: &ParentContainer,
    bounds: &Rectangle,
    next_sibling: &Option<Widget>,
) -> TmuxContainer {
    let position = calculate_position(bounds, parent);

    if let Some(next_pane) = next_sibling {
        if let Ok(container) = next_pane.clone().downcast::<TmuxContainer>() {
            if container.orientation() == *orientation {
                if let Some(separator) = container.next_sibling() {
                    if let Ok(separator) = separator.downcast::<TmuxSeparator>() {
                        separator.set_position(position.next);
                    }
                }
                return container;
            }
        }
    }

    let container = TmuxContainer::new(orientation);
    prepend_pane(window, &parent.c, &container, next_sibling, &position);
    container
}

#[inline]
fn terminal_callback(
    pane_id: u32,
    window: &IvyTmuxWindow,
    top_level: &TmuxTopLevel,
    parent: &ParentContainer,
    bounds: &Rectangle,
    next_sibling: &Option<Widget>,
) -> TmuxTerminal {
    let position = calculate_position(bounds, parent);

    if let Some(existing) = window.get_terminal_by_id(pane_id) {
        if let Some(next_pane) = next_sibling {
            if existing.eq(next_pane) {
                if let Some(separator) = next_pane.next_sibling() {
                    if let Ok(separator) = separator.downcast::<TmuxSeparator>() {
                        separator.set_position(position.next);
                    }
                }
                return existing;
            }
        }

        remove_pane(&existing);
        prepend_pane(window, &parent.c, &existing, next_sibling, &position);
        return existing;
    }

    let new_terminal = TmuxTerminal::new(top_level, window, pane_id);
    prepend_pane(window, &parent.c, &new_terminal, next_sibling, &position);
    new_terminal
}

#[inline]
fn calculate_position(bounds: &Rectangle, parent: &ParentContainer) -> Position {
    match parent.c.orientation() {
        Orientation::Horizontal => Position {
            prev: bounds.x - parent.bounds.x - 1,
            next: bounds.x - parent.bounds.x + bounds.width,
        },
        _ => Position {
            prev: bounds.y - parent.bounds.y - 1,
            next: bounds.y - parent.bounds.y + bounds.height,
        },
    }
}

#[inline]
fn create_separator(
    window: &IvyTmuxWindow,
    container: &TmuxContainer,
    position: i32,
) -> TmuxSeparator {
    let (char_width, char_height) = window.get_char_size();
    let orientation = container.orientation();
    let handle_size = match orientation {
        Orientation::Horizontal => char_width.max(4),
        _ => char_height.max(4),
    };
    TmuxSeparator::new(&orientation, handle_size, position)
}

fn append_pane(
    window: &IvyTmuxWindow,
    container: &TmuxContainer,
    child: &impl IsA<Widget>,
    position: i32,
) {
    if let Some(last_child) = container.last_child() {
        let new_separator = create_separator(window, container, position);
        new_separator.insert_after(container, Some(&last_child));
        child.insert_after(container, Some(&new_separator));
    } else {
        child.insert_after(container, None::<&Widget>);
    }
}

fn prepend_pane(
    window: &IvyTmuxWindow,
    container: &TmuxContainer,
    child: &impl IsA<Widget>,
    sibling: &Option<impl IsA<Widget>>,
    position: &Position,
) {
    if let Some(sibling) = sibling {
        let new_separator = create_separator(window, container, position.next);
        child.insert_before(container, Some(sibling));
        new_separator.insert_after(container, Some(child));
    } else {
        append_pane(window, container, child, position.prev);
    }
}

fn remove_pane(child: &impl IsA<Widget>) {
    if let Some(next) = child.next_sibling() {
        if next.is::<TmuxSeparator>() {
            next.unparent();
        }
    } else if let Some(prev) = child.prev_sibling() {
        if prev.is::<TmuxSeparator>() {
            prev.unparent();
        }
    }
    child.unparent();
}

fn replace_container(closing: &impl IsA<Widget>, survivor: &impl IsA<Widget>) {
    survivor.unparent();
    let Some(parent) = closing.parent() else {
        return;
    };

    match parent.downcast::<TmuxTopLevel>() {
        Ok(top_level) => {
            top_level.set_child(Some(survivor));
        }
        Err(container) => {
            survivor.insert_after(&container, Some(closing));
            closing.unparent();
        }
    }
}
