//! How much the shell moves.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::{
    store,
    store::{Look, Motion},
};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};

use super::choices::index_of;
use super::state::State;

pub(super) struct MotionGroup {
    pub(super) root: gtk4::Box,
    motion: gtk4::DropDown,
    launch_zoom: gtk4::Switch,
}

impl MotionGroup {
    pub(super) fn build() -> Self {
        let group = section_box(
            "Motion",
            "How much the shell animates. GTK's own reduced-motion switch still wins when it is set.",
        );
        let motion_labels: Vec<&str> = Motion::ALL.iter().map(|m| m.label()).collect();
        let (motion_row, motion) = dropdown_row(
            "Motion",
            "Full, half as long, or one frame. Read per animation, so it lands on the next one.",
            &motion_labels,
        );
        group.append(&motion_row);
        let (zoom_row, launch_zoom) = form::switch_row(
            "Launch zoom",
            "An app you start from the launcher grows out of its row.",
            false,
        );
        form::subtitle(&zoom_row, "Apps grow out of the launcher");
        // A compositor that says it has no such thing: a switch for nothing.
        zoom_row.set_visible(
            !posture_base_core::sway::features::known().is_some_and(|f| f.denies("handoff")),
        );
        group.append(&zoom_row);

        Self {
            root: group,
            motion,
            launch_zoom,
        }
    }

    pub(super) fn show(&self, look: &Look) {
        self.motion
            .set_selected(index_of(&Motion::ALL, look.motion));
        self.launch_zoom.set_active(look.launch_zoom);
    }

    pub(super) fn connect(&self, state: &Rc<State>) {
        state.on_pick(&self.motion, &Motion::ALL, |motion| {
            store::edit::<Look>(|l| l.motion = motion);
        });
        state.on_switch(&self.launch_zoom, |on| {
            store::edit::<Look>(|l| l.launch_zoom = on);
        });
    }
}
