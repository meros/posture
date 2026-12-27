//! The pane's controls, filled from the settings, and what each edit does.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::schema::ThemeMode;
use posture_model::{
    store,
    store::{Daylight, Look, Motion, NightLight, NightSchedule, Tint, Wallpaper, WallpaperMode},
};
use posture_settings_kit::form;
use posture_system::wallpaper::{apply, candidates, video_for};
use posture_tokens::{Accent, Contrast, Neutral};
use posture_ui::theme::wallpaper::Sample;

use super::choices::{
    night_choice, on_battery_choices, on_battery_hint, on_battery_index, on_battery_label,
    speed_index,
};
use super::swatches::{Swatch, wallpaper_swatch};
use super::thumbs::{THUMB_H, THUMB_W, THUMBS_SHOWN, ThumbEntry, decode_thumb};

pub(super) struct State {
    pub(super) grid: gtk4::FlowBox,
    /// One thumbnail per path the grid shows, in grid order.
    pub(super) thumbs: RefCell<Vec<ThumbEntry>>,
    /// Which of the grid's images stand for a video (`video_for`), as the
    /// last scan off the main thread found them.
    pub(super) videos: RefCell<HashMap<PathBuf, bool>>,
    pub(super) mode: gtk4::DropDown,
    pub(super) theme_mode: gtk4::DropDown,
    /// One swatch per accent, and the dot it draws, to repaint when the mode
    /// on screen moves.
    pub(super) accents: Vec<(Accent, gtk4::ToggleButton, gtk4::DrawingArea)>,
    pub(super) neutral: gtk4::DropDown,
    pub(super) contrast: gtk4::DropDown,
    pub(super) motion: gtk4::DropDown,
    pub(super) launch_zoom: gtk4::Switch,
    pub(super) apps_follow: gtk4::Switch,
    pub(super) on_battery: gtk4::DropDown,
    pub(super) on_battery_row: gtk4::Box,
    /// Whether the On battery dropdown holds the choices for a video
    /// (`Some(true)`) or a still; `None` before the first sync.
    pub(super) on_battery_video: Cell<Option<bool>>,
    /// This machine has a battery; the On battery row is hidden until the
    /// worker that looks says so.
    pub(super) has_battery: Cell<bool>,
    pub(super) speed: gtk4::DropDown,
    pub(super) speed_row: gtk4::Box,
    pub(super) tint: gtk4::DropDown,
    /// The row offering the wallpaper's colours, shown while a tint is on
    /// and the wallpaper has been sampled.
    pub(super) colour_row: gtk4::Box,
    /// The swatches in it; rebuilt when the sample's hues move.
    pub(super) colour_box: gtk4::Box,
    /// The hues the swatches were built for, and each swatch with its dot.
    pub(super) colours: RefCell<(Vec<u16>, Vec<Swatch>)>,
    pub(super) night: gtk4::DropDown,
    /// Night light at night with no place to know when night is.
    pub(super) night_warning: gtk4::Label,
    pub(super) night_k: gtk4::Scale,
    pub(super) night_k_row: gtk4::Box,
    /// The token scales, for the strip to repaint.
    pub(super) strip: gtk4::DrawingArea,
    pub(super) status: gtk4::Label,
    /// Every thumbnail, or the first row of them.
    pub(super) show_all: Cell<bool>,
    pub(super) show_all_button: gtk4::Button,
    /// Read once from the compositor; `None` until it answers, and still
    /// `None` if the config sets no wallpaper.
    pub(super) system: RefCell<Option<Wallpaper>>,
    /// True while the controls are being set from the store, so their
    /// handlers do not write the same value straight back.
    pub(super) updating: Cell<bool>,
}

impl State {
    /// What is on the screen: the pick, or the system default.
    pub(super) fn shown(&self) -> Option<Wallpaper> {
        store::current()
            .wallpaper
            .or_else(|| self.system.borrow().clone())
    }

    pub(super) fn pick(self: &Rc<Self>, path: PathBuf) {
        // A new image's colours are ranked afresh: its primary first, not
        // whatever it has at the rank picked on the last one.
        if store::with(|s| s.look().tint_colour) != 0 {
            store::edit::<Look>(|l| l.tint_colour = 0);
        }
        let mode = self.shown().map(|w| w.mode).unwrap_or_default();
        self.set(Wallpaper { path, mode });
    }

    pub(super) fn set_mode(self: &Rc<Self>, mode: WallpaperMode) {
        let Some(current) = self.shown() else {
            return;
        };
        self.set(Wallpaper {
            path: current.path,
            mode,
        });
    }

    pub(super) fn set(self: &Rc<Self>, w: Wallpaper) {
        apply(&w);
        store::update(|s| s.wallpaper = Some(w));
        self.sync();
    }

    pub(super) fn reset(self: &Rc<Self>) {
        store::update(|s| s.wallpaper = None);
        store::reset::<Look>();
        store::reset::<NightLight>();
        store::reset::<Daylight>();
        match self.system.borrow().as_ref() {
            Some(system) => apply(system),
            // Nothing to put back: the config sets no wallpaper, so what is
            // on screen stays until the next reload.
            None => log::warn!("wallpaper: no system default to reset to"),
        }
        self.sync();
    }

    /// Bring the grid and the dropdown in line with the store.
    pub(super) fn sync(self: &Rc<Self>) {
        self.updating.set(true);
        let shown = self.shown();
        let settings = store::current();
        let overridden = settings.wallpaper.is_some()
            || settings.look.is_some()
            || settings.night_light.is_some()
            || settings.daylight.is_some();
        let look = settings.look();
        let theme_mode = ThemeMode::ALL.iter().position(|m| *m == look.mode);
        self.theme_mode.set_selected(theme_mode.unwrap_or(0) as u32);
        for (accent, button, dot) in &self.accents {
            button.set_active(*accent == look.accent);
            dot.queue_draw();
        }
        let neutral = Neutral::ALL.iter().position(|n| *n == look.neutral);
        self.neutral.set_selected(neutral.unwrap_or(0) as u32);
        let contrast = Contrast::ALL.iter().position(|c| *c == look.contrast);
        self.contrast.set_selected(contrast.unwrap_or(0) as u32);
        let motion = Motion::ALL
            .iter()
            .position(|m| *m == settings.look().motion);
        self.motion.set_selected(motion.unwrap_or(0) as u32);
        self.launch_zoom.set_active(settings.look().launch_zoom);
        self.apps_follow.set_active(settings.look().apps_follow);
        self.sync_video_rows();
        let tint = Tint::ALL.iter().position(|t| *t == settings.look().tint);
        self.tint.set_selected(tint.unwrap_or(0) as u32);
        let night = settings.night_light();
        self.night.set_selected(night_choice(night) as u32);
        self.night_k.set_value(f64::from(night.night_k));
        form::set_live(&[&self.night_k_row], night.enabled);
        self.sync_night_warning();
        // The stylesheet follows on `theme::watch`'s next tick, and a new
        // wallpaper's hue after the panel samples it; this paints what is on
        // screen now and `theme::observe` paints the rest when it lands.
        self.strip.queue_draw();
        self.sync_colours();
        let thumbs = self.thumbs.borrow();
        let picked = thumbs
            .iter()
            .position(|t| shown.as_ref().is_some_and(|w| w.path == t.path));
        for (i, thumb) in thumbs.iter().enumerate() {
            let selected = picked == Some(i);
            posture_ui::ui::set_selected(&thumb.button, selected);
            // The first row, the picked one in its last place when it is
            // further down, or all of them.
            let shown_here = self.show_all.get()
                || selected
                || i + 1 < THUMBS_SHOWN
                || (i + 1 == THUMBS_SHOWN && picked.is_none_or(|p| p < THUMBS_SHOWN));
            if let Some(child) = thumb.button.parent() {
                child.set_visible(shown_here);
            }
        }
        self.show_all_button
            .set_visible(thumbs.len() > THUMBS_SHOWN);
        self.show_all_button.set_label(&if self.show_all.get() {
            "Show fewer".to_string()
        } else {
            format!("Show all {}", thumbs.len())
        });
        drop(thumbs);
        if let Some(w) = &shown {
            let index = WallpaperMode::ALL.iter().position(|m| *m == w.mode);
            self.mode.set_selected(index.unwrap_or(0) as u32);
        }
        form::set_source(
            &self.status,
            overridden,
            "System default: the system's wallpaper, automatic mode in aqua on warm greys, full motion, day and night by the sun, night light at 3500 K",
        );
        self.updating.set(false);
    }

    /// The night light set to "At night" while nothing says when night is:
    /// by the sun, with no place picked. Day and night is edited in its own
    /// group, so this follows the store, not only this pane's edits.
    pub(super) fn sync_night_warning(&self) {
        let (night, daylight) = store::with(|s| (s.night_light(), s.daylight()));
        self.night_warning.set_visible(
            night.enabled
                && night.schedule == NightSchedule::Sun
                && !daylight.fixed_times
                && daylight.place().is_none(),
        );
    }

    /// The wallpaper on screen stands for a video, as far as the last scan
    /// knows.
    fn shows_video(&self) -> bool {
        self.shown()
            .is_some_and(|w| self.videos.borrow().get(&w.path).copied().unwrap_or(false))
    }

    /// The rows that depend on what the wallpaper is: the speed only for a
    /// video, On battery only on a machine with a battery and with only the
    /// choices that mean something for the wallpaper on screen. Called
    /// from [`Self::sync`], when a scan lands and when the settings move.
    pub(super) fn sync_video_rows(&self) {
        let was = self.updating.replace(true);
        let video = self.shows_video();
        let look = store::with(|s| s.look());
        self.speed_row.set_visible(video);
        self.speed
            .set_selected(speed_index(look.video_speed) as u32);
        self.on_battery_row.set_visible(self.has_battery.get());
        if self.on_battery_video.get() != Some(video) {
            let labels: Vec<&str> = on_battery_choices(video)
                .iter()
                .map(|o| on_battery_label(*o, video))
                .collect();
            self.on_battery
                .set_model(Some(&gtk4::StringList::new(&labels)));
            self.on_battery_row
                .set_tooltip_text(Some(on_battery_hint(video)));
            self.on_battery_video.set(Some(video));
        }
        self.on_battery
            .set_selected(on_battery_index(look.wallpaper_on_battery, video));
        self.updating.set(was);
    }

    /// Bring the wallpaper's colours in line with the last sample and the
    /// store: one swatch per colour the sample offers, the picked one
    /// selected. Called from [`Self::sync`] and whenever the stylesheet
    /// moves, which is also when a new sample lands.
    pub(super) fn sync_colours(self: &Rc<Self>) {
        let was = self.updating.replace(true);
        let look = store::with(|s| s.look());
        let sample: Option<Sample> = posture_ui::theme::wallpaper::read().and_then(|(s, _)| s);
        let hues = sample.as_ref().map(Sample::hues).unwrap_or_default();
        self.colour_row
            .set_visible(look.tint != Tint::Off && !hues.is_empty());
        let mut colours = self.colours.borrow_mut();
        if colours.0 != hues {
            posture_ui::ui::clear_children(&self.colour_box);
            colours.1.clear();
            if let Some(sample) = &sample {
                let mut first: Option<gtk4::ToggleButton> = None;
                for rank in 0..hues.len() {
                    let (button, dot) = wallpaper_swatch(sample.palette(rank), rank);
                    match &first {
                        Some(group) => button.set_group(Some(group)),
                        None => first = Some(button.clone()),
                    }
                    // Weak: the state owns the box this swatch sits in.
                    let state = Rc::downgrade(self);
                    button.connect_toggled(move |b| {
                        let Some(state) = state.upgrade() else { return };
                        if state.updating.get() || !b.is_active() {
                            return;
                        }
                        store::edit::<Look>(|l| l.tint_colour = rank as u8);
                        state.sync();
                    });
                    self.colour_box.append(&button);
                    colours.1.push((button, dot));
                }
            }
            colours.0 = hues;
        }
        // A rank this wallpaper does not have is its primary (`Sample::palette`).
        let picked = usize::from(look.tint_colour);
        let picked = if picked < colours.1.len() { picked } else { 0 };
        for (rank, (button, dot)) in colours.1.iter().enumerate() {
            button.set_active(rank == picked);
            dot.queue_draw();
        }
        self.updating.set(was);
    }

    /// Put the candidates, the pick and the system default in the grid,
    /// decoding thumbnails for any path not already there.
    pub(super) fn rescan(self: &Rc<Self>) {
        let mut wanted = candidates();
        for extra in [
            store::current().wallpaper.map(|w| w.path),
            self.system.borrow().as_ref().map(|w| w.path.clone()),
        ]
        .into_iter()
        .flatten()
        {
            if !wanted.contains(&extra) && extra.is_file() {
                wanted.push(extra);
            }
        }

        let known: Vec<PathBuf> = self
            .thumbs
            .borrow()
            .iter()
            .map(|t| t.path.clone())
            .collect();
        for path in &wanted {
            if known.contains(path) {
                continue;
            }
            self.add_thumb(path.clone());
        }
        self.sync();

        // Which of them stand for a video: a few file lookups each, so off
        // the main thread, and on every rescan so a video put beside a
        // still since is found.
        let state = self.clone();
        posture_base_core::spawn::spawn_work(
            move || {
                wanted
                    .into_iter()
                    .map(|p| {
                        let video = video_for(&p).is_some();
                        (p, video)
                    })
                    .collect::<Vec<_>>()
            },
            move |found| {
                *state.videos.borrow_mut() = found.into_iter().collect();
                state.sync_marks();
                state.sync_video_rows();
            },
        );
    }

    /// Show the video mark on each thumbnail whose image stands for one.
    fn sync_marks(&self) {
        let videos = self.videos.borrow();
        for thumb in self.thumbs.borrow().iter() {
            let video = videos.get(&thumb.path).copied().unwrap_or(false);
            thumb.mark.set_visible(video);
            let name = thumb
                .path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            thumb.button.set_tooltip_text(Some(&if video {
                format!("{name} — video wallpaper")
            } else {
                name
            }));
        }
    }

    fn add_thumb(self: &Rc<Self>, path: PathBuf) {
        let picture = gtk4::Picture::builder()
            .content_fit(gtk4::ContentFit::Cover)
            .width_request(THUMB_W)
            .height_request(THUMB_H)
            .hexpand(true)
            .halign(gtk4::Align::Fill)
            .build();
        let face = gtk4::Overlay::new();
        face.set_child(Some(&picture));
        let mark = posture_ui::ui::thumb_mark(posture_ui::ui::icons::MEDIA_PLAY, "Video wallpaper");
        mark.set_visible(false);
        face.add_overlay(&mark);
        let button = posture_ui::ui::pick_thumb(&face);
        button.set_tooltip_text(
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .as_deref(),
        );
        {
            // Weak: the state owns the grid this thumbnail sits in.
            let this = Rc::downgrade(self);
            let path = path.clone();
            button.connect_clicked(move |_| {
                let Some(this) = this.upgrade() else { return };
                if this.updating.get() {
                    return;
                }
                this.pick(path.clone());
            });
        }
        self.grid.append(&button);
        self.thumbs.borrow_mut().push(ThumbEntry {
            path: path.clone(),
            button,
            mark,
        });

        // Decoded at thumbnail size on a worker: a 4K JPEG is 33 MB as a
        // texture and a hundred milliseconds to decode, and there are
        // several of them. `from_file_at_scale` lets the loader downsample
        // as it decodes. A `Pixbuf` is not `Send`, so the worker hands back
        // its pixels and the texture is built here.
        // Weak: settings may be closed and dropped before the decode is
        // done, and the thumbnail is not worth keeping for it.
        let picture = picture.downgrade();
        posture_base_core::spawn::spawn_work(
            move || decode_thumb(&path),
            move |thumb| {
                if let (Some(thumb), Some(picture)) = (thumb, picture.upgrade()) {
                    picture.set_paintable(Some(&thumb.texture()));
                }
            },
        );
    }
}
