//! The wallpaper: a grid to pick from, and what goes with the one picked.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::store;
use posture_model::store::{Look, WallpaperMode};
use posture_settings_kit::{
    form,
    form::{dropdown_row, section_box},
};
use posture_system::video_wallpaper::player;
use posture_system::wallpaper::candidates_dir;
use posture_ui::ui::Tone;

use super::choices::speed_label;
use super::state::State;

pub(super) struct WallpaperGroup {
    pub(super) root: gtk4::Box,
    pub(super) grid: gtk4::FlowBox,
    /// Shown while the folder of candidates has no picture in it.
    pub(super) empty: gtk4::Label,
    /// What plays and who decodes it, or why nothing does.
    pub(super) video: gtk4::Label,
    pub(super) show_all: gtk4::Button,
    browse: gtk4::Button,
    pub(super) mode: gtk4::DropDown,
    pub(super) speed: gtk4::DropDown,
    pub(super) speed_row: gtk4::Box,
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

        let folder = form::pretty_path(&candidates_dir());
        let plays = player().is_some();
        let kinds = if plays {
            "Pictures and videos"
        } else {
            "Pictures"
        };
        let empty = form::note(&format!("{kinds} in {folder} show up here."), Tone::Faint);
        empty.set_visible(false);
        group.append(&empty);
        let video = form::note("", Tone::Muted);
        video.set_visible(false);
        group.append(&video);

        let browse = form::action_button(
            "Browse…",
            &if plays {
                format!("Pick a picture or a video from anywhere. The grid shows {folder}.")
            } else {
                format!("Pick an image from anywhere. The grid shows {folder}.")
            },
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

        Self {
            root: group,
            grid,
            empty,
            video,
            show_all: show_all_button,
            browse,
            mode,
            speed,
            speed_row,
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
    filter.add_mime_type("image/*");
    if player().is_some() {
        filter.set_name(Some("Pictures and videos"));
        filter.add_mime_type("video/*");
    } else {
        filter.set_name(Some("Images"));
    }
    let filters = gio::ListStore::new::<gtk4::FileFilter>();
    filters.append(&filter);
    let dialog = gtk4::FileDialog::builder()
        .title("Choose a wallpaper")
        .modal(false)
        .filters(&filters)
        .build();
    // Not made yet on a new computer: the dialog then opens where it likes.
    let dir = candidates_dir();
    if dir.is_dir() {
        dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
    }
    let state = state.clone();
    dialog.open(
        None::<&gtk4::Window>,
        None::<&gio::Cancellable>,
        move |result| match result {
            Ok(file) => {
                if let Some(path) = file.path() {
                    state.pick_file(path);
                }
            }
            // Cancelled is the usual outcome and not worth a
            // line; anything else is.
            Err(e) if e.matches(gtk4::DialogError::Dismissed) => {}
            Err(e) => log::warn!("wallpaper: file dialog: {e}"),
        },
    );
}
