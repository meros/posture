//! Native status bar — waybar replacement.
//!
//! One layer surface per output, bottom-anchored frosted card (height 38,
//! margins 0 4 4 4, radius half its height). `Layer::Top` with an
//! auto exclusive zone so tiled windows sit above the bar + margins, while
//! the Overlay panel/OSD/launcher surfaces still stack over it.
//!
//! The panel's process hosts the bar (`posture_app`).

mod battery;
mod clock;
mod decision;
mod hazards;
mod look_mode;
mod media;
mod messages;
mod modules;
mod name_editor;
mod peek;
mod pins;
mod places;
mod popover;
mod presence;
mod shelf;
mod start;
mod tray;
mod workspaces;

pub use messages::read_list as read_chat_apps;
pub use shelf::{Opened, SIGN as SHELF_ICON};

use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, Layer};

use posture_base_core::sway::ipc::SwayService;
use posture_ui::anim;
use posture_ui::shell::{Namespace, PerMonitor, Surface};

pub use modules::OpenPage;

/// Between the bar and the edges of the screen, matching sway's
/// `gaps inner 4`.
const INSET: i32 = 4;

/// One output's bar. Dropping it (its monitor left) destroys the surface.
struct BarWindow {
    #[allow(dead_code)] // held for its Drop: the surface lives as long as this
    surface: Surface,
    /// OSD interjections route here (docs/internals/BAR.md).
    decision: decision::DecisionSlot,
    /// The windows that are put away, for `posture scratchpad`.
    shelf: shelf::Handle,
}

/// Keeps one bar window per connected output, following monitor hotplug.
pub struct BarManager {
    app: gtk4::Application,
    windows: Rc<PerMonitor<BarWindow>>,
    sway: Rc<SwayService>,
    /// One sound-server connection per bar process; the hazard lane's
    /// microphone glyph is its only reader here.
    audio: Rc<posture_audio::AudioService>,
    /// One MPRIS connection per bar process; every output's media mark
    /// reads the same snapshot.
    mpris: Rc<posture_system::mpris::MprisService>,
    tray: Rc<posture_system::tray::TrayService>,
    /// What the Messages cluster shows, one model for every output's bar: a
    /// per-window subscription would count each notification once per screen.
    messages: Rc<messages::Messages>,
    /// The windows that are put away, one model for every output's bar.
    shelf: Rc<shelf::Shelf>,
    /// What this computer adds, one segment each on every output's bar.
    modules: Rc<posture_modules::Modules>,
    open_page: OpenPage,
    /// What the start button does: it opens or closes the panel.
    toggle_panel: Rc<dyn Fn()>,
}

impl BarManager {
    #[allow(clippy::too_many_arguments)] // one per service the bar reads
    pub fn new(
        app: &gtk4::Application,
        sway: Rc<SwayService>,
        audio: Rc<posture_audio::AudioService>,
        capture: Rc<posture_system::capture::CaptureService>,
        notifications: posture_notifyd::store::StoreRef,
        modules: Rc<posture_modules::Modules>,
        toggle_panel: Rc<dyn Fn()>,
        open_page: OpenPage,
    ) -> Rc<Self> {
        let tray = posture_system::tray::TrayService::start();
        let messages = messages::Messages::start(&sway, &tray, &notifications);
        let shelf = shelf::Shelf::start(&sway, &messages, &audio, &capture);
        let manager = Rc::new(Self {
            app: app.clone(),
            windows: PerMonitor::new(),
            sway,
            audio,
            mpris: posture_system::mpris::MprisService::start(),
            tray,
            messages,
            shelf,
            modules,
            open_page,
            toggle_panel,
        });

        // One bar per output, following hotplug. Weak: the manager owns
        // the set, and the set's build must not own the manager.
        manager.windows.once_named();
        let weak = Rc::downgrade(&manager);
        manager.windows.watch(move |monitor| {
            let manager = weak.upgrade().expect("the bar manager outlives its bars");
            // build_bar_window maps the window itself (Reveal enter).
            build_bar_window(&manager, monitor)
        });

        manager
    }

    /// Open the card with the windows that are put away, or close it: on the
    /// screen with the focus, or on the first bar when that has none.
    pub fn toggle_shelf(&self) -> Opened {
        let output = posture_base_core::sway::ipc::focused_output_from(Some(&self.sway));
        let output = output.as_deref();
        let mut on = false;
        self.windows.for_each(|bar| on |= bar.shelf.is_on(output));
        let mut opened = None;
        self.windows.for_each(|bar| {
            if opened.is_none() && (!on || bar.shelf.is_on(output)) {
                opened = Some(bar.shelf.toggle());
            }
        });
        opened.unwrap_or(Opened::NoTray)
    }

    /// Route a volume/brightness OSD into the decision slot of every bar,
    /// like the center card, which is on every output too: a key press has
    /// no output. `false` when no bar exists, so the caller falls back to
    /// the center-screen card.
    pub fn interject(&self, icon: &str, fraction: f64, text: &str) -> bool {
        self.windows
            .for_each(|bar| bar.decision.interject(icon, fraction, text));
        !self.windows.is_empty()
    }
}

fn build_bar_window(bar: &BarManager, monitor: &gdk::Monitor) -> BarWindow {
    let BarManager {
        app,
        sway,
        audio,
        mpris,
        tray,
        messages,
        shelf,
        modules,
        open_page,
        toggle_panel,
        ..
    } = bar;
    let toggle_panel = toggle_panel.clone();
    // Waybar's mainBar geometry: bottom card, 38px, insets matching sway's
    // `gaps inner 4` so card edges align with tiled window edges. Top, with
    // an exclusive zone, so tiled windows sit above the bar and its margins
    // while the overlay surfaces still stack over it. Stretched between
    // left and right, so the compositor sets its width (Surface keeps it
    // resizable).
    let surface = Surface::builder(app, Namespace::Bar)
        .monitor(Some(monitor))
        .layer(Layer::Top)
        .anchor(&[Edge::Bottom, Edge::Left, Edge::Right])
        .margin(Edge::Right, INSET)
        .margin(Edge::Bottom, INSET)
        .margin(Edge::Left, INSET)
        .height(posture_tokens::BAR_HEIGHT as i32)
        .exclusive()
        .card(posture_ui::ui::Card::Thin)
        // Enter: fade + short settle up from below the surface edge, per bar
        // window (so hotplugged outputs get it too).
        .slide(gtk4::Orientation::Vertical, anim::SLIDE_PX)
        .build();
    let window = surface.window().clone();
    // The whole 38px: the root is a box, and the bar's card fills it.
    if let Some(slide) = surface.slide() {
        slide.set_vexpand(true);
    }

    // Pane/content split for the enter transition (motion on glass,
    // anim.rs): `root` carries the thin glass card so its tint lands with
    // the frost in one step, while the clusters on it fade over the full
    // enter.
    let root = surface.card().clone();

    // CenterBox, not Box: the center slot must stay screen-centered
    // regardless of how the left/right clusters grow.
    let content = gtk4::CenterBox::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .hexpand(true)
        // The card is a vertical box; the clusters take its whole height,
        // as they did in a horizontal one.
        .vexpand(true)
        .build();

    let left = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .build();
    left.append(&start::build(toggle_panel));
    // No per-output argument: the strip states the world identically on
    // every bar, and its groups say which screen each workspace is on.
    left.append(&workspaces::build(sway));
    // What is on no workspace comes right after them.
    let (put_away, shelf) = shelf::build(shelf, monitor);
    left.append(&put_away);
    // Center: the decision slot — the critical battery, empty at nominal
    // (`decision.rs`).
    let center = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .build();
    let decision = decision::DecisionSlot::build();
    center.append(decision.widget());
    let right = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .build();
    // Right cluster order: media mark, pins, messages, tray,
    // hazard lane, then the instrument track. Media, messages and tray follow
    // the Bar tab's switches themselves because they also hide while empty.
    right.append(&media::build(mpris, audio));
    // Where pinned workspaces live when they are not floating (jump/pin.rs).
    right.append(&pins::build());
    // Messages come before the tray: Slack hides to the tray with an `Active`
    // item that the tray below never shows.
    let chat = messages::build(messages, tray);
    right.append(&chat);
    places::follow(&window, monitor, shelf.clone(), (messages, &chat), sway);
    right.append(&tray::build(tray));
    right.append(&hazards::build(sway, audio));
    // Battery + status instruments + clock sit in one unified glass
    // tray, separated only at true semantic boundaries by subtle inset
    // hairlines rather than per-icon table fences.
    let track = posture_ui::ui::segmented();
    track.add_css_class("bar-track");
    if let Some(bat) = battery::build({
        // The decision slot's battery occupant rides this segment's 30 s
        // poll instead of polling on its own.
        let slot = decision.clone();
        move |bat| slot.set_battery(bat)
    }) {
        track.append(&follow_setting(bat, |s| s.bar().battery));
    }
    if let Some(presence) = presence::build() {
        // The mark says why the session locks, or does not, when you leave:
        // with that lock off it has nothing to say.
        track.append(&follow_setting(presence, |s| {
            s.bar().presence && s.idle().walk_away_lock
        }));
    }
    // Each follows its own switch: it also hides while it is idle.
    for module in modules.iter() {
        track.append(&modules::build(module, open_page));
    }
    track.append(&follow_setting(look_mode::build(), |s| s.bar().look_mode));
    track.append(&posture_ui::ui::bar_divider());
    track.append(&clock::build());
    right.append(&track);

    content.set_start_widget(Some(&left));
    content.set_center_widget(Some(&center));
    content.set_end_widget(Some(&right));
    root.append(&content);
    surface.set_content(&content);

    // Height forensics at map time: the surface only honours the requested
    // 38px if no cluster's minimum exceeds it, and a single padded widget
    // silently grows the whole bar. Log the offenders instead of guessing.
    {
        let (left, center, right, root) =
            (left.clone(), center.clone(), right.clone(), root.clone());
        window.connect_map(move |_| {
            for (name, w) in [
                ("root", root.upcast_ref::<gtk4::Widget>()),
                ("left", left.upcast_ref()),
                ("center", center.upcast_ref()),
                ("right", right.upcast_ref()),
            ] {
                let (min, nat, _, _) = w.measure(gtk4::Orientation::Vertical, -1);
                log::debug!("bar height: {name} min={min} nat={nat}");
            }
        });
    }

    // The exclusive zone is a property of the mapped surface, so tiled
    // windows take their final size on frame one: only render nodes move.
    // Bars never hide.
    surface.show();

    BarWindow {
        surface,
        decision,
        shelf,
    }
}

/// Show `widget` while `wanted` says so, now and on every settings change,
/// for as long as `widget` lives.
fn follow_setting<W: IsA<gtk4::Widget> + IsA<glib::Object>>(
    widget: W,
    wanted: fn(&posture_model::store::Settings) -> bool,
) -> W {
    let shown = move || posture_model::store::with(wanted);
    widget.set_visible(shown());
    posture_model::store::watch(&widget, move |widget| widget.set_visible(shown()));
    widget
}
