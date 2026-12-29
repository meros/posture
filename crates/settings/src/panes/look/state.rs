//! The pane's controls, filled from the settings, and what each edit does.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_host::Host;
use posture_model::wallpaper::is_image;
use posture_model::{
    store,
    store::{Daylight, Look, NightLight, Tint, Wallpaper, WallpaperMode},
};
use posture_settings_kit::form;
use posture_system::wallpaper::{apply, candidates, video_for};
use posture_system::{video_still, video_wallpaper};
use posture_ui::theme::wallpaper::Sample;
use posture_ui::ui::Tone;

use super::appearance_group::AppearanceGroup;
use super::choices::{NO_PLAYER, index_of, playing_line, speed_index, thumb_hint};
use super::colour_group::ColourGroup;
use super::motion_group::MotionGroup;
use super::night_group::NightGroup;
use super::swatches::{Swatch, wallpaper_swatch};
use posture_ui::thumbnail::Thumbnail;

use super::terminal_group::TerminalGroup;
use super::thumbs::{THUMB_H, THUMB_W, THUMBS_SHOWN, ThumbEntry};
use super::wallpaper_group::WallpaperGroup;

pub(super) struct State {
    pub(super) wallpaper: WallpaperGroup,
    pub(super) appearance: AppearanceGroup,
    pub(super) night: NightGroup,
    pub(super) colour: ColourGroup,
    pub(super) terminals: TerminalGroup,
    pub(super) motion: MotionGroup,
    pub(super) status: gtk4::Label,
    /// One thumbnail per path the grid shows, in grid order.
    thumbs: RefCell<Vec<ThumbEntry>>,
    /// The video that each of the grid's images stands for, by its name, as
    /// the last scan off the main thread found them.
    videos: RefCell<HashMap<PathBuf, Option<String>>>,
    /// The still whose video [`Self::ask_player`] asked about last.
    asked: RefCell<Option<PathBuf>>,
    /// Every thumbnail, or the first row of them.
    pub(super) show_all: Cell<bool>,
    /// This Posture has the player of video wallpapers, as the last scan found it.
    player: Cell<bool>,
    /// The hues the swatches were built for, and each swatch with its dot.
    colours: RefCell<(Vec<u16>, Vec<Swatch>)>,
    /// Read once from the compositor; `None` until it answers, and still
    /// `None` if the config sets no wallpaper.
    pub(super) system: RefCell<Option<Wallpaper>>,
    /// True while the controls are being set from the store, so their
    /// handlers do not write the same value straight back.
    pub(super) updating: Cell<bool>,
}

impl State {
    pub(super) fn new(status: gtk4::Label) -> Rc<Self> {
        let state = Rc::new(State {
            wallpaper: WallpaperGroup::build(),
            appearance: AppearanceGroup::build(),
            night: NightGroup::build(),
            colour: ColourGroup::build(),
            terminals: TerminalGroup::build(),
            motion: MotionGroup::build(),
            status,
            thumbs: RefCell::default(),
            videos: RefCell::default(),
            asked: RefCell::default(),
            show_all: Cell::new(false),
            player: Cell::new(false),
            colours: RefCell::default(),
            system: RefCell::new(None),
            updating: Cell::new(false),
        });
        state.wallpaper.connect(&state);
        state.appearance.connect(&state);
        state.night.connect(&state);
        state.colour.connect(&state);
        state.terminals.connect(&state);
        state.motion.connect(&state);
        state
    }

    /// Run `save` with the one of `choices` the user picks in `dropdown`.
    pub(super) fn on_pick<T: Copy + 'static>(
        self: &Rc<Self>,
        dropdown: &gtk4::DropDown,
        choices: &'static [T],
        save: impl Fn(T) + 'static,
    ) {
        let state = self.clone();
        dropdown.connect_selected_notify(move |d| {
            if state.updating.get() {
                return;
            }
            if let Some(choice) = choices.get(d.selected() as usize) {
                save(*choice);
                state.sync();
            }
        });
    }

    /// Run `save` when the user flips `switch`.
    pub(super) fn on_switch(self: &Rc<Self>, switch: &gtk4::Switch, save: impl Fn(bool) + 'static) {
        let state = self.clone();
        switch.connect_active_notify(move |s| {
            if state.updating.get() {
                return;
            }
            save(s.is_active());
            state.sync();
        });
    }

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

    /// A file from Browse. One that is no picture is taken for a video, whose
    /// still is found or made first.
    pub(super) fn pick_file(self: &Rc<Self>, path: PathBuf) {
        if is_image(&path) || video_wallpaper::player().is_none() {
            self.pick(path);
            self.rescan();
            return;
        }
        let state = self.clone();
        posture_base_core::spawn::spawn_work(
            move || video_still::still_for(&path),
            move |still| match still {
                Ok(still) => {
                    state.pick(still);
                    state.rescan();
                }
                Err(why) => state.say_of_video(&why, Tone::Warning),
            },
        );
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
        self.appearance.show(&look);
        self.terminals.show(&look);
        self.motion.show(&look);
        self.sync_video_rows();
        self.night.show(settings.night_light());
        self.colour.show(&look);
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
        self.wallpaper
            .show_all
            .set_visible(thumbs.len() > THUMBS_SHOWN);
        self.wallpaper.show_all.set_label(&if self.show_all.get() {
            "Show fewer".to_string()
        } else {
            format!("Show all {}", thumbs.len())
        });
        drop(thumbs);
        if let Some(w) = &shown {
            self.wallpaper
                .mode
                .set_selected(index_of(&WallpaperMode::ALL, w.mode));
        }
        form::set_source(
            &self.status,
            overridden,
            "System default: the system's wallpaper, automatic mode in aqua on warm greys, full motion, day and night by the sun, night light at 3500 K",
        );
        self.updating.set(false);
    }

    /// The wallpaper on screen stands for a video, as far as the last scan
    /// knows. Whether one plays takes [`Self::player`] too.
    fn stands_for_video(&self) -> bool {
        self.shown()
            .is_some_and(|w| matches!(self.videos.borrow().get(&w.path), Some(Some(_))))
    }

    /// The rows that depend on what the wallpaper is: the speed only for a
    /// video that plays, a line on what is missing for one that cannot.
    /// Called from [`Self::sync`], when a scan lands and when the settings move.
    pub(super) fn sync_video_rows(self: &Rc<Self>) {
        let was = self.updating.replace(true);
        let stands = self.stands_for_video();
        let video = stands && self.player.get();
        if video {
            self.ask_player();
        } else {
            self.asked.take();
            self.wallpaper.video.set_visible(stands);
            if stands {
                self.say_of_video(NO_PLAYER, Tone::Muted);
            }
        }
        let look = store::with(|s| s.look());
        self.wallpaper.speed_row.set_visible(video);
        self.wallpaper
            .speed
            .set_selected(speed_index(look.video_speed) as u32);
        self.updating.set(was);
    }

    fn say_of_video(&self, text: &str, tone: Tone) {
        let label = &self.wallpaper.video;
        label.set_text(text);
        posture_ui::ui::set_tone(label, tone);
        label.set_visible(true);
    }

    /// Say what plays, once for each video: the player is asked on a worker,
    /// since one that has just been started needs a moment.
    fn ask_player(self: &Rc<Self>) {
        let Some(still) = self.shown().map(|w| w.path) else {
            return;
        };
        if self.asked.borrow().as_ref() == Some(&still) {
            return;
        }
        *self.asked.borrow_mut() = Some(still.clone());
        // Weak: settings may be closed before the player answers.
        let this = Rc::downgrade(self);
        posture_base_core::spawn::spawn_work(
            move || {
                let name = video_still::video_name(&still)?;
                let status = video_wallpaper::playing(&video_for(&still)?);
                Some((still, playing_line(&name, status.as_ref())))
            },
            move |said| {
                if let (Some(this), Some((still, (text, tone)))) = (this.upgrade(), said)
                    && this.asked.borrow().as_ref() == Some(&still)
                {
                    this.say_of_video(&text, tone);
                }
            },
        );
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
        self.colour
            .colour_row
            .set_visible(look.tint != Tint::Off && !hues.is_empty());
        let mut colours = self.colours.borrow_mut();
        if colours.0 != hues {
            posture_ui::ui::clear_children(&self.colour.colour_box);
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
                    self.colour.colour_box.append(&button);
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
        self.wallpaper.empty.set_visible(wanted.is_empty());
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

        // What plays may have changed since the page was last open.
        self.asked.take();

        // Which of them stand for a video: a few file lookups each, so off
        // the main thread, and on every rescan so a video put beside a
        // still since is found. The videos in the folder that have no still
        // get one here.
        let state = self.clone();
        let picked = store::current().wallpaper.map(|w| w.path);
        posture_base_core::spawn::spawn_work(
            move || {
                video_still::forget_gone(picked.as_deref());
                let made = video_still::of_folder();
                wanted.extend(made.iter().cloned());
                let videos = wanted
                    .into_iter()
                    .map(|p| {
                        let video = video_still::video_name(&p);
                        (p, video)
                    })
                    .collect::<HashMap<_, _>>();
                (made, videos, Host::here().video_wallpaper)
            },
            move |(made, videos, player)| {
                *state.videos.borrow_mut() = videos;
                state.player.set(player);
                if !made.is_empty() {
                    state.wallpaper.empty.set_visible(false);
                }
                let new: Vec<PathBuf> = {
                    let thumbs = state.thumbs.borrow();
                    made.into_iter()
                        .filter(|still| !thumbs.iter().any(|t| t.path == *still))
                        .collect()
                };
                if !new.is_empty() {
                    for still in new {
                        state.add_thumb(still);
                    }
                    state.sync();
                }
                state.sync_marks();
                state.sync_video_rows();
            },
        );
    }

    /// Show the video mark on each thumbnail whose image stands for one.
    fn sync_marks(&self) {
        let videos = self.videos.borrow();
        for thumb in self.thumbs.borrow().iter() {
            let video = videos.get(&thumb.path).cloned().flatten();
            thumb.mark.set_visible(video.is_some());
            let name = video_still::name_of(&thumb.path);
            let hint = thumb_hint(&name, video.is_some(), self.player.get());
            thumb.button.set_tooltip_text(Some(&hint));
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
        self.wallpaper.grid.append(&button);
        self.thumbs.borrow_mut().push(ThumbEntry {
            path: path.clone(),
            button,
            mark,
        });

        // At twice the drawn size, for a 2x output.
        // Weak: settings may be closed and dropped before the decode is
        // done, and the thumbnail is not worth keeping for it.
        let picture = picture.downgrade();
        posture_base_core::spawn::spawn_work(
            move || Thumbnail::from_file(&path, THUMB_W * 2, THUMB_H * 2),
            move |thumb| {
                if let (Some(thumb), Some(picture)) = (thumb, picture.upgrade()) {
                    picture.set_paintable(Some(&thumb.texture()));
                }
            },
        );
    }
}
