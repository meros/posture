//! The Look tab: the wallpaper, the colours it produces, and how much the
//! shell moves.
//!
//! Two sections on one tab, `wallpaper` and `look`, in four groups with one
//! footer. The wallpaper group is a picker over `wallpaper.rs`, which owns
//! setting and reading it back; the appearance group is the design system's
//! first four inputs (mode, accent, neutral, contrast; docs/design-system.md §2),
//! which `theme::watch` turns into the stylesheet within a second; the theme
//! colour group is the wallpaper tint (another token input, §2.2), the
//! wallpaper's colours to take the accent from, and the token scales it
//! produces drawn below them; the motion group is one dropdown, read per
//! animation by `anim::duration` and scaled into the motion tokens.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::schema::ThemeMode;
use posture_model::{
    store,
    store::{Look, Motion, NightLight, NightSchedule, Tint, Wallpaper, WallpaperMode},
};
use posture_settings_kit::search::{Choice, Entry, row};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};
use posture_system::wallpaper::{apply, candidates_dir, system_default};
use posture_tokens::{Accent, Contrast, Neutral};

mod choices;
pub mod daylight_group;
pub mod location_map;
mod state;
mod swatches;
#[cfg(test)]
mod tests;
mod thumbs;

use super::View;

use choices::{
    NIGHT_CHOICES, contrast_label, neutral_label, on_battery_choices, on_battery_hint, speed_label,
};
use state::State;
use swatches::{accent_swatch, swatch_strip};

pub struct LookPane {
    root: gtk4::Box,
    state: Rc<State>,
}

impl LookPane {
    pub fn new() -> Self {
        let root = form::pane();

        let group = section_box(
            "Wallpaper",
            "Applied to every output at once. The lock screen shows the same image; the greeter has its own.",
        );

        let grid = gtk4::FlowBox::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .selection_mode(gtk4::SelectionMode::None)
            // Three or four thumbnails per row: the pictures shrink to the
            // column (the pixbuf is decoded at 2x for HiDPI, so its natural
            // width would otherwise wrap the third onto a line of its own).
            .min_children_per_line(4)
            .max_children_per_line(4)
            .row_spacing(posture_tokens::space(2) as u32)
            .column_spacing(posture_tokens::space(2) as u32)
            .homogeneous(true)
            .build();
        grid.add_css_class("settings-presets");
        group.append(&grid);

        let mode_labels: Vec<&str> = WallpaperMode::ALL.iter().map(|m| m.label()).collect();
        let (mode_row, mode) = dropdown_row(
            "Scaling",
            "How the image meets the output's aspect ratio.",
            &mode_labels,
        );
        group.append(&mode_row);
        let speed_labels: Vec<String> =
            Look::VIDEO_SPEEDS.iter().map(|s| speed_label(*s)).collect();
        let speed_labels: Vec<&str> = speed_labels.iter().map(String::as_str).collect();
        let (speed_row, speed) = dropdown_row(
            "Video speed",
            "How fast the animated wallpaper plays, as a multiple of the video's own speed. Changes the playing video at once.",
            &speed_labels,
        );
        speed_row.set_visible(false);
        group.append(&speed_row);
        // Filled for the wallpaper on screen by `sync_video_rows`.
        let (on_battery_row, on_battery) = dropdown_row("On battery", on_battery_hint(true), &[]);
        on_battery_row.set_visible(false);
        group.append(&on_battery_row);

        let appearance = section_box(
            "Appearance",
            "The shell's colours and its dark or light. Everything follows within a second.",
        );
        let mode_labels: Vec<&str> = ThemeMode::ALL.iter().map(|m| m.label()).collect();
        let (theme_mode_row, theme_mode) = dropdown_row(
            "Mode",
            "Dark, light, or automatic: light by day and dark by night, as the Day and night group below sets them.",
            &mode_labels,
        );
        appearance.append(&theme_mode_row);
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

        let look = section_box(
            "Motion",
            "How much the shell animates. GTK's own reduced-motion switch still wins when it is set.",
        );
        let motion_labels: Vec<&str> = Motion::ALL.iter().map(|m| m.label()).collect();
        let (motion_row, motion) = dropdown_row(
            "Motion",
            "Full, half as long, or one frame. Read per animation, so it lands on the next one.",
            &motion_labels,
        );
        look.append(&motion_row);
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
        look.append(&zoom_row);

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
        let night_warning = form::note(
            "No place is set in Day and night below, so night never comes and the night light stays off. Pick your place on the map, or use fixed times.",
            posture_ui::ui::Tone::Warning,
        );
        night_warning.set_visible(false);
        night_box.append(&night_warning);
        let (night_k_row, night_k) = form::scale_row(
            "Night warmth",
            "The night's colour temperature. Lower is warmer; 6500 K is no change.",
            (
                f64::from(NightLight::MIN_K),
                f64::from(NightLight::DAY_K),
                100.0,
            ),
            |k| format!("{k:.0} K"),
        );
        night_box.append(&night_k_row);
        form::dependent(&[&night_k_row]);

        let browse = form::action_button(
            "Browse…",
            &format!(
                "Pick an image from anywhere. The grid shows {}.",
                candidates_dir()
                    .map(|d| form::pretty_path(&d))
                    .unwrap_or_else(|| "~/Pictures/wallpapers".into())
            ),
        );
        // Beside the grid it adds to, not in the footer five groups away.
        let show_all_button = form::action_button(
            "Show all",
            "Every picture in the folder, not only the first row.",
        );
        let more = posture_ui::ui::hbox(2);
        more.append(&show_all_button);
        more.append(&browse);
        let browse_row = form::kind_row("More pictures", &more);
        group.insert_child_after(&browse_row, Some(&grid));
        let reset = form::ResetButtons::new(
            "Put the system's wallpaper back, and the system's colours, motion, day and night, and night light.",
        );
        let (footer, status) = form::reset_footer(
            &reset,
            "The look, day and night, and night light sections as theme/settings.nix holds them.",
            &["look", "daylight", "night_light"],
        );

        let state = Rc::new(State {
            grid: grid.clone(),
            thumbs: RefCell::new(Vec::new()),
            videos: RefCell::new(HashMap::new()),
            mode: mode.clone(),
            theme_mode: theme_mode.clone(),
            accents,
            neutral: neutral.clone(),
            contrast: contrast.clone(),
            motion: motion.clone(),
            launch_zoom: launch_zoom.clone(),
            apps_follow: apps_follow.clone(),
            on_battery: on_battery.clone(),
            on_battery_row: on_battery_row.clone(),
            on_battery_video: Cell::new(None),
            has_battery: Cell::new(false),
            speed: speed.clone(),
            speed_row: speed_row.clone(),
            tint: tint.clone(),
            colour_row: colour_row.clone(),
            colour_box: colour_box.clone(),
            colours: RefCell::new((Vec::new(), Vec::new())),
            night: night.clone(),
            night_warning,
            night_k: night_k.clone(),
            night_k_row: night_k_row.clone(),
            strip: strip.clone(),
            status: status.clone(),
            show_all: Cell::new(false),
            show_all_button: show_all_button.clone(),
            system: RefCell::new(None),
            updating: Cell::new(false),
        });

        {
            let state = state.clone();
            mode.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                if let Some(mode) = WallpaperMode::ALL.get(d.selected() as usize).copied() {
                    state.set_mode(mode);
                }
            });
        }

        {
            let state = state.clone();
            show_all_button.connect_clicked(move |_| {
                state.show_all.set(!state.show_all.get());
                state.sync();
            });
        }
        {
            let state = state.clone();
            browse.connect_clicked(move |button| {
                // The panel is a keyboard-exclusive overlay: a dialog opened
                // under it could not be typed into or clicked. Hide the panel
                // first, as the screenshot actions do; `Panel::toggle` heals
                // the reveal state when it is next opened.
                if let Some(window) = button.root().and_downcast::<gtk4::Window>() {
                    window.set_visible(false);
                }
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("Images"));
                filter.add_mime_type("image/*");
                let filters = gio::ListStore::new::<gtk4::FileFilter>();
                filters.append(&filter);
                let dialog = gtk4::FileDialog::builder()
                    .title("Choose a wallpaper")
                    .modal(false)
                    .filters(&filters)
                    .build();
                if let Some(dir) = candidates_dir() {
                    dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
                }
                let state = state.clone();
                dialog.open(
                    None::<&gtk4::Window>,
                    None::<&gio::Cancellable>,
                    move |result| match result {
                        Ok(file) => {
                            if let Some(path) = file.path() {
                                state.pick(path);
                                state.rescan();
                            }
                        }
                        // Cancelled is the usual outcome and not worth a
                        // line; anything else is.
                        Err(e) if e.matches(gtk4::DialogError::Dismissed) => {}
                        Err(e) => log::warn!("wallpaper: file dialog: {e}"),
                    },
                );
            });
        }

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
            let state = state.clone();
            theme_mode.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let Some(mode) = ThemeMode::ALL.get(d.selected() as usize).copied() else {
                    return;
                };
                store::edit::<Look>(|l| l.mode = mode);
                state.sync();
                // The stylesheet follows on `theme::watch`'s next tick; the
                // dots show the accents in whichever mode that lands on.
                let state = state.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
                    for (_, _, dot) in &state.accents {
                        dot.queue_draw();
                    }
                });
            });
        }
        for (accent, button, _) in &state.accents {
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
        {
            let state = state.clone();
            neutral.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let Some(neutral) = Neutral::ALL.get(d.selected() as usize).copied() else {
                    return;
                };
                store::edit::<Look>(|l| l.neutral = neutral);
                state.sync();
            });
        }
        {
            let state = state.clone();
            contrast.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let Some(contrast) = Contrast::ALL.get(d.selected() as usize).copied() else {
                    return;
                };
                store::edit::<Look>(|l| l.contrast = contrast);
                state.sync();
            });
        }
        {
            let state = state.clone();
            night.connect_selected_notify(move |d| {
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
            night_k.connect_value_changed(move |s| {
                if state.updating.get() {
                    return;
                }
                let k = ((s.value() / 100.0).round() * 100.0) as u32;
                store::edit::<NightLight>(|n| n.night_k = k);
            });
        }
        {
            let state = state.clone();
            motion.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let Some(motion) = Motion::ALL.get(d.selected() as usize).copied() else {
                    return;
                };
                store::edit::<Look>(|l| l.motion = motion);
                state.sync();
            });
        }
        {
            let state = state.clone();
            launch_zoom.connect_active_notify(move |s| {
                if state.updating.get() {
                    return;
                }
                let on = s.is_active();
                store::edit::<Look>(|l| l.launch_zoom = on);
                state.sync();
            });
        }
        {
            let state = state.clone();
            apps_follow.connect_active_notify(move |s| {
                if state.updating.get() {
                    return;
                }
                let on = s.is_active();
                store::edit::<Look>(|l| l.apps_follow = on);
                state.sync();
            });
        }
        {
            let state = state.clone();
            on_battery.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let video = state.on_battery_video.get().unwrap_or(true);
                let Some(choice) = on_battery_choices(video)
                    .get(d.selected() as usize)
                    .copied()
                else {
                    return;
                };
                store::edit::<Look>(|l| l.wallpaper_on_battery = choice);
                state.sync();
            });
        }
        {
            let state = state.clone();
            speed.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let Some(speed) = Look::VIDEO_SPEEDS.get(d.selected() as usize).copied() else {
                    return;
                };
                // The panel's battery service gives the playing video the
                // new speed (`posture_ambient::wallpaper_battery`).
                store::edit::<Look>(|l| l.video_speed = speed);
                state.sync();
            });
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
                    state.sync_night_warning();
                }
            });
        }
        {
            let state = state.clone();
            tint.connect_selected_notify(move |d| {
                if state.updating.get() {
                    return;
                }
                let Some(tint) = Tint::ALL.get(d.selected() as usize).copied() else {
                    return;
                };
                // The panel is watching the store and samples the wallpaper
                // (`theme::wallpaper::follow_settings`); this only records
                // the choice. In `posture settings`, which has no panel,
                // the strip stays on the scales the pane started with and
                // the running panel repaints its own.
                store::edit::<Look>(|l| l.tint = tint);
                state.sync();
            });
        }
        {
            let state = state.clone();
            posture_ui::theme::watch_reloads(&root, move |_| {
                state.strip.queue_draw();
                state.sync_colours();
            });
        }

        // What is changed most first: the picture, the mode and accent, the
        // night light; then the finer colour, the motion, and the day and
        // night everything at night follows.
        root.append(&group);
        root.append(&appearance);
        root.append(&night_box);
        root.append(&theme);
        root.append(&look);
        root.append(&crate::panes::look::daylight_group::build());
        root.append(&footer);

        // Ask the compositor what the config shipped, then build the grid
        // once the answer is in so the system image gets a thumbnail too;
        // and whether there is a battery for On battery to be about.
        {
            let state = state.clone();
            posture_base_core::spawn::spawn_work(
                || {
                    let battery = posture_system::power::find_battery_path().is_some();
                    (system_default(), battery)
                },
                move |(system, battery)| {
                    *state.system.borrow_mut() = system;
                    state.has_battery.set(battery);
                    state.rescan();
                },
            );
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
    row("Wallpaper", "", "The image behind every output", &["wallpaper", "background", "background image", "desktop background", "bg", "picture", "photo"]),
    row("Wallpaper", "More pictures", "Every picture in the folder, or any image", &["browse", "choose image", "custom wallpaper", "file", "my picture", "show all"]),
    row("Wallpaper", "Scaling", "How the image meets the screen", &["fill", "fit", "stretch", "crop", "center", "centre", "tile"]),
    row("Wallpaper", "Video speed", "How fast the video wallpaper plays", &["video speed", "playback speed", "slow motion", "faster", "slower", "video wallpaper", "live wallpaper", "animated", "mpvpaper", "speed"]).keys(&["look.video_speed"]).slider("look.video_speed", 0.25, 2.0, 0.25, 2, "×"),
    row("Wallpaper", "On battery", "Keep the video wallpaper playing, slow it to a stop, or go black and dark", &["battery", "video wallpaper", "live wallpaper", "animated", "animation", "mpvpaper", "power saving", "pause", "black", "black background", "dark mode on battery", "stop"]).keys(&["look.wallpaper_on_battery"]).segmented("look.wallpaper_on_battery", &[Choice::new("Keep", "keep"), Choice::new("Pause", "pause"), Choice::new("Black", "black")]),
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
];
