//! The windows that are put away: a mark for each window in the scratchpad,
//! right after the workspaces, and nothing at all while it is empty.
//!
//! One rule for a press: if you can see the window it goes away, and if you
//! cannot it comes to the screen whose bar you pressed
//! (`posture_base_core::sway::put_away`). The mark stays where it is while
//! its window comes and goes, dimmed when it is out of sight and with a line
//! under it when it is on screen.
//!
//! What a mark cannot say, two cards do. The pointer resting on a mark shows
//! that window, live (`peek.rs`). The box at the start of the tray, a right
//! click on a mark, or `posture scratchpad` opens them all (`card.rs`).
//!
//! A window that a chat mark already shows and hides (`messages.rs`) has no
//! second mark here. No title is ever logged, and none is shown for a
//! private window while the screen is shared.

mod card;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Instant;

use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene::Rect};

use super::messages::Messages;
use super::peek;
use super::places::Marks;
use posture_audio::AudioService;
use posture_base_core::service::Observed;
use posture_base_core::sway::ipc::{SwayService, run_command};
use posture_base_core::sway::private;
use posture_base_core::sway::put_away::{Place, Press, PutAway};
use posture_jump::jump::{card as picture, feed, scene};
use posture_system::apps::{self, Apps};
use posture_system::capture::CaptureService;
use posture_system::parent_pid::parent_pid;
use posture_ui::ui;

/// A box with a lid: a place things are kept. An arrow into a tray says
/// "download".
pub const SIGN: &str = "\u{f120e}";
/// In place of the picture of a private window.
const LOCK: &str = "\u{f033e}";

/// Marks before the rest stand behind a "+N", and on a screen too narrow
/// for that many.
const ROOM: usize = 5;
const ROOM_NARROW: usize = 3;
/// Below this width in GTK's pixels a screen is narrow.
const NARROW: i32 = 1200;

/// The picture in a peek, 16:10.
const PEEK_W: i32 = 256;
const PEEK_H: i32 = 160;

/// One window as the bar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mark {
    window: PutAway,
    /// Its app's name and icon.
    name: String,
    icon: String,
    /// It plays sound.
    heard: bool,
}

/// The windows that are put away, one model for every output's bar.
pub struct Shelf {
    sway: Rc<SwayService>,
    /// The windows that a chat mark shows and hides.
    reached: Box<dyn Fn() -> Vec<i64>>,
    audio: Rc<AudioService>,
    capture: Rc<CaptureService>,
    apps: RefCell<Arc<Apps>>,
    /// The windows' apps that were not in [`Self::apps`], and when they were
    /// asked for: one may have been installed since.
    asked: RefCell<HashMap<String, Instant>>,
    reading: Cell<bool>,
    marks: Rc<Observed<Vec<Mark>>>,
}

impl Shelf {
    pub fn start(
        sway: &Rc<SwayService>,
        messages: &Rc<Messages>,
        audio: &Rc<AudioService>,
        capture: &Rc<CaptureService>,
    ) -> Rc<Self> {
        let of_messages = messages.clone();
        let this = Self::new(sway, audio, capture, move || of_messages.reached());
        // One per process, shared by every bar.
        let refresh = || {
            let weak = Rc::downgrade(&this);
            move || {
                if let Some(this) = weak.upgrade() {
                    this.refresh();
                }
            }
        };
        sway.put_away_changes().forever(refresh());
        messages.changes().forever(refresh());
        audio.changes().forever(refresh());
        posture_model::store::observe_forever(refresh());
        this.refresh();
        this
    }

    fn new(
        sway: &Rc<SwayService>,
        audio: &Rc<AudioService>,
        capture: &Rc<CaptureService>,
        reached: impl Fn() -> Vec<i64> + 'static,
    ) -> Rc<Self> {
        Rc::new(Self {
            sway: sway.clone(),
            reached: Box::new(reached),
            audio: audio.clone(),
            capture: capture.clone(),
            apps: RefCell::default(),
            asked: RefCell::default(),
            reading: Cell::new(false),
            marks: Rc::new(Observed::new(Vec::new())),
        })
    }

    fn refresh(self: &Rc<Self>) {
        let windows = self.sway.put_away();
        if self.reading.get() || self.read_apps(&windows) {
            // The answer comes back here. A mark then has its icon from the
            // start, and does not change under the eye.
            return;
        }
        let heard: Vec<i32> = if windows.iter().any(|w| w.pid.is_some()) {
            let audio = self.audio.snapshot();
            (audio.streams.iter())
                .filter(|s| s.is_heard())
                .filter_map(|s| s.pid)
                .collect()
        } else {
            Vec::new()
        };
        let marks = marks(
            windows,
            &(self.reached)(),
            &heard,
            parent_pid,
            &self.apps.borrow(),
        );
        self.marks.set_if_changed(marks);
    }

    /// Read the installed apps again when one of `windows` is of an app that is
    /// not among them, and was not a moment ago. Whether it does.
    fn read_apps(self: &Rc<Self>, windows: &[PutAway]) -> bool {
        let apps = self.apps.borrow().clone();
        let mut asked = self.asked.borrow_mut();
        asked.retain(|_, at| at.elapsed() < apps::FRESH);
        let ask: Vec<String> = (windows.iter().map(|w| &w.app))
            .filter(|app| apps.find(app).is_none() && !asked.contains_key(*app))
            .cloned()
            .collect();
        if ask.is_empty() {
            return false;
        }
        self.reading.set(true);
        let this = self.clone();
        let read = move || {
            let ids: Vec<&str> = ask.iter().map(String::as_str).collect();
            (apps::for_windows(&ids), ask)
        };
        posture_base_core::spawn::spawn_work(read, move |(apps, ask)| {
            this.apps.replace(apps);
            let now = Instant::now();
            (this.asked.borrow_mut()).extend(ask.into_iter().map(|app| (app, now)));
            this.reading.set(false);
            this.refresh();
        });
        true
    }

    fn marks(&self) -> Vec<Mark> {
        self.marks.with(Clone::clone)
    }

    fn mark(&self, con_id: i64) -> Option<Mark> {
        (self.marks())
            .into_iter()
            .find(|m| m.window.con_id == con_id)
    }

    fn is_shared(&self) -> bool {
        self.capture.snapshot().screen
    }

    /// Find out which windows to cover now, and go on with the answer.
    fn covers(&self, then: impl FnOnce(Covers) + 'static) {
        if !self.is_shared() {
            then(Covers::None);
            return;
        }
        posture_base_core::spawn::spawn_work(private::read, move |private| {
            then(private.map_or(Covers::All, Covers::Some));
        });
    }
}

/// The windows that show neither a title nor a picture, because the screen
/// is shared and they are private.
enum Covers {
    None,
    Some(HashSet<String>),
    /// The compositor did not say which are private.
    All,
}

impl Covers {
    fn has(&self, window: &PutAway) -> bool {
        match self {
            Covers::None => false,
            Covers::Some(private) => {
                (window.identifier.as_ref()).is_some_and(|id| private.contains(id))
            }
            Covers::All => true,
        }
    }
}

/// The marks for `windows`: without the ones that a chat mark `reached`,
/// each with its app, and whether one of the processes `heard` is its own or
/// a child of it.
fn marks(
    windows: Vec<PutAway>,
    reached: &[i64],
    heard: &[i32],
    parent: impl Fn(i32) -> Option<i32>,
    apps: &Apps,
) -> Vec<Mark> {
    let pids: Vec<i32> = windows.iter().filter_map(|w| w.pid).collect();
    let sources: HashSet<i32> = (heard.iter())
        .filter_map(|pid| {
            let mut up = std::iter::successors(Some(*pid), |pid| parent(*pid).filter(|p| *p > 1));
            up.by_ref().take(32).find(|pid| pids.contains(pid))
        })
        .collect();
    windows
        .into_iter()
        .filter(|w| w.windows > 1 || !reached.contains(&w.window))
        .map(|window| {
            let (name, icon) = apps::of(apps, &window.app);
            Mark {
                name: if name.is_empty() {
                    "Window".into()
                } else {
                    name
                },
                icon,
                heard: window.pid.is_some_and(|pid| sources.contains(&pid)),
                window,
            }
        })
        .collect()
}

/// How many of `count` windows get a mark of their own where `room` fit. A
/// "+1" would take the place of the one mark it stands for.
fn own_marks(count: usize, room: usize) -> usize {
    if count <= room + 1 { count } else { room }
}

/// Where the window is, in words.
fn place(window: &PutAway) -> &'static str {
    match window.place {
        Place::Hidden => "Put away",
        Place::Elsewhere => "On another workspace",
        Place::Covered { .. } => "Behind another window",
        Place::InSight => "On screen",
    }
}

fn press_words(window: &PutAway) -> &'static str {
    match window.press() {
        Press::Show => "click to show",
        Press::Raise => "click to raise",
        Press::PutAway => "click to put away",
    }
}

/// What a screen reader says of a mark. `title` is left out while the screen
/// is shared: which windows are private then is not known here.
fn spoken(mark: &Mark, title: bool) -> String {
    let mut words = vec![mark.name.as_str()];
    if title && !mark.window.title.is_empty() {
        words.push(&mark.window.title);
    }
    words.push(place(&mark.window));
    if mark.window.urgent {
        words.push("wants attention");
    }
    if mark.heard {
        words.push("plays sound");
    }
    words.join(", ")
}

fn corner(urgent: bool, heard: bool) -> ui::Corner {
    match (urgent, heard) {
        (true, _) => ui::Corner::Urgent,
        (_, true) => ui::Corner::Sound,
        _ => ui::Corner::None,
    }
}

/// A picture of the window in a box of `w` by `h`, fed through `live`; a
/// lock when it is `covered`.
fn picture_of(
    window: &PutAway,
    covered: bool,
    (w, h): (i32, i32),
    scale: f64,
    live: &mut picture::Live,
) -> gtk4::Widget {
    if covered {
        let cover = gtk4::Label::new(Some(LOCK));
        ui::glyph::adopt(&cover, ui::Text::Title, ui::Tone::Muted);
        cover.set_size_request(w, h);
        ui::placeholder::adopt(&cover);
        ui::corners::adopt(&cover, picture::Corners::Mark, [true; 4]);
        return cover.upcast();
    }
    let (ww, wh) = (window.size.0.max(1), window.size.1.max(1));
    let scene = scene::Scene {
        x: 0,
        y: 0,
        width: ww,
        height: wh,
        windows: vec![scene::Window {
            id: window.identifier.clone(),
            app: window.app.clone(),
            con_id: window.window,
            x: 0,
            y: 0,
            w: ww,
            h: wh,
        }],
    };
    picture::preview(Some(&scene), w, h, scale, picture::Corners::Mark, live)
}

/// The title, unless the window is covered or has none.
fn title_of(mark: &Mark, covered: bool) -> &str {
    if covered {
        "Private window"
    } else if mark.window.title.trim().is_empty() {
        &mark.name
    } else {
        &mark.window.title
    }
}

// ── The tray in one bar ─────────────────────────────────────────────────

/// One window's place in the tray.
struct Slot {
    con_id: i64,
    /// Opens when the window is put away, and closes when it leaves.
    revealer: gtk4::Revealer,
    mark: ui::WindowMark,
    icon: gtk4::Image,
    shown: RefCell<Option<Mark>>,
}

/// The tray's parts. The revealer owns it, through a handler of its own;
/// the model's observers and every handler below it hold it weakly.
struct Tray {
    shelf: Rc<Shelf>,
    /// The screen this bar is on, where a window comes to.
    output: Option<String>,
    room: usize,
    revealer: glib::WeakRef<gtk4::Revealer>,
    row: gtk4::Box,
    slots: RefCell<Vec<Slot>>,
    more: ui::WindowMark,
    more_slot: gtk4::Revealer,
    more_count: gtk4::Label,
    card: Rc<card::Card>,
}

/// One bar's tray, for `posture scratchpad` and [`super::places`].
#[derive(Clone)]
pub struct Handle(Weak<Tray>);

/// What became of a request to open the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Card,
    /// Nothing is put away.
    Empty,
    /// The setting is off, or there is no bar.
    NoTray,
}

impl Handle {
    /// Open the card with every window, or close it.
    pub fn toggle(&self) -> Opened {
        let Some(tray) = self.0.upgrade() else {
            return Opened::NoTray;
        };
        if !posture_model::store::with(|s| s.bar().scratchpad) {
            return Opened::NoTray;
        }
        if tray.shelf.marks().is_empty() {
            return Opened::Empty;
        }
        tray.card.toggle(None);
        Opened::Card
    }

    /// Where the marks are in `bar`: the ones there, and the next one. None
    /// with the setting off.
    pub fn marks(&self, bar: &gtk4::Window) -> Option<Marks> {
        if !posture_model::store::with(|s| s.bar().scratchpad) {
            return None;
        }
        self.0.upgrade()?.places(bar)
    }

    /// Whether this bar is on the screen `output`.
    pub fn is_on(&self, output: Option<&str>) -> bool {
        (self.0.upgrade()).is_some_and(|tray| tray.output.as_deref() == output)
    }
}

/// The tray for the bar on `monitor`.
pub fn build(shelf: &Rc<Shelf>, monitor: &gdk::Monitor) -> (gtk4::Widget, Handle) {
    let area = monitor.geometry();
    build_on(
        shelf,
        monitor.connector().map(|c| c.to_string()),
        (area.width(), area.height()),
    )
}

fn build_on(
    shelf: &Rc<Shelf>,
    output: Option<String>,
    screen: (i32, i32),
) -> (gtk4::Widget, Handle) {
    let row = ui::segmented();
    row.add_css_class("bar-shelf");
    let sign_glyph = gtk4::Label::new(Some(SIGN));
    let sign = ui::mark(&sign_glyph, false);
    sign.add_css_class("bar-shelf-sign");
    sign.set_tooltip_text(Some("Put-away windows"));
    row.append(&sign);

    let more_count = gtk4::Label::new(None);
    ui::set_numeric(&more_count, true);
    let more = ui::window_mark(&more_count);
    more.button.add_css_class("bar-shelf-more");
    let more_slot = slide();
    more_slot.set_child(Some(&more.button));
    row.append(&more_slot);

    let revealer = slide();
    revealer.set_child(Some(&row));

    let card = card::Card::new(shelf, &sign, output.clone(), screen);
    let tray = Rc::new(Tray {
        shelf: shelf.clone(),
        output,
        room: if screen.0 < NARROW { ROOM_NARROW } else { ROOM },
        revealer: revealer.downgrade(),
        row,
        slots: RefCell::default(),
        more,
        more_slot,
        more_count,
        card,
    });
    for button in [&sign, &tray.more.button] {
        let weak = Rc::downgrade(&tray);
        button.connect_clicked(move |_| {
            if let Some(tray) = weak.upgrade() {
                tray.card.toggle(None);
            }
        });
    }
    // Collapsed: the marks of windows that are gone go too.
    {
        let weak = Rc::downgrade(&tray);
        revealer.connect_child_revealed_notify(move |r| {
            if let Some(tray) = weak.upgrade()
                && !r.is_child_revealed()
                && !r.reveals_child()
            {
                tray.clear();
            }
        });
    }
    let handle = Handle(Rc::downgrade(&tray));
    let weak = Rc::downgrade(&tray);
    let sync = move || {
        if let Some(tray) = weak.upgrade() {
            tray.sync();
        }
    };
    // The capture's, for the titles that a share leaves out.
    shelf.marks.watch(&revealer, {
        let sync = sync.clone();
        move |_| sync()
    });
    shelf.capture.changes().watch(&revealer, {
        let sync = sync.clone();
        move |_| sync()
    });
    posture_model::store::watch(&revealer, {
        let sync = sync.clone();
        move |_| sync()
    });
    sync();
    demo(&tray, &revealer);
    revealer.connect_destroy(move |_| {
        let _ = &tray;
    });
    (revealer.upcast(), handle)
}

fn slide() -> gtk4::Revealer {
    ui::revealer(
        gtk4::RevealerTransitionType::SlideRight,
        posture_tokens::motion::EXPAND,
    )
}

/// Harness hook: the nested session in dev/render.sh has no pointer, so
/// `POSTURE_SHELF_OPEN=card` opens the card on its own once a window is put
/// away, and `POSTURE_SHELF_OPEN=<n>` the peek of the n:th mark.
fn demo(tray: &Rc<Tray>, revealer: &gtk4::Revealer) {
    let Some(what) = posture_base_core::demo::var("POSTURE_SHELF_OPEN") else {
        return;
    };
    let wait = posture_base_core::spawn::Timeout::default();
    let weak = Rc::downgrade(tray);
    // Each change starts the wait again, so that it opens once all are there.
    tray.shelf.marks.watch(revealer, move |_| {
        let (weak, what) = (weak.clone(), what.clone());
        wait.arm(std::time::Duration::from_millis(1500), move || {
            let Some(tray) = weak.upgrade() else { return };
            match what.parse::<usize>() {
                Ok(n) => {
                    let slots = tray.slots.borrow();
                    if let Some(slot) = slots.get(n.saturating_sub(1)) {
                        slot.mark.button.activate_action("shelf.peek", None).ok();
                    }
                }
                Err(_) => tray.card.open(None),
            }
        });
    });
}

impl Tray {
    fn sync(self: &Rc<Self>) {
        let Some(revealer) = self.revealer.upgrade() else {
            return;
        };
        let wanted = posture_model::store::with(|s| s.bar().scratchpad);
        let marks = if wanted {
            self.shelf.marks()
        } else {
            Vec::new()
        };
        self.card.follow(&marks);
        revealer.set_reveal_child(!marks.is_empty());
        if marks.is_empty() {
            if !revealer.is_child_revealed() {
                self.clear();
            }
            return;
        }
        let (own, rest) = marks.split_at(own_marks(marks.len(), self.room));
        self.leave_out(own);
        let titles = !self.shelf.is_shared();
        let mut before: Option<gtk4::Widget> = self.row.first_child();
        for mark in own {
            let at = (self.slots.borrow().iter()).position(|s| s.con_id == mark.window.con_id);
            let at = at.unwrap_or_else(|| self.add(mark.window.con_id));
            let slots = self.slots.borrow();
            slots[at].set(mark, titles);
            let widget: &gtk4::Widget = slots[at].revealer.upcast_ref();
            if widget.prev_sibling() != before {
                self.row.reorder_child_after(widget, before.as_ref());
            }
            before = Some(widget.clone());
        }
        self.set_more(rest);
    }

    fn places(&self, bar: &gtk4::Window) -> Option<Marks> {
        let all = self.shelf.marks();
        let slots = self.slots.borrow();
        let own: Vec<(i64, Rect)> = (slots.iter())
            .filter_map(|s| Some((s.con_id, s.mark.button.compute_bounds(bar)?)))
            .collect();
        let more = self.more.button.compute_bounds(bar);
        let next = match own.last() {
            // The one after the last that fits is behind the "+N", which
            // comes where the last one is now.
            _ if all.len() > self.room + 1 => more?,
            Some((_, last)) if all.len() > self.room => *last,
            Some((_, last)) => Rect::new(
                last.x() + last.width(),
                last.y(),
                last.width(),
                last.height(),
            ),
            None => {
                let tray = self.revealer.upgrade()?.compute_bounds(bar)?;
                let long = |w: &gtk4::Widget| w.measure(gtk4::Orientation::Horizontal, -1).1 as f32;
                let sign = self.row.first_child().map_or(0.0, |sign| long(&sign));
                let mark = long(self.more.button.upcast_ref());
                Rect::new(tray.x() + sign, tray.y(), mark, tray.height())
            }
        };
        let behind = all.iter().map(|m| m.window.con_id);
        let behind = behind.filter(|id| !own.iter().any(|(o, _)| o == id));
        let behind: Vec<(i64, Rect)> =
            more.map_or(Vec::new(), |more| behind.map(|id| (id, more)).collect());
        Some(Marks {
            next,
            windows: own.into_iter().chain(behind).collect(),
        })
    }

    /// The mark for the windows that have none of their own.
    fn set_more(&self, rest: &[Mark]) {
        self.more_slot.set_reveal_child(!rest.is_empty());
        if rest.is_empty() {
            return;
        }
        let any = |what: fn(&Mark) -> bool| rest.iter().any(what);
        self.more_count.set_label(&format!("+{}", rest.len()));
        let urgent = any(|m| m.window.urgent);
        self.more.set(
            any(|m| m.window.in_sight()),
            corner(urgent, any(|m| m.heard)),
        );
        let words = if urgent {
            format!("{} more put-away windows, wants attention", rest.len())
        } else {
            format!("{} more put-away windows", rest.len())
        };
        (self.more.button).update_property(&[gtk4::accessible::Property::Label(&words)]);
    }

    /// Take away the marks whose windows are not in `own`: each closes, and
    /// goes when it has.
    fn leave_out(&self, own: &[Mark]) {
        let gone: Vec<Slot> = (self.slots.borrow_mut())
            .extract_if(.., |s| !own.iter().any(|m| m.window.con_id == s.con_id))
            .collect();
        for slot in gone {
            let row = self.row.downgrade();
            let remove = move |r: &gtk4::Revealer| {
                if let Some(row) = row.upgrade()
                    && r.parent().as_ref() == Some(row.upcast_ref())
                {
                    row.remove(r);
                }
            };
            slot.revealer.set_reveal_child(false);
            if slot.revealer.is_child_revealed() {
                // It takes no press on its way out.
                slot.revealer.set_can_target(false);
                slot.revealer.connect_child_revealed_notify(remove);
            } else {
                remove(&slot.revealer);
            }
        }
    }

    fn clear(&self) {
        for slot in self.slots.borrow_mut().drain(..) {
            self.row.remove(&slot.revealer);
        }
        self.more_slot.set_reveal_child(false);
    }

    /// A new mark at the end; its index.
    fn add(self: &Rc<Self>, con_id: i64) -> usize {
        let icon = gtk4::Image::new();
        icon.set_pixel_size(16);
        let mark = ui::window_mark(&icon);
        let button = &mark.button;
        let revealer = slide();
        revealer.set_child(Some(button));

        let (shelf, output) = (Rc::downgrade(&self.shelf), self.output.clone());
        button.connect_clicked(move |_| {
            if let Some(mark) = shelf.upgrade().and_then(|s| s.mark(con_id)) {
                run_command(&mark.window.press_command(output.as_deref()));
            }
        });
        // The card, with this one picked: every action by name.
        let right = gtk4::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let weak = Rc::downgrade(self);
        right.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(tray) = weak.upgrade() {
                tray.card.open(Some(con_id));
            }
        });
        button.add_controller(right);
        self.peek(button, con_id);

        self.row
            .insert_child_after(&revealer, self.more_slot.prev_sibling().as_ref());
        // The first ones come with the tray, which slides as a whole.
        if (self.revealer.upgrade()).is_some_and(|r| !r.is_child_revealed()) {
            revealer.set_transition_type(gtk4::RevealerTransitionType::None);
        }
        revealer.set_reveal_child(true);
        revealer.set_transition_type(gtk4::RevealerTransitionType::SlideRight);
        let mut slots = self.slots.borrow_mut();
        slots.push(Slot {
            con_id,
            revealer,
            mark,
            icon,
            shown: RefCell::default(),
        });
        slots.len() - 1
    }

    /// Show the window live while the pointer rests on its mark. One you can
    /// see needs no picture.
    fn peek(&self, button: &gtk4::Button, con_id: i64) {
        let shelf = Rc::downgrade(&self.shelf);
        let wanted = move || {
            (shelf.upgrade())
                .and_then(|s| s.mark(con_id))
                .is_some_and(|m| !m.window.in_sight())
        };
        let shelf = Rc::downgrade(&self.shelf);
        let open = peek::on_rest(button, wanted, move |turn| {
            let Some(shelf) = shelf.upgrade() else { return };
            let model = Rc::downgrade(&shelf);
            shelf.covers(move |covers| {
                if let Some(mark) = model.upgrade().and_then(|s| s.mark(con_id)) {
                    let covered = covers.has(&mark.window);
                    let (content, feed) = peek_card(&mark, covered, &turn.button);
                    turn.show(&content, feed);
                }
            });
        });
        if posture_base_core::demo::var("POSTURE_SHELF_OPEN").is_some() {
            let group = gtk4::gio::SimpleActionGroup::new();
            let action = gtk4::gio::SimpleAction::new("peek", None);
            action.connect_activate(move |_, _| open());
            group.add_action(&action);
            button.insert_action_group("shelf", Some(&group));
        }
    }
}

impl Slot {
    fn set(&self, mark: &Mark, titles: bool) {
        // A change of what is shared changes the words alone.
        let label = spoken(mark, titles);
        (self.mark.button).update_property(&[gtk4::accessible::Property::Label(&label)]);
        if self.shown.borrow().as_ref() == Some(mark) {
            return;
        }
        if (self.shown.borrow().as_ref()).is_none_or(|old| old.icon != mark.icon) {
            ui::set_app_icon(&self.icon, &mark.icon);
        }
        self.mark.set(
            mark.window.in_sight(),
            corner(mark.window.urgent, mark.heard),
        );
        self.shown.replace(Some(mark.clone()));
    }
}

/// The peek's content, and the feed that keeps its picture live.
fn peek_card(
    mark: &Mark,
    covered: bool,
    button: &gtk4::Button,
) -> (gtk4::Box, impl std::any::Any + use<>) {
    let scale = picture::device_scale(button);
    let live: Rc<RefCell<picture::Live>> = Rc::default();
    let content = ui::vbox(3);
    let size = (PEEK_W, PEEK_H);
    content.append(&picture_of(
        &mark.window,
        covered,
        size,
        scale,
        &mut live.borrow_mut(),
    ));
    let words = ui::vbox(1);
    let title = ui::text(title_of(mark, covered), ui::Text::Body, ui::Tone::Fg);
    ui::set_weight(&title, ui::Weight::Strong);
    narrow(&title, PEEK_W);
    words.append(&title);
    let detail = format!(
        "{} \u{b7} {}, {}",
        mark.name,
        place(&mark.window).to_lowercase(),
        press_words(&mark.window)
    );
    let detail = ui::text(&detail, ui::Text::Label, ui::Tone::Muted);
    narrow(&detail, PEEK_W);
    words.append(&detail);
    content.append(&words);
    let feed = feed::show(&live, None, scale);
    (content, (feed, live))
}

/// Keep a label within `width`, with an ellipsis for what does not fit.
fn narrow(label: &gtk4::Label, width: i32) {
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_size_request(width, -1);
    label.set_max_width_chars(1);
    label.set_hexpand(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model with `windows` put away, that nothing changes but the test.
    pub(super) fn shelf(windows: Vec<PutAway>) -> Rc<Shelf> {
        let shelf = Shelf::new(
            &SwayService::fixture(Default::default()),
            &AudioService::fixture(Default::default()),
            &CaptureService::fixture(Default::default()),
            Vec::new,
        );
        shelf.marks.set(all(windows, &[], &[]));
        shelf
    }

    fn put(shelf: &Shelf, windows: Vec<PutAway>) {
        shelf.marks.set(all(windows, &[], &[]));
    }

    /// The marks in the tray, and whether the "+N" is out.
    fn seen(tray: &Handle) -> (Vec<i64>, bool) {
        let tray = tray.0.upgrade().unwrap();
        let ids = tray.slots.borrow().iter().map(|s| s.con_id).collect();
        (ids, tray.more_slot.reveals_child())
    }

    pub(super) fn window(con_id: i64, app: &str) -> PutAway {
        PutAway {
            con_id,
            window: con_id,
            app: app.into(),
            title: format!("{app} {con_id}"),
            identifier: Some(format!("id-{con_id}")),
            size: (400, 300),
            pid: Some(con_id as i32),
            windows: 1,
            urgent: false,
            place: Place::Hidden,
        }
    }

    fn all(windows: Vec<PutAway>, reached: &[i64], heard: &[i32]) -> Vec<Mark> {
        // 71 is a child of 7, and 711 of that.
        let parent = |pid| match pid {
            711 => Some(71),
            71 => Some(7),
            _ => Some(1),
        };
        marks(windows, reached, heard, parent, &Apps::default())
    }

    #[test]
    fn a_window_that_a_chat_mark_reaches_has_no_second_mark() {
        let mut pair = window(9, "slack");
        pair.windows = 2;
        let list = all(
            vec![window(5, "slack"), window(6, "notes"), pair],
            &[5, 9],
            &[],
        );
        let ids: Vec<i64> = list.iter().map(|m| m.window.con_id).collect();
        // One put away together with another window keeps its mark: the chat
        // mark does not say that the other is there.
        assert_eq!(ids, [6, 9]);
    }

    #[test]
    fn sound_belongs_to_the_window_whose_process_started_it() {
        let list = all(vec![window(7, "foot"), window(8, "web")], &[], &[711]);
        assert_eq!((list[0].heard, list[1].heard), (true, false));
        let mut one_of_many = window(7, "web");
        one_of_many.pid = None;
        assert!(!all(vec![one_of_many], &[], &[7])[0].heard);
    }

    #[test]
    fn the_last_mark_is_never_a_plus_one() {
        assert_eq!([1, 5, 6, 7, 12].map(|n| own_marks(n, 5)), [1, 5, 6, 5, 5]);
    }

    #[test]
    fn a_mark_says_its_window_its_state_and_no_title_in_a_share() {
        let mut mark = all(vec![window(5, "notes")], &[], &[]).remove(0);
        assert_eq!(spoken(&mark, true), "Notes, notes 5, Put away");
        mark.window.urgent = true;
        mark.window.place = Place::InSight;
        mark.heard = true;
        assert_eq!(
            spoken(&mark, false),
            "Notes, On screen, wants attention, plays sound"
        );
    }

    #[test]
    fn the_tray_follows_the_scratchpad_and_is_nothing_when_that_is_empty() {
        posture_ui::gtk_test::run("shelf follows", || {
            let shelf = shelf(Vec::new());
            let (root, tray) = build_on(&shelf, Some("eDP-1".into()), (1920, 1080));
            let revealer: &gtk4::Revealer = root.downcast_ref().unwrap();
            assert!(!revealer.reveals_child());
            assert_eq!(tray.toggle(), Opened::Empty);
            assert!(tray.is_on(Some("eDP-1")) && !tray.is_on(Some("DP-1")));

            let some = |ids: &[i64]| ids.iter().map(|id| window(*id, "notes")).collect();
            put(&shelf, some(&[1, 2, 3]));
            assert!(revealer.reveals_child());
            assert_eq!(seen(&tray), (vec![1, 2, 3], false));
            // One leaves: the others stand where they stood.
            put(&shelf, some(&[1, 3]));
            assert_eq!(seen(&tray), (vec![1, 3], false));
            put(&shelf, some(&[1, 3, 4, 5, 6, 7, 8]));
            assert_eq!(seen(&tray), (vec![1, 3, 4, 5, 6], true));
            // The marks are in that order on screen too, after the sign.
            let row = &tray.0.upgrade().unwrap().row;
            let slots = tray.0.upgrade().unwrap();
            let slots = slots.slots.borrow();
            let mut at = row.first_child();
            for slot in slots.iter() {
                at = at.and_then(|w| w.next_sibling());
                assert_eq!(at.as_ref(), Some(slot.revealer.upcast_ref()));
            }
            drop(slots);
            put(&shelf, Vec::new());
            assert!(!revealer.reveals_child());
            assert_eq!(seen(&tray), (vec![], false));
        });
    }

    #[test]
    fn every_window_has_a_place_and_so_has_the_next_one() {
        use posture_ui::gtk_test::{run, wait_until};
        run("shelf places", || {
            let shelf = shelf(Vec::new());
            let (root, tray) = build_on(&shelf, Some("eDP-1".into()), (1920, 1080));
            let bar = gtk4::Window::new();
            bar.set_child(Some(&root));
            root.set_halign(gtk4::Align::Start);
            bar.set_default_size(600, 38);
            bar.present();
            let revealer: gtk4::Revealer = root.downcast().unwrap();
            let some = |ids: &[i64]| ids.iter().map(|id| window(*id, "notes")).collect();
            let still = |ids: &[i64], count: usize| {
                put(&shelf, some(ids));
                let last = std::cell::Cell::new(None);
                wait_until("the marks stand still", || {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    let now = tray.marks(&bar);
                    let same = now.is_some() && last.take() == now;
                    last.set(now.clone());
                    let done = revealer.is_child_revealed() != ids.is_empty();
                    same && done && now.unwrap().windows.len() == count
                });
                tray.marks(&bar).unwrap()
            };
            wait_until("it is up", || bar.is_mapped() && bar.width() > 0);
            // The first mark comes where it was said to come.
            let none = still(&[], 0);
            let one = still(&[1], 1);
            let near = |a: &Rect, b: &Rect| (a.x() - b.x()).abs() < 5.0;
            assert!(near(&none.next, &one.windows[0].1), "{none:?} {one:?}");
            let two = still(&[1, 2], 2);
            assert!(near(&one.next, &two.windows[1].1), "{one:?} {two:?}");
            // Those without a mark of their own are behind the "+N".
            let many = still(&[1, 2, 3, 4, 5, 6, 7, 8], 8);
            assert_eq!(many.windows[6].1, many.windows[7].1);
            assert_eq!(many.next, many.windows[7].1);
            assert!(many.windows[4].1.x() < many.next.x());
            bar.destroy();
        });
    }

    /// The model is the process's and outlives every bar.
    #[test]
    fn a_dropped_tray_is_freed_with_its_marks_and_its_card() {
        posture_ui::gtk_test::run("shelf freed", || {
            let shelf = shelf(vec![window(1, "notes"), window(2, "foot")]);
            let settings = posture_model::store::slot_count();
            let (root, tray) = build_on(&shelf, None, (1920, 1080));
            assert_eq!(seen(&tray).0, [1, 2]);
            posture_ui::gtk_test::assert_freed("shelf", root);
            assert!(tray.0.upgrade().is_none());
            assert_eq!(shelf.marks.slot_count(), 0);
            assert_eq!(posture_model::store::slot_count(), settings);
        });
    }

    #[test]
    fn a_private_window_is_covered_and_so_is_every_one_when_nobody_says() {
        let w = window(5, "notes");
        let mark = all(vec![w.clone()], &[], &[]).remove(0);
        assert!(!Covers::None.has(&w));
        assert!(Covers::Some(HashSet::from(["id-5".to_string()])).has(&w));
        assert!(!Covers::Some(HashSet::from(["id-6".to_string()])).has(&w));
        assert!(Covers::All.has(&w));
        assert_eq!(title_of(&mark, true), "Private window");
        assert_eq!(title_of(&mark, false), "notes 5");
    }
}
