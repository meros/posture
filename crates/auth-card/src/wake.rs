//! Someone is at the machine: dark screens come back on, and the armed
//! fingerprint field breathes for a while and then holds still.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::Surface;

/// How long the armed field breathes after the reader arms, or after the
/// last key or pointer movement on any surface, before it holds still.
///
/// A whole number of `ui-field-armed` periods (2 s, field.css), counted from
/// the moment the loop starts, so the hold lands on the frame the still state
/// draws and the stop cannot be seen. Long enough that someone who sat down
/// sees the field ask for a finger; short of the idle manager's 30 s dim, so
/// the screen it dims is already still. Before this the loop ran for the
/// whole lock: a frame on every output at the refresh rate, about 250 wakeups
/// a second on two outputs, for a screen nobody was looking at.
const ARMED_BREATHES: Duration = Duration::from_secs(10);

/// The armed pulse's idle state, shared by every surface.
#[derive(Default)]
pub(super) struct Breath {
    /// Holding still now.
    pub(super) still: Cell<bool>,
    /// Input arrived during the current breathing window.
    input: Cell<bool>,
    /// The window's end, while breathing.
    timer: RefCell<Option<glib::SourceId>>,
}

impl Breath {
    pub(super) fn cancel(&self) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
    }
}

/// Breathe for one window from now on every surface, and keep breathing for
/// as long as each window saw input.
pub(super) fn breathe(inner: &Rc<RefCell<Vec<Surface>>>, breath: &Rc<Breath>) {
    breath.cancel();
    breath.input.set(false);
    if breath.still.replace(false) {
        for s in inner.borrow().iter() {
            s.field.set_fp_still(false);
        }
    }
    let (inner, weak) = (Rc::downgrade(inner), Rc::downgrade(breath));
    let id = glib::timeout_add_local(ARMED_BREATHES, move || {
        let (Some(inner), Some(breath)) = (inner.upgrade(), weak.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        // Whole windows only, so the hold stays on a cycle boundary.
        if breath.input.replace(false) {
            return glib::ControlFlow::Continue;
        }
        breath.timer.borrow_mut().take();
        breath.still.set(true);
        for s in inner.borrow().iter() {
            s.field.set_fp_still(true);
        }
        glib::ControlFlow::Break
    });
    *breath.timer.borrow_mut() = Some(id);
}

/// Someone touched a key or moved the pointer: wake a still pulse, or mark
/// the running window as seen.
pub(super) fn breath_input(inner: &std::rc::Weak<RefCell<Vec<Surface>>>, breath: &Rc<Breath>) {
    if !breath.still.get() {
        breath.input.set(true);
    } else if let Some(inner) = inner.upgrade() {
        breathe(&inner, breath);
    }
}

/// Powers dark screens on at any key or pointer activity, at most every two
/// seconds. The idle manager does it only when one of its timeouts had
/// expired; right after a lock, or after a sleep that was called off, none
/// has, and the first key would leave the screen dark.
#[derive(Default)]
pub(super) struct Wake {
    last: Cell<Option<Instant>>,
}

impl Wake {
    pub(super) fn poke(&self) {
        if self
            .last
            .get()
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.last.set(Some(Instant::now()));
        posture_base_core::spawn::spawn_work(posture_base_core::sway::power::wake, |result| {
            if let Err(e) = result {
                log::warn!("waking the screens: {e}");
            }
        });
    }
}

/// Whether a pointer motion is someone moving the mouse.
///
/// GTK sends a motion at the pointer's last place whenever the layout under
/// it changes, to refresh hover state: the clock does that every minute.
/// The compositor also sends one after `enter`. Neither is a person, and counting them as input powered the
/// blanked screens back on a minute after they went off, and kept the
/// fingerprint pulse breathing (and the compositor drawing) all night.
#[derive(Default)]
pub(super) struct PointerMoved {
    last: Cell<Option<(f64, f64)>>,
}

impl PointerMoved {
    /// Less than this in both directions is the same place.
    const SAME: f64 = 0.5;

    pub(super) fn entered(&self, x: f64, y: f64) {
        self.last.set(Some((x, y)));
    }

    pub(super) fn left(&self) {
        self.last.set(None);
    }

    /// Records the place and says whether the pointer got there by moving.
    pub(super) fn check(&self, x: f64, y: f64) -> bool {
        let moved = self
            .last
            .get()
            .is_none_or(|(lx, ly)| (x - lx).abs() >= Self::SAME || (y - ly).abs() >= Self::SAME);
        self.last.set(Some((x, y)));
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // GTK re-sends a motion at the pointer's last place whenever the card's
    // layout changes (the clock at every minute): that is
    // not someone at the machine, and it used to power the blanked screens
    // back on and keep the fingerprint pulse breathing all night.
    #[test]
    fn a_motion_where_the_pointer_already_is_is_not_input() {
        let moved = PointerMoved::default();
        moved.entered(300.0, 300.0);
        assert!(
            !moved.check(300.0, 300.0),
            "the compositor's motion after enter"
        );
        assert!(!moved.check(300.0, 300.0), "GTK's motion after a relayout");
        assert!(!moved.check(300.3, 299.8), "less than half a pixel");
        assert!(moved.check(305.0, 300.0), "the mouse moved");
        assert!(!moved.check(305.0, 300.0), "and stopped");
        assert!(moved.check(305.0, 290.0));
    }

    #[test]
    fn the_first_motion_without_an_enter_counts() {
        let moved = PointerMoved::default();
        assert!(moved.check(10.0, 10.0));
        assert!(!moved.check(10.0, 10.0));
    }

    #[test]
    fn leaving_forgets_the_place() {
        let moved = PointerMoved::default();
        moved.entered(10.0, 10.0);
        moved.left();
        assert!(
            moved.check(10.0, 10.0),
            "back over the card at the same place"
        );
    }
}
