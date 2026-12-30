//! No motion here is no motion in Poise.
//!
//! When the shell stands still (the battery saver, Look → Motion = Off, or GTK's own
//! reduced-motion switch), `poise_reduced_motion on` lets the windows and workspaces stand still
//! too. `reset` gives back what the person's own config says, which may be `on`; `off` would win
//! over it. Half as long (Look → Motion = Reduced) is not told: Poise's times are the person's.
//!
//! Sent beside the borders (`super::sway`), and only where the compositor promises
//! `reduced_motion` (Poise's docs/PANELS.md): sway and an older Poise hear nothing.

use std::cell::Cell;

use posture_base_core::sway::features::{self, Features};
use posture_base_core::sway::ipc::OrderedQueue;
use posture_tokens::Inputs;

/// What Poise calls the promise to understand it.
pub(super) const FEATURE: &str = "reduced_motion";

/// What the compositor heard last.
#[derive(Default)]
pub(super) struct Told(Cell<Option<bool>>);

impl Told {
    /// What to send so that it knows whether the shell stands still, if it does not yet.
    pub(super) fn next(&self, features: &Features, still: bool) -> Option<&'static str> {
        if !features.has(FEATURE) || self.0.replace(Some(still)) == Some(still) {
            return None;
        }
        Some(if still {
            "poise_reduced_motion on"
        } else {
            "poise_reduced_motion reset"
        })
    }
}

thread_local! {
    static TOLD: Told = Told::default();
    /// In order: of two switches close together, the last one has to win.
    static QUEUE: OrderedQueue = OrderedQueue::new("reduced-motion");
}

/// Whether nothing moves with `inputs`, while GTK's own switch says `gtk`.
pub(super) fn stands_still(inputs: Inputs, gtk: bool) -> bool {
    inputs.motion == 0 || !gtk
}

/// Tell Poise, if it takes it and does not know yet.
pub(super) fn apply(inputs: Inputs) {
    match features::known() {
        Some(features) => send(&features, inputs),
        None => meet(),
    }
}

/// The same after a reload, which takes it back, or before anybody has asked.
pub(super) fn meet() {
    TOLD.with(|t| t.0.set(None));
    features::ask(|answer| {
        if let Some(features) = answer {
            send(&features, super::shown());
        }
    });
}

/// Follow GTK's own switch, which is not one of the theme's inputs.
pub(super) fn follow_gtk() {
    if let Some(settings) = gtk4::Settings::default() {
        settings.connect_gtk_enable_animations_notify(|_| apply(super::shown()));
    }
}

fn send(features: &Features, inputs: Inputs) {
    let still = stands_still(inputs, crate::anim::animations_enabled());
    if let Some(command) = TOLD.with(|t| t.next(features, still)) {
        QUEUE.with(|q| q.run_commands(vec![command.to_string()]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::inputs::{Saver, set_saver, shown};

    fn features(names: &[&str]) -> Features {
        Features::listing(names)
    }

    /// What is sent as the battery saver comes and goes.
    #[test]
    fn saving_sends_it_and_stopping_takes_it_back() {
        let (poise, told) = (features(&[FEATURE]), Told::default());
        let next = || told.next(&poise, stands_still(shown(), true));
        // At start too: the shell before this one may have ended while it saved.
        assert_eq!(next(), Some("poise_reduced_motion reset"));
        let saver = Saver {
            on: true,
            still: true,
            ..Saver::OFF
        };
        set_saver(saver);
        assert_eq!(next(), Some("poise_reduced_motion on"));
        assert_eq!(next(), None, "once");
        // "Stop animations" switched off while it saves.
        set_saver(Saver {
            still: false,
            ..saver
        });
        assert_eq!(next(), Some("poise_reduced_motion reset"));
        set_saver(saver);
        assert_eq!(next(), Some("poise_reduced_motion on"));
        set_saver(Saver::OFF);
        assert_eq!(next(), Some("poise_reduced_motion reset"));
    }

    #[test]
    fn it_follows_the_motion_setting_and_gtks_switch() {
        let motion = |motion| Inputs {
            motion,
            ..Inputs::default()
        };
        assert!(stands_still(motion(0), true));
        assert!(stands_still(motion(100), false));
        assert!(!stands_still(motion(50), true), "half as long still moves");
        assert!(!stands_still(motion(100), true));
    }

    /// Sway has no list, and an older Poise has one without it.
    #[test]
    fn a_compositor_without_it_hears_nothing() {
        for other in [Features::default(), features(&["part_styles"])] {
            let told = Told::default();
            assert_eq!(told.next(&other, true), None);
            // A build that takes it comes, and is told.
            assert!(told.next(&features(&[FEATURE]), true).is_some());
        }
    }
}
