//! The colours taken from the wallpaper, and the scales they give.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::{
    store,
    store::{Look, Tint},
};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};

use super::choices::index_of;
use super::state::State;
use super::swatches::swatch_strip;

pub(super) struct ColourGroup {
    pub(super) root: gtk4::Box,
    tint: gtk4::DropDown,
    /// The row offering the wallpaper's colours, shown while a tint is on
    /// and the wallpaper has been sampled.
    pub(super) colour_row: gtk4::Box,
    /// The swatches in it; rebuilt when the sample's hues move.
    pub(super) colour_box: gtk4::Box,
    /// The token scales, for the strip to repaint.
    pub(super) strip: gtk4::DrawingArea,
}

impl ColourGroup {
    pub(super) fn build() -> Self {
        let theme = section_box(
            "Theme colour",
            "Take the shell's colours from the wallpaper. Only the hue moves, so \
             text stays as easy to read whatever the image is. Below: the \
             greys and the accent shades the shell is drawn from.",
        );
        let tint_labels: Vec<&str> = Tint::ALL.iter().map(|t| t.label()).collect();
        let (tint_row, tint) = dropdown_row(
            "Tint",
            "Off keeps the shipped colours. Accents gives the accent one of \
             the wallpaper's colours, picked below, and turns the app colours \
             toward the others. Full tints the greys and the glass too. Red \
             stays red either way.",
            &tint_labels,
        );
        form::subtitle(&tint_row, "Colours from the wallpaper");
        theme.append(&tint_row);
        let colour_box = posture_ui::ui::hbox(2);
        colour_box.set_halign(gtk4::Align::Start);
        let colour_row = form::kind_row("Accent from", &colour_box);
        colour_row.set_tooltip_text(Some(
            "The wallpaper's distinct colours, the main one first. The one \
             picked is the accent; the others turn the app colours with it. \
             The accent above still sets how bright it is.",
        ));
        colour_row.set_visible(false);
        theme.append(&colour_row);
        let strip = swatch_strip();
        theme.append(&strip);

        Self {
            root: theme,
            tint,
            colour_row,
            colour_box,
            strip,
        }
    }

    pub(super) fn show(&self, look: &Look) {
        self.tint.set_selected(index_of(&Tint::ALL, look.tint));
        // The stylesheet follows on `theme::watch`'s next tick, and a new
        // wallpaper's hue after the panel samples it; this paints what is on
        // screen now and `theme::observe` paints the rest when it lands.
        self.strip.queue_draw();
    }

    pub(super) fn connect(&self, state: &Rc<State>) {
        // The panel is watching the store and samples the wallpaper
        // (`theme::wallpaper::follow_settings`); this only records the
        // choice. In `posture settings`, which has no panel, the strip stays
        // on the scales the pane started with and the running panel repaints
        // its own.
        state.on_pick(&self.tint, &Tint::ALL, |tint| {
            store::edit::<Look>(|l| l.tint = tint);
        });
    }
}
