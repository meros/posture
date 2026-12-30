//! The Look tab: the wallpaper, the colours it produces, and how much the
//! shell moves.
//!
//! Two sections on one tab, `wallpaper` and `look`, in four groups with one
//! footer. The wallpaper group is a picker over `wallpaper.rs`, which owns
//! setting and reading it back; the appearance group is the design system's
//! first four inputs (mode, accent, neutral, contrast; docs/internals/design-system.md §2),
//! which `theme::watch` turns into the stylesheet within a second; the theme
//! colour group is the wallpaper tint (another token input, §2.2), the
//! wallpaper's colours to take the accent from, and the token scales it
//! produces drawn below them; the motion group is one dropdown, read per
//! animation by `anim::duration` and scaled into the motion tokens.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_host::Host;
use posture_model::store;
use posture_settings_kit::form;
use posture_settings_kit::search::{Choice, Entry, row};
use posture_system::wallpaper::{apply, system_default};

mod appearance_group;
mod choices;
mod colour_group;
pub mod daylight_group;
pub mod location_map;
mod motion_group;
mod night_group;
mod state;
pub(crate) mod swatches;
mod terminal_group;
#[cfg(test)]
mod tests;
mod thumbs;
mod wallpaper_group;

use super::View;

use state::State;

pub struct LookPane {
    root: gtk4::Box,
    state: Rc<State>,
}

impl LookPane {
    pub fn new() -> Self {
        let root = form::pane();
        let reset = form::ResetButtons::new(
            "Put the system's wallpaper back, and the system's colours, motion, day and night, and night light.",
        );
        let (footer, status) = form::reset_footer(
            &reset,
            "The look, day and night, and the night light as a NixOS option, to make them the defaults of this computer.",
            &["look", "daylight", "night_light"],
        );

        let state = State::new(status);

        {
            let state = state.clone();
            let undone = state.clone();
            reset.connect(
                move || state.reset(),
                move || {
                    // The store has the wallpaper back; the screen has not.
                    if let Some(w) = undone.shown() {
                        apply(&w);
                    }
                    undone.sync();
                },
            );
        }
        {
            // A pick or a speed changed elsewhere (the CLI, a keybind)
            // reaches the rows that depend on it while the pane is open.
            // Tied to the pane's root, which the state's widgets sit under
            // but which the state does not hold.
            let weak = Rc::downgrade(&state);
            store::watch(&root, move |_| {
                if let Some(state) = weak.upgrade() {
                    state.sync_video_rows();
                    state.night.show_warning();
                }
            });
        }
        {
            let state = state.clone();
            posture_ui::theme::watch_reloads(&root, move |_| {
                state.colour.strip.queue_draw();
                state.sync_colours();
            });
        }

        // What is changed most first: the picture, the mode and accent, the
        // night light; then the finer colour, the motion, and the day and
        // night everything at night follows.
        root.append(&state.wallpaper.root);
        root.append(&state.appearance.root);
        root.append(&state.night.root);
        root.append(&state.colour.root);
        root.append(&state.terminals.root);
        root.append(&state.motion.root);
        root.append(&daylight_group::build());
        root.append(&footer);

        // Ask the compositor what the config shipped, then build the grid
        // once the answer is in so the system image gets a thumbnail too.
        {
            let state = state.clone();
            posture_base_core::spawn::spawn_work(system_default, move |system| {
                *state.system.borrow_mut() = system;
                state.rescan();
            });
        }

        LookPane { root, state }
    }
}

impl View for LookPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Pick up files added to the candidates directory since the pane was
    /// built, and re-mark the selection.
    fn refresh(&self) {
        self.state.rescan();
    }
}

/// This tab's rows as the launcher finds them (`search.rs`). A row added
/// to the tab gets a line here; the test there fails until it does.
#[rustfmt::skip]
pub const SEARCH: &[Entry] = &[
    row("Wallpaper", "", "The picture behind the windows, on every screen", &["wallpaper", "image", "output", "background", "background image", "desktop background", "bg", "picture", "photo"]),
    row("Wallpaper", "More pictures", "Every picture in the folder, or any picture or video", &["browse", "choose video", "any video", "choose image", "custom wallpaper", "file", "my picture", "show all"]),
    row("Wallpaper", "Scaling", "How the image meets the screen", &["fill", "fit", "stretch", "crop", "center", "centre", "tile"]),
    row("Wallpaper", "Video speed", "How fast the video wallpaper plays", &["video speed", "playback speed", "slow motion", "faster", "slower", "video wallpaper", "live wallpaper", "animated", "mpvpaper", "speed"]).keys(&["look.video_speed"]).slider("look.video_speed", 0.25, 2.0, 0.25, 2, "×"),
    row("Appearance", "Mode", "Dark, light, or by the sun", &["dark", "light", "dark mode", "light mode", "dark theme", "light theme", "theme", "night mode", "auto", "sunset"]).keys(&["look.mode"]).segmented("look.mode", &[Choice::new("Auto", "auto"), Choice::new("Dark", "dark"), Choice::new("Light", "light")]),
    row("Appearance", "Accent", "The colour of on, selected and primary", &["accent colour", "accent color", "colour", "color", "highlight colour", "highlight color"]).keys(&["look.accent"]).segmented("look.accent", &[Choice::new("Aqua", "aqua"), Choice::new("Ylw", "yellow"), Choice::new("Blue", "blue"), Choice::new("Prp", "purple"), Choice::new("Org", "orange"), Choice::new("Red", "red")]),
    row("Appearance", "Neutral", "The greys of the glass, the text and the lines", &["grey", "gray", "neutral colour", "palette"]).keys(&["look.neutral"]).segmented("look.neutral", &[Choice::new("Gruvbox", "gruvbox"), Choice::new("Slate", "slate"), Choice::new("Pure", "pure")]),
    row("Appearance", "Contrast", "Stronger text, lines and glass", &["high contrast", "accessibility", "a11y", "readability", "legibility"]).keys(&["look.contrast"]).segmented("look.contrast", &[Choice::new("Standard", "standard"), Choice::new("High", "high")]),
    row("Theme colour", "Tint", "The shell's colours from the wallpaper", &["tint", "material you", "dynamic colour", "dynamic color", "wallpaper colour", "wallpaper color", "hue", "colour", "color"]).keys(&["look.tint"]).segmented("look.tint", &[Choice::new("Off", "off"), Choice::new("Accents", "accents"), Choice::new("Full", "full")]),
    row("Theme colour", "Accent from", "Which of the wallpaper's colours is the accent", &["wallpaper accent", "palette", "second colour", "second color", "wallpaper colours", "wallpaper colors"]).keys(&["look.tint_colour"]),
    row("Motion", "Motion", "Full, half or no animation", &["animation", "animations", "reduced motion", "reduce motion", "speed", "effects", "transitions"]).keys(&["look.motion"]).segmented("look.motion", &[Choice::new("Full", "full"), Choice::new("Half", "reduced"), Choice::new("Off", "off")]),
    row("Motion", "Launch zoom", "Apps grow out of their launcher row", &["open animation", "handoff"]).keys(&["look.launch_zoom"]).toggle("look.launch_zoom"),
    row("Day and night", "Fixed times", "Day and night at set clock times instead of by the sun", &["schedule", "clock times", "time", "manual", "set time"]).keys(&["daylight.fixed_times"]).toggle("daylight.fixed_times"),
    row("Day and night", "Day from", "When the day starts", &["morning", "sunrise time", "light from", "start"]).keys(&["daylight.day_from_h", "daylight.day_from_m"]),
    row("Day and night", "Night from", "When the night starts", &["evening", "sunset time", "dark from", "bedtime"]).keys(&["daylight.night_from_h", "daylight.night_from_m"]),
    row("Day and night", "Place", "Where you are, picked on a map, for sunrise and sunset", &["location", "map", "city", "coordinates", "latitude", "longitude", "where", "gps"]).keys(&["daylight.latitude", "daylight.longitude"]),
    row("Day and night", "Sunrise", "Move the morning switch earlier or later", &["sunrise offset", "dawn", "morning", "offset", "earlier", "later"]).keys(&["daylight.sunrise_offset_m"]),
    row("Day and night", "Sunset", "Move the evening switch earlier or later", &["sunset offset", "dusk", "evening", "offset", "earlier", "later"]).keys(&["daylight.sunset_offset_m"]),
    row("Day and night", "Today", "When the mode switches today", &["sunrise", "sunset", "when dark", "when light"]),
    row("Night light", "Night light", "A warmer screen after dark", &["night", "night light", "nightlight", "night shift", "blue light", "warm", "gamma", "redshift", "gammastep", "evening"]).keys(&["night_light.enabled", "night_light.schedule"]).toggle("night_light.enabled"),
    row("Night light", "Night warmth", "How warm the night gets, in kelvin", &["colour temperature", "color temperature", "temperature", "kelvin", "warmth", "warm"]).keys(&["night_light.night_k"]).slider("night_light.night_k", 1700.0, 6500.0, 100.0, 0, " K"),
    row("Appearance", "Apps follow the shell's appearance", "Apps switch dark and light with the shell", &["dark mode apps", "light mode apps", "gtk theme", "color scheme", "portal", "libadwaita", "prefer dark"]).keys(&["look.apps_follow"]).toggle("look.apps_follow"),
    row("Terminal colours", "Alacritty", "Takes the shell's colours, with one line in its config", TERMINAL).keys(&["look.colours_alacritty"]).toggle("look.colours_alacritty").called("Alacritty colours"),
    row("Terminal colours", "foot", "Takes the shell's colours, with one line in its config", TERMINAL).keys(&["look.colours_foot"]).toggle("look.colours_foot").called("foot colours"),
    row("Terminal colours", "Ghostty", "Takes the shell's colours, with one line in its config", TERMINAL).keys(&["look.colours_ghostty"]).toggle("look.colours_ghostty").called("Ghostty colours"),
    row("Terminal colours", "kitty", "Takes the shell's colours, with one line in its config", TERMINAL).keys(&["look.colours_kitty"]).toggle("look.colours_kitty").called("kitty colours"),
];

const TERMINAL: &[&str] = &[
    "terminal colours",
    "terminal colors",
    "terminal theme",
    "palette",
    "ansi",
    "color scheme",
];

/// [`SEARCH`] without the rows `host` does not have.
pub fn search(host: Host) -> &'static [Entry] {
    posture_settings_kit::search::only(SEARCH, |e| host.video_wallpaper || e.title != "Video speed")
}
