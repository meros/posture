//! The shell's colours and its dark or light: the design system's first four
//! inputs, and whether the apps follow.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::schema::ThemeMode;
use posture_model::{store, store::Look};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};
use posture_tokens::{Accent, Contrast, Neutral};

use super::choices::{contrast_label, index_of, neutral_label};
use super::state::State;
use super::swatches::accent_swatch;

pub(super) struct AppearanceGroup {
    pub(super) root: gtk4::Box,
    mode: gtk4::DropDown,
    /// One swatch per accent, and the dot it draws, to repaint when the mode
    /// on screen moves.
    accents: Vec<(Accent, gtk4::ToggleButton, gtk4::DrawingArea)>,
    neutral: gtk4::DropDown,
    contrast: gtk4::DropDown,
    apps_follow: gtk4::Switch,
}

impl AppearanceGroup {
    pub(super) fn build() -> Self {
        let appearance = section_box(
            "Appearance",
            "The shell's colours and its dark or light. Everything follows within a second.",
        );
        let mode_labels: Vec<&str> = ThemeMode::ALL.iter().map(|m| m.label()).collect();
        let (mode_row, mode) = dropdown_row(
            "Mode",
            "Dark, light, or automatic: light by day and dark by night, as the Day and night group below sets them.",
            &mode_labels,
        );
        appearance.append(&mode_row);
        let swatches = posture_ui::ui::hbox(2);
        swatches.set_halign(gtk4::Align::Start);
        let mut accents = Vec::new();
        let mut first: Option<gtk4::ToggleButton> = None;
        for accent in Accent::ALL {
            let (button, dot) = accent_swatch(accent);
            match &first {
                Some(group) => button.set_group(Some(group)),
                None => first = Some(button.clone()),
            }
            swatches.append(&button);
            accents.push((accent, button, dot));
        }
        let accent_row = form::kind_row("Accent", &swatches);
        accent_row.set_tooltip_text(Some(
            "The one colour that means on, selected, or the primary action.",
        ));
        appearance.append(&accent_row);
        let neutral_labels: Vec<&str> = Neutral::ALL.iter().map(|n| neutral_label(*n)).collect();
        let (neutral_row, neutral) = dropdown_row(
            "Neutral",
            "The greys the glass, the text and the lines are drawn from.",
            &neutral_labels,
        );
        form::subtitle(&neutral_row, "The greys of glass, text and lines");
        appearance.append(&neutral_row);
        let contrast_labels: Vec<&str> = Contrast::ALL.iter().map(|c| contrast_label(*c)).collect();
        let (contrast_row, contrast) = dropdown_row(
            "Contrast",
            "High lifts the quieter text levels and the lines, and gives the glass more body.",
            &contrast_labels,
        );
        appearance.append(&contrast_row);
        let (apps_row, apps_follow) = form::switch_row(
            "Apps follow the shell's appearance",
            "Apps switch between dark and light with the shell, and take the nearest GNOME accent, high contrast and reduced motion from it. Off leaves the apps' own settings alone.",
            true,
        );
        form::subtitle(&apps_row, "Apps go dark and light too");
        appearance.append(&apps_row);

        Self {
            root: appearance,
            mode,
            accents,
            neutral,
            contrast,
            apps_follow,
        }
    }

    pub(super) fn show(&self, look: &Look) {
        self.mode.set_selected(index_of(&ThemeMode::ALL, look.mode));
        for (accent, button, dot) in &self.accents {
            button.set_active(*accent == look.accent);
            dot.queue_draw();
        }
        self.neutral
            .set_selected(index_of(&Neutral::ALL, look.neutral));
        self.contrast
            .set_selected(index_of(&Contrast::ALL, look.contrast));
        self.apps_follow.set_active(look.apps_follow);
    }

    pub(super) fn connect(&self, state: &Rc<State>) {
        {
            let after = state.clone();
            state.on_pick(&self.mode, &ThemeMode::ALL, move |mode| {
                store::edit::<Look>(|l| l.mode = mode);
                // The stylesheet follows on `theme::watch`'s next tick; the
                // dots show the accents in whichever mode that lands on.
                let state = after.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
                    for (_, _, dot) in &state.appearance.accents {
                        dot.queue_draw();
                    }
                });
            });
        }
        for (accent, button, _) in &self.accents {
            let state = state.clone();
            let accent = *accent;
            button.connect_toggled(move |b| {
                if state.updating.get() || !b.is_active() {
                    return;
                }
                store::edit::<Look>(|l| l.accent = accent);
                state.sync();
            });
        }
        state.on_pick(&self.neutral, &Neutral::ALL, |neutral| {
            store::edit::<Look>(|l| l.neutral = neutral);
        });
        state.on_pick(&self.contrast, &Contrast::ALL, |contrast| {
            store::edit::<Look>(|l| l.contrast = contrast);
        });
        state.on_switch(&self.apps_follow, |on| {
            store::edit::<Look>(|l| l.apps_follow = on);
        });
    }
}
