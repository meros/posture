//! Peek: rest the pointer on a workspace button in the bar, and a live
//! picture of that workspace opens above it.
//!
//! The picture is a workspace view (`jump::view`), the same card a pin is,
//! in the bar's popover chassis. A click on the picture goes there, and the
//! pin button at the footer's end pins the workspace (or unpins it) and
//! closes the peek, so a glance that turns out to be worth keeping becomes
//! a pin without going there. A workspace already on a
//! screen gets no peek: you can see it.
//!
//! The delay is what separates a peek from passing over the bar on the way
//! to something else. The popover takes no grab, so it never stands in the
//! way of the click that switches. Leaving the button starts a short grace
//! instead of closing, and the pointer arriving on the card cancels it, so
//! the pin button can be reached across the gap between the two.
//!
//! The marks of the windows that are put away (`shelf.rs`) peek the same way
//! ([`on_rest`]).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;

use super::popover;
use posture_base_core::spawn::Timeout;
use posture_jump::jump::pin;
use posture_jump::jump::view::{PIN_GLYPH, UNPIN_GLYPH, View};

/// How long the pointer rests on a button before the peek opens.
const HOVER_MS: u64 = 350;
/// How long the peek stays after the pointer leaves the button or the card,
/// for the trip from one to the other.
const GRACE_MS: u64 = 250;

#[derive(Default)]
struct Peek {
    /// The hover delay, before the peek opens.
    opening: Timeout,
    /// The grace, before it closes.
    closing: Timeout,
    popover: Option<gtk4::Popover>,
    /// What feeds the card's picture.
    keep: Option<Box<dyn std::any::Any>>,
    /// Bumped on every close, so a tree read that lands after the pointer
    /// left opens nothing.
    generation: u64,
}

type State = Rc<RefCell<Peek>>;

/// Open a card on `button` when the pointer rests on it, unless `wanted`
/// says there is nothing to peek at then. `open` fills it and calls
/// [`show`], at once or when it has read what it needs; a [`Turn`] whose
/// peek was closed meanwhile shows nothing.
pub fn on_rest(
    button: &gtk4::Button,
    wanted: impl Fn() -> bool + 'static,
    open: impl Fn(Turn) + 'static,
) -> Rc<dyn Fn()> {
    let state: State = Rc::default();
    let open: Rc<dyn Fn()> = {
        let state = Rc::downgrade(&state);
        let button = button.downgrade();
        Rc::new(move || {
            if let (Some(state), Some(button)) = (state.upgrade(), button.upgrade()) {
                let generation = state.borrow().generation;
                open(Turn {
                    state,
                    button,
                    generation,
                });
            }
        })
    };
    let motion = gtk4::EventControllerMotion::new();
    {
        let state = state.clone();
        let open = open.clone();
        motion.connect_enter(move |_, _, _| {
            cancel_close(&state);
            // Back from the card, or never gone: the peek is still up.
            if state.borrow().popover.is_some() || state.borrow().opening.is_armed() || !wanted() {
                return;
            }
            let open = open.clone();
            state
                .borrow()
                .opening
                .arm(Duration::from_millis(HOVER_MS), move || open());
        });
    }
    {
        let state = state.clone();
        motion.connect_leave(move |_| {
            state.borrow().opening.cancel();
            close_soon(&state);
        });
    }
    button.add_controller(motion);
    // The click acts; the peek has nothing left to show.
    let state_c = state.clone();
    button.connect_clicked(move |_| close(&state_c));
    // A button destroyed under the pointer (the bar rebuilt its pills) must
    // not leave a popover or a capture behind.
    button.connect_destroy(move |_| close(&state));
    open
}

/// Give `button` a peek at `workspace`. `on_screen` says whether the
/// workspace is showing on some output right now, read at hover time.
pub fn attach(button: &gtk4::Button, workspace: String, on_screen: Rc<dyn Fn(&str) -> bool>) {
    let wanted = {
        let workspace = workspace.clone();
        move || !on_screen(&workspace)
    };
    let open = {
        let workspace = workspace.clone();
        move |turn| read(turn, workspace.clone())
    };
    let open = on_rest(button, wanted, open);

    // Harness hook: the nested session in dev/render.sh has no pointer, so
    // `POSTURE_PEEK_OPEN=<workspace>` opens that button's peek on its own,
    // down the same path a hover takes after its delay.
    if posture_base_core::demo::var("POSTURE_PEEK_OPEN").is_some_and(|w| w == workspace) {
        glib::timeout_add_local_once(Duration::from_millis(500), move || open());
    }
}

/// One rest of the pointer on a button: where its card goes.
pub struct Turn {
    state: State,
    pub button: gtk4::Button,
    generation: u64,
}

impl Turn {
    /// Whether the pointer still waits for the card.
    fn is_wanted(&self) -> bool {
        self.state.borrow().generation == self.generation
            && self.state.borrow().popover.is_none()
            && self.button.parent().is_some()
    }

    /// What closes the card, for a button on it.
    fn closer(&self) -> impl Fn() + 'static {
        let state = self.state.clone();
        move || close(&state)
    }

    /// Show `content`, and hold `keep` (what feeds its picture) for as long
    /// as it is up.
    pub fn show(self, content: &impl IsA<gtk4::Widget>, keep: impl std::any::Any) {
        if self.is_wanted() {
            present(&self.state, &self.button, content, Box::new(keep));
        }
    }
}

fn read(turn: Turn, workspace: String) {
    let name = workspace.clone();
    posture_base_core::spawn::spawn_work(
        move || {
            let tree = posture_base_core::sway::ipc::connect()
                .ok()?
                .get_tree()
                .ok()?;
            posture_jump::jump::scene::scene(&tree, &name)
        },
        move |scene| {
            if let Some(scene) = scene.filter(|_| turn.is_wanted()) {
                show(turn, workspace, scene);
            }
        },
    );
}

fn show(turn: Turn, workspace: String, scene: posture_jump::jump::scene::Scene) {
    let label = posture_base_core::sway::workspace::label(&workspace);
    let mut view = View::new(&label, "click to go");
    view.set_scale(posture_jump::jump::card::device_scale(&turn.button));
    view.show_scene(Some(scene));

    // The pin button: pin what you are looking at, or unpin it.
    let toggle = if pin::is_pinned(&workspace) {
        view.action(UNPIN_GLYPH, "Unpin")
    } else {
        view.action(PIN_GLYPH, "Pin")
    };
    {
        let close = turn.closer();
        let workspace = workspace.clone();
        toggle.connect_clicked(move |_| {
            close();
            if let Some(pins) = pin::handle() {
                pins.toggle(workspace.clone());
            }
        });
    }
    // A click on the picture goes there, as on a pin.
    let click = gtk4::GestureClick::new();
    {
        let close = turn.closer();
        click.connect_released(move |_, _, _, _| {
            close();
            pin::go(&workspace);
        });
    }
    view.picture().add_controller(click);
    let content = view.widget().clone();
    turn.show(&content, view);
}

fn present(
    state: &State,
    button: &gtk4::Button,
    content: &impl IsA<gtk4::Widget>,
    keep: Box<dyn std::any::Any>,
) {
    // The bar's own popover chassis, so a peek looks like every other thing
    // that opens from the bar.
    let (popover, body) = popover::chassis(button);
    body.append(content);
    // The pointer on the card holds the peek open; leaving it starts the
    // grace, as leaving the button does.
    let motion = gtk4::EventControllerMotion::new();
    {
        let state = state.clone();
        motion.connect_enter(move |_, _, _| cancel_close(&state));
    }
    {
        let state = state.clone();
        motion.connect_leave(move |_| close_soon(&state));
    }
    body.add_controller(motion);
    // No grab: the pointer is still on the button, and the click that
    // switches must reach it.
    popover.set_autohide(false);
    popover.popup();

    let mut st = state.borrow_mut();
    st.popover = Some(popover);
    st.keep = Some(keep);
}

fn cancel_close(state: &State) {
    state.borrow().closing.cancel();
}

/// Close after the grace, unless the pointer comes back first.
fn close_soon(state: &State) {
    cancel_close(state);
    if state.borrow().popover.is_none() {
        return;
    }
    let state_c = state.clone();
    state
        .borrow()
        .closing
        .arm(Duration::from_millis(GRACE_MS), move || close(&state_c));
}

fn close(state: &State) {
    cancel_close(state);
    let (popover, keep) = {
        let mut st = state.borrow_mut();
        st.generation += 1;
        st.opening.cancel();
        (st.popover.take(), st.keep.take())
    };
    // The capture before the card it draws into.
    drop(keep);
    if let Some(popover) = popover {
        popover.popdown();
        // The chassis also unparents when the button dies; whichever runs
        // second finds nothing to do.
        if popover.parent().is_some() {
            popover.unparent();
        }
    }
}
