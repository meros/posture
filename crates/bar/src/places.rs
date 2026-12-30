//! Where on the screen the marks of put-away windows are, for a compositor
//! that lets a window go to its mark and come out of it (Poise's
//! `put_away_marks`, its docs/PANELS.md). Sway hears nothing.
//!
//! The marks move with everything left of them, and nothing tells of that.
//! So this looks after each frame that the bar draws anyway, and speaks once
//! the marks have stood still for a moment. A bar that draws nothing costs
//! nothing.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene::Rect};

use super::messages::{self, Messages};
use super::shelf;
use posture_base_core::spawn::Timeout;
use posture_base_core::sway::features;
use posture_base_core::sway::ipc::{OrderedQueue, SwayService};

/// What Poise calls the promise to understand it.
const FEATURE: &str = "put_away_marks";
/// A mark slides into its place; only where it stops is worth telling.
const STILL: Duration = Duration::from_millis(100);

thread_local! {
    /// In order: of two messages close together, the last one has to win.
    static QUEUE: OrderedQueue = OrderedQueue::new("put-away-marks");
}

/// The marks in one bar, in the coordinates of its window.
#[derive(Clone, Debug, PartialEq)]
pub struct Marks {
    /// Where the next window gets its mark.
    pub next: Rect,
    /// By container id.
    pub windows: Vec<(i64, Rect)>,
}

struct Places {
    bar: glib::WeakRef<gtk4::Window>,
    monitor: gdk::Monitor,
    output: String,
    shelf: shelf::Handle,
    messages: Rc<Messages>,
    chat: glib::WeakRef<gtk4::Box>,
    /// The compositor takes it.
    taken: Cell<bool>,
    seen: RefCell<Option<String>>,
    said: RefCell<Option<String>>,
    wait: Timeout,
}

/// Tell the compositor where the marks in `bar` are, for as long as it
/// lives. `chat` holds the chat marks, which put windows away too.
pub fn follow(
    bar: &gtk4::Window,
    monitor: &gdk::Monitor,
    shelf: shelf::Handle,
    (messages, chat): (&Rc<Messages>, &gtk4::Box),
    sway: &Rc<SwayService>,
) {
    let Some(output) = monitor.connector() else {
        return;
    };
    let places = Rc::new(Places {
        bar: bar.downgrade(),
        monitor: monitor.clone(),
        output: output.to_string(),
        shelf,
        messages: messages.clone(),
        chat: chat.downgrade(),
        taken: Cell::new(false),
        seen: RefCell::default(),
        said: RefCell::default(),
        wait: Timeout::default(),
    });
    let weak = Rc::downgrade(&places);
    bar.connect_realize(move |bar| {
        let weak = weak.clone();
        // The clock goes with the surface, and this with the clock.
        if let Some(clock) = bar.frame_clock() {
            clock.connect_after_paint(move |_| {
                if let Some(places) = weak.upgrade() {
                    places.look();
                }
            });
        }
    });
    // A reload can be another compositor, which has heard nothing.
    let reloads = Cell::new(None);
    let weak = Rc::downgrade(&places);
    let state = Rc::downgrade(sway);
    let meet = move || {
        let Some(sway) = state.upgrade() else { return };
        let now = Some(sway.snapshot().reloads);
        if reloads.replace(now) == now {
            return;
        }
        let weak = weak.clone();
        features::ask(move |answer| {
            if let Some(places) = weak.upgrade() {
                places.meet(answer.is_some_and(|f| f.has(FEATURE)));
            }
        });
    };
    meet();
    sway.changes().watch(bar, move |_| meet());
    bar.connect_destroy(move |_| {
        let _ = &places;
    });
}

impl Places {
    fn meet(self: &Rc<Self>, taken: bool) {
        self.taken.set(taken);
        self.seen.take();
        self.said.take();
        self.look();
    }

    fn look(self: &Rc<Self>) {
        if !self.taken.get() {
            return;
        }
        let Some(now) = self.command() else { return };
        if self.seen.borrow().as_ref() == Some(&now) {
            return;
        }
        self.seen.replace(Some(now));
        let weak = Rc::downgrade(self);
        self.wait.arm(STILL, move || {
            let Some(this) = weak.upgrade() else { return };
            let now = this.seen.borrow().clone();
            if let Some(command) = now.clone()
                && this.said.replace(now).as_ref() != Some(&command)
            {
                QUEUE.with(|q| q.run_commands(vec![command]));
            }
        });
    }

    /// What there is to say, or `None` while the bar is not on screen.
    fn command(&self) -> Option<String> {
        let bar = self.bar.upgrade().filter(|bar| bar.is_mapped())?;
        let mut marks = self.shelf.marks(&bar);
        if let (Some(marks), Some(chat)) = (&mut marks, self.chat.upgrade()) {
            for (con_id, client) in self.messages.reached_by() {
                if let Some(mark) = messages::mark_of(&chat, &client)
                    && let Some(at) = mark.compute_bounds(&bar)
                {
                    marks.windows.push((con_id, at));
                }
            }
        }
        // The bar is at the bottom, inset at its sides and below it.
        let below = super::INSET + bar.height();
        let top = self.monitor.geometry().height() - below;
        Some(command(&self.output, marks.as_ref(), (super::INSET, top)))
    }
}

/// The command that says where `marks` are on `output`, in a bar whose corner
/// is `at` there.
fn command(output: &str, marks: Option<&Marks>, at: (i32, i32)) -> String {
    let mut line = format!("poise_put_away_marks \"{output}\"");
    let Some(marks) = marks else {
        return line;
    };
    let mut add = |con_id: Option<i64>, r: &Rect| {
        if let Some(con_id) = con_id {
            let _ = write!(line, " {con_id}");
        }
        let (x, y) = (r.x().round() as i32 + at.0, r.y().round() as i32 + at.1);
        let (w, h) = (r.width().round().max(1.0), r.height().round().max(1.0));
        let _ = write!(line, " {x} {y} {w} {h}");
    };
    add(None, &marks.next);
    for (con_id, r) in &marks.windows {
        add(Some(*con_id), r);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_are_counted_from_the_corner_of_the_screen() {
        let marks = Marks {
            next: Rect::new(120.4, 7.0, 24.0, 24.0),
            windows: vec![(17, Rect::new(64.0, 7.0, 24.0, 24.0))],
        };
        assert_eq!(
            command("DP-1", Some(&marks), (4, 1038)),
            "poise_put_away_marks \"DP-1\" 124 1045 24 24 17 68 1045 24 24"
        );
        assert_eq!(
            command("DP-1", None, (4, 1038)),
            "poise_put_away_marks \"DP-1\""
        );
    }
}
