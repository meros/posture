//! The night light: when, and how warm.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::{
    store,
    store::{NightLight, NightSchedule},
};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};

use super::choices::{NIGHT_CHOICES, night_choice};
use super::state::State;

pub(super) struct NightGroup {
    pub(super) root: gtk4::Box,
    night: gtk4::DropDown,
    /// Night light at night with no place to know when night is.
    warning: gtk4::Label,
    warmth: gtk4::Scale,
    warmth_row: gtk4::Box,
}

impl NightGroup {
    pub(super) fn build() -> Self {
        let night_box = section_box(
            "Night light",
            "Warms every screen at night, by the same day and night the automatic mode follows. The Helm's Displays page has the same switch.",
        );
        let (night_row, night) = dropdown_row(
            "Night light",
            "At night warms across the dusk and cools across the dawn the Day and night group sets.",
            &NIGHT_CHOICES,
        );
        night_box.append(&night_row);
        let warning = form::note(
            "No place is set in Day and night below, so night never comes and the night light stays off. Pick your place on the map, or use fixed times.",
            posture_ui::ui::Tone::Warning,
        );
        warning.set_visible(false);
        night_box.append(&warning);
        let (warmth_row, warmth) = form::scale_row(
            "Night warmth",
            "The night's colour temperature. Lower is warmer; 6500 K is no change.",
            (
                f64::from(NightLight::MIN_K),
                f64::from(NightLight::DAY_K),
                100.0,
            ),
            |k| format!("{k:.0} K"),
        );
        night_box.append(&warmth_row);
        form::dependent(&[&warmth_row]);

        Self {
            root: night_box,
            night,
            warning,
            warmth,
            warmth_row,
        }
    }

    pub(super) fn show(&self, night: NightLight) {
        self.night.set_selected(night_choice(night) as u32);
        self.warmth.set_value(f64::from(night.night_k));
        form::set_live(&[&self.warmth_row], night.enabled);
        self.show_warning();
    }

    /// The night light set to "At night" while nothing says when night is:
    /// by the sun, with no place picked. Day and night is edited in its own
    /// group, so this follows the store, not only this pane's edits.
    pub(super) fn show_warning(&self) {
        let (night, daylight) = store::with(|s| (s.night_light(), s.daylight()));
        self.warning.set_visible(
            night.enabled
                && night.schedule == NightSchedule::Sun
                && !daylight.fixed_times
                && daylight.place().is_none(),
        );
    }

    pub(super) fn connect(&self, state: &Rc<State>) {
        {
            let state = state.clone();
            self.night.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let choice = d.selected() as usize;
                store::edit::<NightLight>(|n| {
                    n.enabled = choice != 0;
                    if choice != 0 {
                        n.schedule = if choice == 2 {
                            NightSchedule::Always
                        } else {
                            NightSchedule::Sun
                        };
                    }
                });
                state.sync();
            });
        }
        {
            let state = state.clone();
            self.warmth.connect_value_changed(move |s| {
                if state.updating.get() {
                    return;
                }
                let k = ((s.value() / 100.0).round() * 100.0) as u32;
                store::edit::<NightLight>(|n| n.night_k = k);
            });
        }
    }
}
