//! The place of the focus in a list that is built again.
//!
//! A list that removes its children and makes them anew loses the focus with
//! them, and the next key goes nowhere. [`Place::of`] before the change and
//! [`Place::back`] after it put the focus on the same control of the same
//! row: of the next one when the row is gone, of the last one when there is
//! no next, and on what the caller names when the list is empty.

use gtk4::prelude::*;

use super::a11y::controls;

pub struct Place {
    list: gtk4::Widget,
    row: usize,
    /// Counted from the row's end: rows differ in what they start with.
    from_end: usize,
}

impl Place {
    /// Where the focus is in `list`, a box or a list with a child for each
    /// row, if it is in there.
    pub fn of(list: &impl IsA<gtk4::Widget>) -> Option<Place> {
        let list = list.as_ref();
        let focus = list.root()?.focus()?;
        rows(list).iter().enumerate().find_map(|(row, controls)| {
            let at = controls
                .iter()
                .position(|c| focus == *c || focus.is_ancestor(c))?;
            Some(Place {
                list: list.clone(),
                row,
                from_end: controls.len() - 1 - at,
            })
        })
    }

    /// The row itself moved, to `row`.
    pub fn moved_to(self, row: usize) -> Place {
        Place { row, ..self }
    }

    /// Put the focus back, in the list as it is now, or on `otherwise` (a
    /// button, or the first control in a box).
    pub fn back(self, otherwise: Option<&gtk4::Widget>) {
        let rows = rows(&self.list);
        let Some(row) = rows.get(self.row).or_else(|| rows.last()) else {
            otherwise.map(|w| w.child_focus(gtk4::DirectionType::TabForward));
            return;
        };
        let same = row.iter().rev().nth(self.from_end);
        let done = same
            .into_iter()
            .chain(row.iter().rev())
            .any(|c| c.is_sensitive() && c.grab_focus());
        if !done && let Some(w) = otherwise {
            w.child_focus(gtk4::DirectionType::TabForward);
        }
    }
}

/// The controls of each child of `list` that has any (a line between two rows
/// has none).
fn rows(list: &gtk4::Widget) -> Vec<Vec<gtk4::Widget>> {
    let mut out = Vec::new();
    let mut child = list.first_child();
    while let Some(c) = child {
        let mut inside = controls(&c);
        // A list's own row around the controls.
        if inside.len() > 1 && inside[0] == c {
            inside.remove(0);
        }
        if !inside.is_empty() {
            out.push(inside);
        }
        child = c.next_sibling();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::run;
    use crate::ui;

    /// Up, down and remove for each of `names`, as a list of layouts has.
    fn fill(list: &gtk4::Box, names: &[&str]) {
        ui::clear_children(list);
        for (i, name) in names.iter().enumerate() {
            let row = ui::hbox(0);
            for (what, on) in [("up", i > 0), ("remove", names.len() > 1)] {
                let b = ui::button(&format!("{what} {name}"), ui::Kind::Flat);
                b.set_sensitive(on);
                row.append(&b);
            }
            list.append(&row);
            list.append(&ui::separator(gtk4::Orientation::Horizontal));
        }
    }

    #[test]
    fn the_focus_goes_to_the_next_row_then_the_one_before_then_the_button() {
        run("the focus after a removal", || {
            let root = ui::vbox(0);
            let list = ui::vbox(0);
            let add = ui::button("add", ui::Kind::Flat);
            root.append(&list);
            root.append(&add);
            let window = gtk4::Window::builder().child(&root).build();
            window.present();
            let focus = || {
                gtk4::prelude::GtkWindowExt::focus(&window)
                    .and_downcast::<gtk4::Button>()
                    .and_then(|b| b.label())
                    .unwrap_or_default()
                    .to_string()
            };
            let change = |names: &[&str]| {
                let place = Place::of(&list).expect("the focus is in the list");
                fill(&list, names);
                place.back(Some(add.upcast_ref()));
            };
            fill(&list, &["a", "b", "c", "d"]);
            let c = controls(&list)[5].clone();
            assert!(c.grab_focus());
            assert_eq!(focus(), "remove c");
            change(&["a", "b", "d"]);
            assert_eq!(focus(), "remove d", "the next row");
            change(&["a", "b"]);
            assert_eq!(focus(), "remove b", "the one before");
            change(&["a"]);
            assert_eq!(focus(), "add", "nothing to press in the row that is left");
            assert!(Place::of(&list).is_none());

            fill(&list, &["a", "b", "c"]);
            controls(&list)[4].grab_focus();
            assert_eq!(focus(), "up c");
            let place = Place::of(&list).unwrap().moved_to(1);
            fill(&list, &["a", "c", "b"]);
            place.back(None);
            assert_eq!(focus(), "up c", "it follows the row that moved");
            window.destroy();
        });
    }
}
