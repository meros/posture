//! What Escape closes: the innermost thing that is open.
//!
//! The settings and the launcher take Escape for their whole window, and ask
//! [`close_innermost`] first: an open menu, then a form or a fold, or a
//! button that waits for its second press. Only when nothing of the kind is
//! open does the window clear its search, go back, or close.
//!
//! What can be closed says so with [`on`]. It moves the focus itself, back to
//! what opened it.

use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;

/// The name of the controllers [`on`] makes, by which they are found.
const NAME: &str = "posture-escape";

/// Escape in `widget`, or anywhere when nothing nearer to the focus is open,
/// runs `close`, which says whether there was something to close.
pub fn on(widget: &impl IsA<gtk4::Widget>, close: impl Fn() -> bool + 'static) {
    // A controller and not a list of its own: it goes with the widget, and
    // works in a window that never asks `close_innermost`.
    let keys = gtk4::EventControllerKey::new();
    keys.set_name(Some(NAME));
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == Key::Escape && close() {
            gtk4::glib::Propagation::Stop
        } else {
            gtk4::glib::Propagation::Proceed
        }
    });
    widget.add_controller(keys);
}

/// Whether `widget` is on the screen and stays there: a fold that is closing
/// still shows for a moment what is in it.
pub fn is_open(widget: &impl IsA<gtk4::Widget>) -> bool {
    let widget = widget.as_ref();
    let mut up = widget.parent();
    while let Some(w) = up {
        if w.downcast_ref::<gtk4::Revealer>()
            .is_some_and(|r| !r.reveals_child())
        {
            return false;
        }
        up = w.parent();
    }
    widget.is_mapped()
}

/// Close the innermost thing that is open in `window`: around the focus
/// first, then anywhere. Says whether there was one.
pub fn close_innermost(window: &gtk4::Window) -> bool {
    let mut at = gtk4::prelude::GtkWindowExt::focus(window);
    while let Some(w) = at {
        if close(&w) {
            return true;
        }
        at = w.parent();
    }
    close_in(window.upcast_ref())
}

/// The first open thing in the tree of `w`, what is inside before what is
/// around it.
fn close_in(w: &gtk4::Widget) -> bool {
    let mut child = w.first_child();
    while let Some(c) = child {
        if c.is_mapped() && close_in(&c) {
            return true;
        }
        child = c.next_sibling();
    }
    close(w)
}

fn close(w: &gtk4::Widget) -> bool {
    if let Some(menu) = w.downcast_ref::<gtk4::Popover>()
        && menu.is_visible()
    {
        menu.popdown();
        return true;
    }
    let controllers = w.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|i| {
            controllers
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
        })
        .filter(|c| c.name().as_deref() == Some(NAME))
        .any(|c| {
            use gtk4::glib::translate::IntoGlib;
            let key = Key::Escape.into_glib();
            c.emit_by_name::<bool>("key-pressed", &[&key, &0u32, &ModifierType::empty()])
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtk_test::{assert_freed, run, wait_until};
    use crate::ui;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A menu in a form, the form, a form that is open beside the focus, and
    /// then nothing.
    #[test]
    fn escape_goes_outwards() {
        run("escape goes outwards", || {
            let window = gtk4::Window::new();
            let root = ui::vbox(0);
            let mut folds = Vec::new();
            for _ in 0..2 {
                let fold = gtk4::Revealer::new();
                let body = ui::vbox(0);
                body.append(&ui::dropdown(&["One", "Two"]));
                fold.set_child(Some(&body));
                fold.set_transition_duration(0);
                fold.set_reveal_child(true);
                let f = fold.downgrade();
                on(&body, move || {
                    let Some(fold) = f.upgrade() else {
                        return false;
                    };
                    let open = fold.reveals_child();
                    fold.set_reveal_child(false);
                    open
                });
                root.append(&fold);
                folds.push(fold);
            }
            window.set_child(Some(&root));
            // A menu opened before the compositor shows the window is never
            // answered, and GTK waits for that answer without an end.
            let shown = Rc::new(Cell::new(false));
            gtk4::prelude::WidgetExt::realize(&window);
            let seen = shown.clone();
            (window.surface().unwrap()).connect_enter_monitor(move |_, _| seen.set(true));
            window.present();
            wait_until("the window is on the screen", || shown.get());
            // Not one that closes by itself: a session without a seat closes
            // those at once.
            let menu = gtk4::Popover::builder().autohide(false).build();
            let inside = ui::button("Inside", ui::Kind::Flat);
            menu.set_child(Some(&inside));
            menu.set_parent(&ui::a11y::controls(&folds[1])[0]);
            // The compositor closes a menu when another window takes the
            // keyboard, as those of the test programs beside this one do.
            // It is told in the main loop, which does not run from here on.
            wait_until("the menu is open with the focus in it", || {
                if !menu.is_visible() {
                    menu.popup();
                }
                menu.is_visible() && inside.grab_focus()
            });
            let open = || {
                (
                    menu.is_visible(),
                    folds[1].reveals_child(),
                    folds[0].reveals_child(),
                )
            };
            assert_eq!(open(), (true, true, true));
            assert!(close_innermost(&window));
            assert_eq!(open(), (false, true, true), "the menu");
            assert!(close_innermost(&window));
            assert_eq!(open(), (false, false, true), "the form around it");
            assert!(close_innermost(&window));
            assert_eq!(open(), (false, false, false), "the other form");
            assert!(!close_innermost(&window), "nothing is open");
            menu.unparent();
            window.destroy();
        });
    }

    #[test]
    fn what_escape_closes_is_freed() {
        run("escape freed", || {
            let form = ui::vbox(0);
            on(&form, || true);
            assert!(!is_open(&form), "not on the screen");
            assert_freed("a form with an escape", form);
        });
    }
}
