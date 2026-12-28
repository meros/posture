//! The wallpaper: a grid to pick from, and what goes with the one picked.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::store;
use posture_model::store::{Look, WallpaperMode};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};
use posture_system::wallpaper::candidates_dir;
use posture_ui::ui::Tone;

use super::choices::{NO_PLAYER, on_battery_choices, on_battery_hint, speed_label};
use super::state::State;

pub(super) struct WallpaperGroup {
    pub(super) root: gtk4::Box,
    pub(super) grid: gtk4::FlowBox,
    /// Shown while the folder of candidates has no picture in it.
    pub(super) empty: gtk4::Label,
    /// Shown over a video that nothing here can play.
    pub(super) no_player: gtk4::Label,
    pub(super) show_all: gtk4::Button,
    browse: gtk4::Button,
    pub(super) mode: gtk4::DropDown,
    pub(super) speed: gtk4::DropDown,
    pub(super) speed_row: gtk4::Box,
    pub(super) on_battery: gtk4::DropDown,
    pub(super) on_battery_row: gtk4::Box,
}

impl WallpaperGroup {
    pub(super) fn build() -> Self {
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

        let folder = candidates_dir()
            .map(|d| form::pretty_path(&d))
            .unwrap_or_else(|| "~/Pictures/wallpapers".into());
        let empty = form::note(&format!("Pictures in {folder} show up here."), Tone::Faint);
        empty.set_visible(false);
        group.append(&empty);
        let no_player = form::note(NO_PLAYER, Tone::Muted);
        no_player.set_visible(false);
        group.append(&no_player);

        let browse = form::action_button(
            "Browse…",
            &format!("Pick an image from anywhere. The grid shows {folder}."),
        );
        let show_all_button = form::action_button(
            "Show all",
            "Every picture in the folder, not only the first row.",
        );
        let more = posture_ui::ui::hbox(2);
        more.append(&show_all_button);
        more.append(&browse);
        let browse_row = form::kind_row("More pictures", &more);
        group.append(&browse_row);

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

        Self {
            root: group,
            grid,
            empty,
            no_player,
            show_all: show_all_button,
            browse,
            mode,
            speed,
            speed_row,
            on_battery,
            on_battery_row,
        }
    }

    pub(super) fn connect(&self, state: &Rc<State>) {
        {
            let state = state.clone();
            self.mode.connect_selected_notify(move |d| {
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
            self.show_all.connect_clicked(move |_| {
                state.show_all.set(!state.show_all.get());
                state.sync();
            });
        }
        {
            let state = state.clone();
            self.browse
                .connect_clicked(move |button| browse(button, &state));
        }
        {
            let state = state.clone();
            self.on_battery.connect_selected_notify(move |d| {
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
        // The panel's battery service gives the playing video the new speed
        // (`posture_ambient::wallpaper_battery`).
        state.on_pick(&self.speed, &Look::VIDEO_SPEEDS, |speed| {
            store::edit::<Look>(|l| l.video_speed = speed);
        });
    }
}

/// Ask for a picture from anywhere, and put it on the screen.
fn browse(button: &gtk4::Button, state: &Rc<State>) {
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
    // Not made yet on a new computer: the dialog then opens where it likes.
    if let Some(dir) = candidates_dir().filter(|d| d.is_dir()) {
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
}
