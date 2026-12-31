//! Audio section: output and input, their devices, and every application's
//! volume.
//!
//! All state comes from [`posture_audio`], which follows the sound
//! server's events. This file draws it, and draws it in place: device rows
//! and application rows are kept per id and updated, and a list is rebuilt
//! only when its members change. It used to rebuild every row on every
//! event, and since moving a slider is itself an event, the application
//! slider under the pointer was replaced mid-drag. A slider being held is
//! also never moved by an incoming snapshot ([`hold_guard`]).
//!
//! There is one widget, [`SoundControls`], in two places: the launcher's page
//! ([`AudioSection`]) and the Sound page of the settings, which frames each
//! part as a group of its own. Both draw the same service.
//!
//! The input meter records the microphone, so it runs only when asked
//! ("Test microphone"), for at most [`METER_SECONDS`], and stops when the
//! page leaves the screen. The other place may be testing too, so each only
//! says that it wants the level (`AudioService::want_level`). The service
//! leaves its stream out of the recorder list, so the microphone indicator
//! does not report the panel.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_audio::{
    AudioService, AudioState, Card, Command, Device, DeviceKind, HeadsetUse, Stream, VolumeState,
};
use posture_base_core::service::Wanted;
use posture_base_core::spawn::Timeout;
use posture_devices as devices;
use posture_devices::DeviceKey;
use posture_ui::ui;
use posture_ui::ui::icons;

/// How long one microphone test records.
const METER_SECONDS: u32 = 20;

fn volume_icon(state: &VolumeState, is_mic: bool) -> &'static str {
    icons::volume_icon(state.volume, state.muted, is_mic)
}

fn pct_text(vol: f64) -> String {
    format!("{}%", (vol * 100.0).round() as u32)
}

/// The glyph for a device of `kind`.
pub fn device_glyph(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Speakers => icons::SPEAKERS,
        DeviceKind::Headphones => icons::HEADPHONES,
        DeviceKind::Headset => icons::HEADSET,
        DeviceKind::Hdmi => icons::TV,
        DeviceKind::Bluetooth => icons::BLUETOOTH,
        DeviceKind::Usb => icons::USB,
        DeviceKind::Microphone => icons::MIC,
        DeviceKind::Webcam => icons::WEBCAM,
    }
}

/// A flag that is true while the pointer holds `scale`, so a snapshot never
/// moves a slider out from under a drag.
fn hold_guard(scale: &gtk4::Scale) -> Rc<Cell<bool>> {
    let held = Rc::new(Cell::new(false));
    let press = gtk4::GestureClick::new();
    press.set_button(0);
    press.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let held = held.clone();
        press.connect_pressed(move |_, _, _, _| held.set(true));
    }
    {
        let held = held.clone();
        press.connect_released(move |_, _, _, _| held.set(false));
    }
    {
        let held = held.clone();
        press.connect_stopped(move |_| held.set(false));
    }
    scale.add_controller(press);
    held
}

// ── Volume row ────────────────────────────────────────────────────────────────

struct VolumeRow {
    container: gtk4::Box,
    icon_btn: gtk4::Button,
    icon: gtk4::Label,
    scale: gtk4::Scale,
    pct_label: gtk4::Label,
    held: Rc<Cell<bool>>,
}

impl VolumeRow {
    fn new(is_mic: bool) -> Self {
        // 0–150 %: 150 is the over-amplification ceiling.
        let r = ui::slider_row(
            if is_mic {
                icons::MIC
            } else {
                icons::SPEAKER_HIGH
            },
            0.0,
            150.0,
            1.0,
        );
        ui::glyph::adopt(&r.icon, ui::Text::Title, ui::Tone::Fg);
        let icon_btn = r.icon_button(if is_mic { "Mute input" } else { "Mute output" });
        r.scale
            .add_mark(100.0, gtk4::PositionType::Bottom, Some("100%"));
        r.value.set_text("0%");
        r.value.set_width_chars(5);
        ui::a11y::name(&r.scale, if is_mic { "Input volume" } else { "Volume" });
        ui::a11y::say_value(&r.scale, |v| format!("{v:.0}%"));
        let held = hold_guard(&r.scale);
        VolumeRow {
            container: r.root,
            icon_btn,
            icon: r.icon,
            scale: r.scale,
            pct_label: r.value,
            held,
        }
    }

    fn update(&self, state: &VolumeState, is_mic: bool) {
        self.icon.set_label(volume_icon(state, is_mic));
        ui::set_tone(
            &self.icon,
            if state.muted {
                ui::Tone::Danger
            } else {
                ui::Tone::Fg
            },
        );
        if self.held.get() {
            return;
        }
        self.scale.set_value((state.volume * 100.0).round());
        self.pct_label.set_text(&if state.muted {
            "Muted".to_string()
        } else {
            pct_text(state.volume)
        });
        ui::set_over_range(&self.scale, state.volume > 1.0);
        ui::set_muted(&self.scale, state.muted);
    }
}

// ── Device picker ─────────────────────────────────────────────────────────────

/// A list of devices, the default one selected; keyed by id and updated in
/// place. Shared by the section and the media popover's output picker.
pub struct DevicePicker {
    pub container: gtk4::Box,
    rows: RefCell<HashMap<String, (gtk4::Box, gtk4::Button, ui::Row)>>,
    order: RefCell<Vec<String>>,
    on_select: Rc<dyn Fn(String)>,
}

/// What the person reads for an output or input: the name they gave it,
/// else the automatic one.
pub fn shown_name(d: &Device) -> String {
    let key = (!d.bluetooth).then(|| DeviceKey::Audio(d.id.clone()));
    devices::display_name(key.as_ref(), &d.name)
}

impl DevicePicker {
    pub fn new(on_select: impl Fn(String) + 'static) -> Rc<Self> {
        Rc::new(DevicePicker {
            container: ui::vbox(1),
            rows: RefCell::default(),
            order: RefCell::default(),
            on_select: Rc::new(on_select),
        })
    }

    pub fn update(&self, devices: &[Device]) {
        let ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
        let mut rows = self.rows.borrow_mut();
        if *self.order.borrow() != ids {
            ui::clear_children(&self.container);
            rows.retain(|id, _| ids.contains(id));
            for d in devices {
                let (line, _, _) = rows.entry(d.id.clone()).or_insert_with(|| {
                    let (button, row) = ui::row_button(device_glyph(d.kind), &d.name, &d.detail);
                    button.set_hexpand(true);
                    let (on_select, id) = (self.on_select.clone(), d.id.clone());
                    button.connect_clicked(move |_| on_select(id.clone()));
                    let line = ui::hbox(1);
                    line.append(&button);
                    // Bluetooth devices are named by BlueZ: renamed on the
                    // Bluetooth page, which the name here then follows.
                    if !d.bluetooth {
                        let key = DeviceKey::Audio(d.id.clone());
                        let title = row.title.clone();
                        let shown = move || title.label().to_string();
                        line.append(&crate::rename::button(
                            &button,
                            shown,
                            &d.name,
                            move |name| devices::rename(&key, &name),
                        ));
                    }
                    (line, button, row)
                });
                self.container.append(line);
            }
            *self.order.borrow_mut() = ids;
        }
        for d in devices {
            let Some((_, button, row)) = rows.get(&d.id) else {
                continue;
            };
            row.icon.set_label(device_glyph(d.kind));
            row.title.set_label(&shown_name(d));
            let detail = if d.available {
                d.detail.clone()
            } else if d.detail.is_empty() {
                "Not plugged in".to_string()
            } else {
                format!("{} · not plugged in", d.detail)
            };
            row.subtitle.set_label(&detail);
            row.subtitle.set_visible(!detail.is_empty());
            ui::set_selected(button, d.is_default);
            button.set_sensitive(d.available || d.is_default);
            // The server's own description, so the technical name stays
            // findable behind a name the person gave.
            let action = if d.is_default {
                "In use"
            } else {
                "Use this device"
            };
            button.set_tooltip_text(Some(&format!("{action} · {}", d.description)));
        }
    }
}

impl DevicePicker {
    /// The keyboard to the device in use.
    fn focus_default(&self, devices: &[Device]) {
        let rows = self.rows.borrow();
        if let Some((_, button, _)) =
            (devices.iter().find(|d| d.is_default)).and_then(|d| rows.get(&d.id))
        {
            button.grab_focus();
        }
    }
}

// ── Application mixer ─────────────────────────────────────────────────────────

struct AppRow {
    root: gtk4::Box,
    name: gtk4::Label,
    mute: gtk4::Button,
    glyph: gtk4::Label,
    scale: gtk4::Scale,
    pct: gtk4::Label,
    held: Rc<Cell<bool>>,
    /// The mute button's next action, read by its handler.
    muted: Rc<Cell<bool>>,
    updating: Rc<Cell<bool>>,
}

impl AppRow {
    fn new(audio: &Rc<AudioService>, stream: &Stream) -> Self {
        let r = ui::slider_row(icons::SPEAKER_HIGH, 0.0, 150.0, 1.0);
        ui::glyph::adopt(&r.icon, ui::Text::Title, ui::Tone::Fg);
        let glyph = r.icon.clone();
        let mute = r.icon_button("Mute");
        // The application's own icon beside its name, when the theme has it.
        let identity = ui::hbox(2);
        if let Some(icon) = stream.icon.as_deref().filter(|i| icon_exists(i)) {
            let image = gtk4::Image::from_icon_name(icon);
            image.set_pixel_size(20);
            identity.append(&image);
        }
        let name = ui::text(&stream.name, ui::Text::Body, ui::Tone::Fg);
        name.set_width_chars(9);
        name.set_max_width_chars(12);
        name.set_xalign(0.0);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        identity.append(&name);
        r.root.insert_child_after(&identity, Some(&mute));
        r.value.set_width_chars(5);
        ui::a11y::label(&r.scale, &name);
        ui::a11y::say_value(&r.scale, |v| format!("{v:.0}%"));
        let held = hold_guard(&r.scale);
        let muted = Rc::new(Cell::new(stream.volume.muted));
        let updating = Rc::new(Cell::new(false));
        {
            let (audio, muted, index) = (audio.clone(), muted.clone(), stream.index);
            mute.connect_clicked(move |_| {
                audio.send(Command::SetStreamMute {
                    index,
                    mute: !muted.get(),
                });
            });
        }
        {
            let (audio, index, pct, updating) = (
                audio.clone(),
                stream.index,
                r.value.clone(),
                updating.clone(),
            );
            r.scale.connect_value_changed(move |scale| {
                if updating.get() {
                    return;
                }
                let level = scale.value() / 100.0;
                audio.send(Command::SetStreamVolume { index, level });
                pct.set_text(&pct_text(level));
                ui::set_over_range(scale, level > 1.0);
            });
        }
        AppRow {
            root: r.root,
            name,
            mute,
            glyph,
            scale: r.scale,
            pct: r.value,
            held,
            muted,
            updating,
        }
    }

    fn update(&self, stream: &Stream) {
        self.name.set_label(&stream.name);
        self.muted.set(stream.volume.muted);
        self.glyph.set_label(volume_icon(&stream.volume, false));
        ui::set_tone(
            &self.glyph,
            if stream.volume.muted {
                ui::Tone::Danger
            } else {
                ui::Tone::Fg
            },
        );
        let press = if stream.volume.muted {
            "Unmute"
        } else {
            "Mute"
        };
        self.mute.set_tooltip_text(Some(press));
        ui::a11y::name(&self.mute, &format!("{press} {}", stream.name));
        ui::set_tone(
            &self.name,
            if stream.volume.muted {
                ui::Tone::Muted
            } else {
                ui::Tone::Fg
            },
        );
        if self.held.get() {
            return;
        }
        self.updating.set(true);
        self.scale.set_value((stream.volume.volume * 100.0).round());
        self.updating.set(false);
        self.pct.set_text(&if stream.volume.muted {
            "Muted".to_string()
        } else {
            pct_text(stream.volume.volume)
        });
        ui::set_over_range(&self.scale, stream.volume.volume > 1.0);
        ui::set_muted(&self.scale, stream.volume.muted);
    }
}

fn icon_exists(name: &str) -> bool {
    gtk4::gdk::Display::default()
        .map(|d| gtk4::IconTheme::for_display(&d).has_icon(name))
        .unwrap_or(false)
}

// ── Headsets ──────────────────────────────────────────────────────────────────

/// A headset's choice between its two modes, and the microphone that the
/// server does not list while the headset plays music.
struct HeadsetRow {
    uses: gtk4::Box,
    title: gtk4::Label,
    chips: [(HeadsetUse, gtk4::Button); 2],
    microphone: gtk4::Box,
    microphone_title: gtk4::Label,
    microphone_detail: gtk4::Label,
    use_microphone: gtk4::Button,
}

const CHANGES: &str = "Changes the headset to calls";

impl HeadsetRow {
    fn new(audio: &Rc<AudioService>, card: u32, place: Place) -> Self {
        // The launcher is too narrow for the question and its answers on one
        // line.
        let uses = match place {
            Place::Launcher => ui::vbox(1),
            Place::Settings => ui::hbox(3),
        };
        uses.add_css_class("sound-headset");
        let title = ui::text("", ui::Text::Body, ui::Tone::Fg);
        title.set_hexpand(true);
        title.set_xalign(0.0);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        uses.append(&title);
        let group = ui::pill_group(1);
        group.set_accessible_role(gtk4::AccessibleRole::Group);
        group.set_valign(gtk4::Align::Center);
        if place == Place::Launcher {
            group.set_halign(gtk4::Align::Start);
        }
        ui::a11y::label(&group, &title);
        let chips = [
            (HeadsetUse::Music, "Music: best sound"),
            (HeadsetUse::Calls, "Calls: with its microphone"),
        ]
        .map(|(what, words)| {
            let chip = ui::chip(ui::Face::Label(words));
            let audio = audio.clone();
            chip.connect_clicked(move |_| audio.use_headset(card, what));
            group.append(&chip);
            (what, chip)
        });
        uses.append(&group);

        let row = ui::row(icons::HEADSET, "", CHANGES);
        let use_microphone = ui::button_with(
            ui::Face::Label("Use"),
            ui::Kind::Secondary,
            ui::Size::Normal,
        );
        use_microphone.set_valign(gtk4::Align::Center);
        ui::a11y::describe(&use_microphone, &row.subtitle);
        {
            let audio = audio.clone();
            // It stays a button while the headset changes: made insensitive
            // it would drop the keyboard's focus.
            use_microphone.connect_clicked(move |_| {
                if audio.awaited_microphone() != Some(card) {
                    audio.use_headset_microphone(card);
                }
            });
        }
        row.root.append(&use_microphone);
        HeadsetRow {
            uses,
            title,
            chips,
            microphone: row.root,
            microphone_title: row.title,
            microphone_detail: row.subtitle,
            use_microphone,
        }
    }

    /// `only` is false when there is more than one headset, and each needs
    /// its name.
    fn update(&self, card: &Card, only: bool, hidden: bool, awaited: bool) {
        self.uses.set_visible(card.has_both_uses());
        self.title.set_label(&if only {
            "Use the headset for".to_string()
        } else {
            format!("Use {} for", card.title)
        });
        for (what, chip) in &self.chips {
            let on = card.used_for() == Some(*what);
            ui::set_selected(chip, on);
            chip.update_state(&[gtk4::accessible::State::Pressed(if on {
                gtk4::AccessibleTristate::True
            } else {
                gtk4::AccessibleTristate::False
            })]);
        }
        let name = if only {
            "Headset microphone".to_string()
        } else {
            format!("{} microphone", card.title)
        };
        self.microphone.set_visible(hidden);
        self.microphone_title.set_label(&name);
        ui::a11y::name(&self.use_microphone, &format!("Use {name}"));
        let detail = if awaited {
            "Changing the headset to calls…"
        } else {
            CHANGES
        };
        self.microphone_detail.set_label(detail);
    }
}

// ── The controls ──────────────────────────────────────────────────────────────

/// Where [`SoundControls`] stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// One column: each part has its name over it, and a list of one device
    /// is left out.
    Launcher,
    /// Each part in a group that has its name.
    Settings,
}

/// Everything about sound that can be set, in four parts that whoever builds
/// it puts where they belong. A part hides itself when it has nothing to say,
/// so a frame around it follows its visibility.
pub struct SoundControls {
    /// The volume, the outputs, and what a headset is used for.
    pub output: gtk4::Box,
    /// The volume of each app that plays.
    pub apps: gtk4::Box,
    /// The microphone, the inputs and the test.
    pub input: gtk4::Box,
    /// In place of the others while the sound server does not answer.
    pub unavailable: gtk4::Box,
    parts: Rc<Parts>,
    audio: Rc<AudioService>,
}

struct Parts {
    place: Place,
    output: gtk4::Box,
    apps: gtk4::Box,
    input: gtk4::Box,
    unavailable: gtk4::Box,
    sink_row: VolumeRow,
    outputs_head: Option<gtk4::Label>,
    outputs: Rc<DevicePicker>,
    /// By the card's index.
    headsets: RefCell<Vec<(u32, HeadsetRow)>>,
    uses: gtk4::Box,
    microphones: gtk4::Box,
    app_list: gtk4::Box,
    app_rows: RefCell<HashMap<u32, AppRow>>,
    app_order: RefCell<Vec<u32>>,
    source_row: VolumeRow,
    inputs: Rc<DevicePicker>,
    test_line: gtk4::Box,
    meter_btn: gtk4::Button,
    meter: gtk4::ProgressBar,
    /// While this place tests the microphone.
    metering: RefCell<Option<Wanted>>,
    meter_timer: Timeout,
    updating: Cell<bool>,
}

impl SoundControls {
    pub fn new(audio: Rc<AudioService>, place: Place) -> Self {
        let head = |title: &str| {
            (place == Place::Launcher).then(|| {
                let head = ui::overline(title, ui::Tone::Muted);
                head.set_xalign(0.0);
                head
            })
        };
        let step = match place {
            Place::Launcher => 3,
            Place::Settings => 1,
        };

        let output = ui::vbox(step);
        let sink_row = VolumeRow::new(false);
        output.append(&sink_row.container);
        let outputs_head = head("Output");
        if let Some(head) = &outputs_head {
            output.append(head);
        }
        let outputs = {
            let audio = audio.clone();
            DevicePicker::new(move |id| audio.send(Command::SetDefaultSink(id)))
        };
        output.append(&outputs.container);
        let uses = ui::vbox(1);
        output.append(&uses);

        let apps = ui::vbox(step);
        if let Some(head) = head("Apps") {
            apps.append(&head);
        }
        let app_list = ui::vbox(1);
        apps.append(&app_list);

        let input = ui::vbox(step.min(2));
        if let Some(head) = head("Input") {
            input.append(&head);
        }
        let source_row = VolumeRow::new(true);
        input.append(&source_row.container);
        let inputs = {
            let audio = audio.clone();
            DevicePicker::new(move |id| audio.send(Command::SetDefaultSource(id)))
        };
        input.append(&inputs.container);
        let microphones = ui::vbox(1);
        input.append(&microphones);
        let test_line = ui::hbox(3);
        test_line.add_css_class("sound-test");
        // Normal, not Small: it ends the section's body, --space-2 in from
        // its corner, where only a 32px capsule is concentric (§3.6).
        let meter_btn = ui::button_with(
            ui::Face::Label("Test microphone"),
            ui::Kind::Secondary,
            ui::Size::Normal,
        );
        let meter = ui::progress(0.0);
        meter.set_hexpand(true);
        meter.set_valign(gtk4::Align::Center);
        meter.set_visible(false);
        test_line.append(&meter_btn);
        test_line.append(&meter);
        input.append(&test_line);

        let unavailable = Self::build_unavailable(&audio);

        let parts = Rc::new(Parts {
            place,
            output,
            apps,
            input,
            unavailable,
            sink_row,
            outputs_head,
            outputs,
            headsets: RefCell::default(),
            uses,
            microphones,
            app_list,
            app_rows: RefCell::default(),
            app_order: RefCell::default(),
            source_row,
            inputs,
            test_line,
            meter_btn,
            meter,
            metering: RefCell::default(),
            meter_timer: Timeout::new(),
            updating: Cell::new(false),
        });
        connect_signals(&parts, &audio);
        parts.apply(&audio);
        follow(&parts, &audio);
        SoundControls {
            output: parts.output.clone(),
            apps: parts.apps.clone(),
            input: parts.input.clone(),
            unavailable: parts.unavailable.clone(),
            parts,
            audio,
        }
    }

    fn build_unavailable(audio: &Rc<AudioService>) -> gtk4::Box {
        let root = ui::vbox(3);
        root.add_css_class("sound-unavailable");
        let words = ui::text(
            "The sound server is not answering. The controls come back when it does.",
            ui::Text::Body,
            ui::Tone::Muted,
        );
        words.set_wrap(true);
        words.set_xalign(0.0);
        root.append(&words);
        let again = ui::button("Try again", ui::Kind::Secondary);
        again.set_halign(gtk4::Align::Start);
        ui::a11y::describe(&again, &words);
        let (audio, trying) = (audio.clone(), Timeout::new());
        again.connect_clicked(move |b| {
            audio.try_again();
            // It answers in a moment or not at all: say that it was tried.
            b.set_label("Trying…");
            ui::a11y::say(b, "Trying the sound server again");
            let b = b.downgrade();
            trying.arm(std::time::Duration::from_secs(1), move || {
                if let Some(b) = b.upgrade() {
                    b.set_label("Try again");
                }
            });
        });
        root.append(&again);
        root
    }

    /// Redraw from the service's current snapshot.
    pub fn refresh(&self) {
        self.parts.apply(&self.audio);
    }
}

/// Tied to the output's box, and holding the rest weakly: both places are
/// dropped while they are closed and built again on open.
fn follow(parts: &Rc<Parts>, audio: &Rc<AudioService>) {
    let owner = parts.output.clone();
    let redraw = {
        let (parts, audio) = (Rc::downgrade(parts), audio.clone());
        move || {
            if let Some(parts) = parts.upgrade() {
                parts.apply(&audio);
            }
        }
    };
    {
        let redraw = redraw.clone();
        audio.changes().watch(&owner, move |_| redraw());
    }
    // A rename and the volume keys' limit land in the settings, not in the
    // server's state.
    {
        let redraw = redraw.clone();
        devices::watch(&owner, move |_| redraw());
    }
    posture_model::store::watch_section(&owner, |s| s.keys().volume_boost, move |_, _| redraw());
    let (parts, audio_c) = (Rc::downgrade(parts), audio.clone());
    audio.level_changes().watch(&owner, move |_| {
        if let Some(parts) = parts.upgrade()
            && parts.metering.borrow().is_some()
        {
            parts.show_level(audio_c.level());
        }
    });
}

fn connect_signals(parts: &Rc<Parts>, audio: &Rc<AudioService>) {
    for (row, mute, set) in [
        (
            &parts.sink_row,
            Command::ToggleSinkMute,
            Command::SetSinkVolume as fn(f64) -> Command,
        ),
        (
            &parts.source_row,
            Command::ToggleSourceMute,
            Command::SetSourceVolume,
        ),
    ] {
        {
            let audio = audio.clone();
            row.icon_btn
                .connect_clicked(move |_| audio.send(mute.clone()));
        }
        let (parts, audio) = (Rc::downgrade(parts), audio.clone());
        let pct = row.pct_label.downgrade();
        row.scale.connect_value_changed(move |scale| {
            if parts.upgrade().is_none_or(|p| p.updating.get()) {
                return;
            }
            let level = scale.value() / 100.0;
            audio.send(set(level));
            if let Some(pct) = pct.upgrade() {
                pct.set_text(&pct_text(level));
            }
            ui::set_over_range(scale, level > 1.0);
        });
    }
    // The microphone test: on for METER_SECONDS, or until pressed again or
    // the page leaves the screen.
    {
        let (weak, audio) = (Rc::downgrade(parts), audio.clone());
        parts.meter_btn.connect_clicked(move |_| {
            if let Some(parts) = weak.upgrade() {
                let on = parts.metering.borrow().is_none();
                parts.test_microphone(on.then_some(&*audio));
            }
        });
    }
    let weak = Rc::downgrade(parts);
    parts.input.connect_unmap(move |_| {
        if let Some(parts) = weak.upgrade() {
            parts.test_microphone(None);
        }
    });
}

impl Parts {
    fn apply(&self, audio: &Rc<AudioService>) {
        let s = &audio.snapshot();
        self.unavailable.set_visible(!s.connected);
        self.output.set_visible(s.connected);
        self.apps.set_visible(s.connected && !s.streams.is_empty());
        let hidden: Vec<u32> = s.hidden_microphones().map(|c| c.index).collect();
        self.input
            .set_visible(s.connected && (s.source.is_some() || !hidden.is_empty()));
        if !s.connected {
            return;
        }
        self.updating.set(true);
        // "Volume past 100%": the rail ends where the keys do.
        let ceiling = posture_model::store::current().keys().volume_ceiling() * 100.0;
        if self.sink_row.scale.adjustment().upper() != ceiling {
            self.sink_row.scale.set_range(0.0, ceiling);
        }
        if let Some(state) = &s.sink {
            self.sink_row.update(state, false);
        }
        let list_of_one = self.place == Place::Settings;
        self.outputs.update(&s.sinks);
        let shown = s.sinks.len() > usize::from(!list_of_one);
        self.outputs.container.set_visible(shown);
        if let Some(head) = &self.outputs_head {
            head.set_visible(shown);
        }

        let had_focus = self.microphones.focus_child().is_some();
        self.apply_headsets(audio, &s.cards, &hidden);
        self.apply_apps(audio, &s.streams);

        self.source_row.container.set_visible(s.source.is_some());
        self.test_line.set_visible(s.source.is_some());
        if let Some(state) = &s.source {
            self.source_row.update(state, true);
        }
        self.inputs.update(&s.sources);
        // With the microphone of a headset under it, the one in use shows
        // what it is chosen instead of.
        self.inputs
            .container
            .set_visible(list_of_one || s.sources.len() + hidden.len() > 1);
        // The row whose "Use" was pressed goes: on to the input that came.
        if had_focus && hidden.is_empty() {
            self.inputs.focus_default(&s.sources);
        }
        self.updating.set(false);
    }

    fn apply_headsets(&self, audio: &Rc<AudioService>, cards: &[Card], hidden: &[u32]) {
        let cards: Vec<&Card> = cards
            .iter()
            .filter(|c| c.has_both_uses() || hidden.contains(&c.index))
            .collect();
        let mut rows = self.headsets.borrow_mut();
        if !rows
            .iter()
            .map(|(index, _)| *index)
            .eq(cards.iter().map(|c| c.index))
        {
            ui::clear_children(&self.uses);
            ui::clear_children(&self.microphones);
            *rows = cards
                .iter()
                .map(|card| {
                    let row = HeadsetRow::new(audio, card.index, self.place);
                    self.uses.append(&row.uses);
                    self.microphones.append(&row.microphone);
                    (card.index, row)
                })
                .collect();
        }
        for (card, (index, row)) in cards.iter().zip(rows.iter()) {
            row.update(
                card,
                cards.len() == 1,
                hidden.contains(index),
                audio.awaited_microphone() == Some(*index),
            );
        }
        self.uses.set_visible(!rows.is_empty());
        self.microphones.set_visible(!hidden.is_empty());
    }

    fn apply_apps(&self, audio: &Rc<AudioService>, streams: &[Stream]) {
        let order: Vec<u32> = streams.iter().map(|s| s.index).collect();
        let mut rows = self.app_rows.borrow_mut();
        if *self.app_order.borrow() != order {
            ui::clear_children(&self.app_list);
            rows.retain(|index, _| order.contains(index));
            for stream in streams {
                let row = rows
                    .entry(stream.index)
                    .or_insert_with(|| AppRow::new(audio, stream));
                self.app_list.append(&row.root);
            }
            *self.app_order.borrow_mut() = order;
        }
        for stream in streams {
            if let Some(row) = rows.get(&stream.index) {
                row.update(stream);
            }
        }
    }

    fn show_level(&self, level: f32) {
        self.meter.set_fraction(f64::from(level).sqrt());
    }

    /// Start the microphone test with the service, or stop it.
    fn test_microphone(self: &Rc<Self>, on: Option<&AudioService>) {
        self.meter_timer.cancel();
        self.metering.replace(on.map(AudioService::want_level));
        self.meter.set_visible(on.is_some());
        self.meter.set_fraction(0.0);
        self.meter_btn.set_label(if on.is_some() {
            "Stop test"
        } else {
            "Test microphone"
        });
        if on.is_some() {
            let weak = Rc::downgrade(self);
            self.meter_timer.arm(
                std::time::Duration::from_secs(METER_SECONDS.into()),
                move || {
                    if let Some(parts) = weak.upgrade() {
                        parts.test_microphone(None);
                    }
                },
            );
        }
    }
}

// ── The launcher's page ───────────────────────────────────────────────────────

/// [`SoundControls`] under a header with the output's name and level.
pub struct AudioSection {
    section: ui::Section,
    controls: SoundControls,
}

impl AudioSection {
    pub fn new(audio: Rc<AudioService>) -> Self {
        let section = ui::section(icons::SPEAKER_HIGH, "Audio", "—");
        ui::glyph::adopt(&section.icon, ui::Text::Title, ui::Tone::Fg);
        let controls = SoundControls::new(audio.clone(), Place::Launcher);
        let content = ui::vbox(3);
        for part in [
            &controls.unavailable,
            &controls.output,
            &controls.apps,
            &controls.input,
        ] {
            content.append(part);
        }
        section.body.append(&content);

        // The full mixer, for routing and per-port settings, when installed.
        let advanced = ["pavucontrol", "helvum"]
            .into_iter()
            .find(|p| glib::find_program_in_path(p).is_some());
        if let Some(program) = advanced {
            let open = ui::button("Sound mixer…", ui::Kind::Secondary);
            open.set_halign(gtk4::Align::Start);
            open.connect_clicked(move |_| {
                let _ = std::process::Command::new(program).spawn();
            });
            section.body.append(&open);
        }

        let summarise = {
            let (icon, summary) = (section.icon.downgrade(), section.summary.downgrade());
            let audio = audio.clone();
            move || {
                if let (Some(icon), Some(summary)) = (icon.upgrade(), summary.upgrade()) {
                    let (glyph, words) = summary_of(&audio.snapshot());
                    icon.set_label(glyph);
                    summary.set_label(&words);
                }
            }
        };
        summarise();
        {
            let summarise = summarise.clone();
            audio.changes().watch(&section.root, move |_| summarise());
        }
        devices::watch(&section.root, move |_| summarise());
        AudioSection { section, controls }
    }

    /// Redraw from the service's current snapshot.
    pub fn refresh(&self) {
        self.controls.refresh();
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.section.root
    }

    /// The Helm page keeps the header (it carries the output's name and
    /// level) and opens the body under it.
    pub fn expand_for_page(&self) {
        self.section.set_open(true);
    }

    /// Dev preview: the open body, and the meter as if a test were running.
    pub fn expand_for_preview(&self) {
        self.expand_for_page();
        let (parts, audio) = (&self.controls.parts, &self.controls.audio);
        parts.test_microphone(Some(audio));
        parts.show_level(audio.level());
    }
}

/// The header's glyph and words for `s`.
fn summary_of(s: &AudioState) -> (&'static str, String) {
    if !s.connected {
        return (icons::SPEAKER_MUTED, "Unavailable".into());
    }
    let Some(state) = &s.sink else {
        return (icons::SPEAKER_MUTED, "No output".into());
    };
    let output = s.sinks.iter().find(|d| d.is_default);
    let name = output.map_or_else(|| "Output".to_string(), shown_name);
    let level = if state.muted {
        "Muted".to_string()
    } else {
        pct_text(state.volume)
    };
    (volume_icon(state, false), format!("{level} · {name}"))
}

/// "Play on": the outputs as a picker, for the media popover. Hidden when
/// there is only one output to choose.
pub fn output_picker(audio: &Rc<AudioService>) -> gtk4::Box {
    let root = ui::vbox(1);
    let head = ui::overline("Play on", ui::Tone::Muted);
    head.set_xalign(0.0);
    root.append(&head);
    let picker = {
        let audio = audio.clone();
        DevicePicker::new(move |id| audio.send(Command::SetDefaultSink(id)))
    };
    root.append(&picker.container);
    // A bar is built again when its monitor comes back, so both observers
    // are tied to the root: they hold the picker (which the root does not
    // own back) and leave with the root.
    let picker = Rc::new(picker);
    let draw = {
        let audio = audio.clone();
        move |root: &gtk4::Box, picker: &DevicePicker| {
            let s = audio.snapshot();
            root.set_visible(s.connected && s.sinks.len() > 1);
            picker.update(&s.sinks);
        }
    };
    draw(&root, &picker);
    let draw = Rc::new(draw);
    {
        let (draw, picker) = (draw.clone(), picker.clone());
        audio
            .changes()
            .watch(&root, move |root| draw(root, &picker));
    }
    devices::watch(&root, move |root| draw(root, &picker));
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(id: &str, name: &str) -> Device {
        Device {
            id: id.into(),
            index: 1,
            name: name.into(),
            description: name.into(),
            bluetooth: false,
            is_default: false,
            channels: 2,
            volume: posture_audio::VolumeState {
                volume: 0.5,
                muted: false,
            },
            kind: DeviceKind::Speakers,
            detail: "Built-in".into(),
            card: None,
            available: true,
        }
    }

    /// The picker rebuilds its list whenever the devices or their order
    /// change (a dock, a headset): rows it lets go of, and the picker
    /// itself, must be freed. Its Rename once kept every row alive.
    #[test]
    fn the_picker_and_its_rows_are_freed() {
        posture_ui::gtk_test::run("audio picker freed", || {
            let picker = DevicePicker::new(|_| {});
            picker.update(&[sink("a", "Speakers"), sink("b", "Dock")]);
            let first = posture_ui::gtk_test::watch(&picker.container);
            picker.update(&[sink("b", "Dock"), sink("c", "Headset")]);
            let container = picker.container.clone();
            drop(picker);
            posture_ui::gtk_test::assert_freed("audio picker", container);
            first.assert_gone("the rows the update let go of");
        });
    }

    fn stream(index: u32, name: &str) -> Stream {
        Stream {
            index,
            name: name.into(),
            channels: 2,
            volume: posture_audio::VolumeState {
                volume: 0.5,
                muted: false,
            },
            recording: false,
            icon: None,
            pid: None,
            paused: false,
        }
    }

    fn profile(name: &str, records: bool) -> posture_audio::Profile {
        posture_audio::Profile {
            name: name.into(),
            description: name.into(),
            available: true,
            plays: true,
            records,
            priority: 1,
        }
    }

    /// A made-up headset that plays music, beside a built-in microphone.
    fn with_headset() -> AudioState {
        let mut headset = sink("bt", "Headset");
        headset.is_default = true;
        headset.card = Some(7);
        let mut microphone = sink("mic", "Built-in microphone");
        microphone.is_default = true;
        AudioState {
            connected: true,
            sink: Some(headset.volume.clone()),
            source: Some(microphone.volume.clone()),
            sinks: vec![headset],
            sources: vec![microphone],
            cards: vec![Card {
                index: 7,
                name: "bluez_card.00_1A_7D_DA_71_01".into(),
                title: "Headset".into(),
                profiles: vec![profile("music", false), profile("calls", true)],
                active: Some("music".into()),
            }],
            ..AudioState::default()
        }
    }

    /// An application that stops playing loses its mixer row, and a headset
    /// that goes takes its rows with it: what the controls let go of must be
    /// freed.
    #[test]
    fn mixer_and_headset_rows_the_controls_drop_are_freed() {
        posture_ui::gtk_test::run("mixer rows freed", || {
            let mut state = with_headset();
            state.streams = vec![stream(1, "Firefox"), stream(2, "mpv")];
            let audio = AudioService::fixture(state.clone());
            let controls = SoundControls::new(audio.clone(), Place::Settings);
            let parts = controls.parts.clone();
            let gone = [
                posture_ui::gtk_test::watch(&parts.app_rows.borrow()[&1].root),
                posture_ui::gtk_test::watch_children(&parts.uses),
                posture_ui::gtk_test::watch_children(&parts.microphones),
            ];
            state.streams = vec![stream(2, "mpv"), stream(3, "Spotify")];
            state.cards.clear();
            audio.set_fixture(state);
            for rows in gone {
                rows.assert_gone("the rows the update let go of");
            }
        });
    }

    /// Both places are built again on open, and the service stays.
    #[test]
    fn the_controls_are_freed_without_being_cut() {
        posture_ui::gtk_test::run("sound controls freed", || {
            let audio = AudioService::fixture(with_headset());
            let (sound, names) = (audio.changes().len(), posture_model::store::slot_count());
            let frame = {
                let controls = SoundControls::new(audio.clone(), Place::Settings);
                let frame = ui::vbox(0);
                for part in [
                    &controls.output,
                    &controls.apps,
                    &controls.input,
                    &controls.unavailable,
                ] {
                    frame.append(part);
                }
                frame
            };
            posture_ui::gtk_test::assert_freed("sound controls", frame);
            assert_eq!(audio.changes().len(), sound);
            assert_eq!(audio.level_changes().len(), 0);
            assert_eq!(posture_model::store::slot_count(), names);
        });
    }

    /// One press on "Use" changes the headset and selects its microphone, and
    /// the launcher shows the same meanwhile.
    #[test]
    fn a_headsets_microphone_is_used_with_one_press() {
        posture_ui::gtk_test::run("headset microphone", || {
            let audio = AudioService::fixture(with_headset());
            let settings = SoundControls::new(audio.clone(), Place::Settings);
            let launcher = SoundControls::new(audio.clone(), Place::Launcher);
            let row = |c: &SoundControls| {
                let rows = c.parts.headsets.borrow();
                let row = &rows[0].1;
                (
                    row.microphone.get_visible(),
                    row.microphone_title.label().to_string(),
                    row.microphone_detail.label().to_string(),
                    row.chips[1].1.has_css_class("selected"),
                )
            };
            assert!(launcher.parts.inputs.container.get_visible());
            let shows = |detail: &str| (true, "Headset microphone".into(), detail.into(), false);
            assert_eq!(row(&settings), shows("Changes the headset to calls"));

            let press = settings.parts.headsets.borrow()[0].1.use_microphone.clone();
            press.emit_clicked();
            for place in [&settings, &launcher] {
                assert_eq!(row(place), shows("Changing the headset to calls…"));
            }
            let mut calls = with_headset();
            calls.cards[0].active = Some("calls".into());
            let mut microphone = sink("bluez_input", "Headset");
            microphone.card = Some(7);
            calls.sources.push(microphone);
            audio.set_fixture(calls);
            assert_eq!(
                audio.sent(),
                [
                    Command::SetCardProfile {
                        card: 7,
                        profile: "calls".into()
                    },
                    Command::SetDefaultSource("bluez_input".into()),
                ]
            );
            for place in [&settings, &launcher] {
                let (listed_apart, _, _, for_calls) = row(place);
                assert!(!listed_apart && for_calls);
            }
        });
    }

    /// A test in the launcher does not end the one in the settings, and a
    /// page that leaves the screen ends its own.
    #[test]
    fn a_microphone_test_ends_with_the_page_that_runs_it() {
        posture_ui::gtk_test::run("microphone test", || {
            let audio = AudioService::fixture(with_headset());
            let settings = SoundControls::new(audio.clone(), Place::Settings);
            let launcher = SoundControls::new(audio.clone(), Place::Launcher);
            let window = gtk4::Window::builder().child(&settings.input).build();
            window.present();
            settings.parts.meter_btn.emit_clicked();
            launcher.parts.meter_btn.emit_clicked();
            launcher.parts.meter_btn.emit_clicked();
            assert_eq!(audio.sent(), [Command::Meter(true)]);
            window.set_visible(false);
            assert_eq!(audio.sent(), [Command::Meter(false)]);
            assert_eq!(
                settings.parts.meter_btn.label().as_deref(),
                Some("Test microphone")
            );
            window.destroy();
        });
    }

    /// What is not there is not shown, and a lower limit does not turn the
    /// volume down by itself.
    #[test]
    fn the_controls_follow_the_server_and_the_limit() {
        posture_ui::gtk_test::run("sound states", || {
            let audio = AudioService::fixture(AudioState::default());
            let c = SoundControls::new(audio.clone(), Place::Settings);
            let shown = || [&c.unavailable, &c.output, &c.apps, &c.input].map(|p| p.get_visible());
            assert_eq!(shown(), [true, false, false, false]);
            let mut loud = with_headset();
            loud.sink.as_mut().unwrap().volume = 1.3;
            audio.set_fixture(loud);
            assert_eq!(shown(), [false, true, false, true]);
            let scale = &c.parts.sink_row.scale;
            assert_eq!(scale.value(), 130.0);
            posture_model::store::edit::<posture_model::store::Keys>(|k| k.volume_boost = false);
            assert_eq!(scale.adjustment().upper(), 100.0);
            assert_eq!(audio.sent(), []);
            posture_model::store::reset::<posture_model::store::Keys>();
            assert_eq!(scale.value(), 130.0);
        });
    }

    /// The media popover's "Play on" is built once per bar, and a bar is
    /// built again when a monitor comes back: the old one must be freed
    /// while the sound service lives on.
    #[test]
    fn the_output_picker_is_freed() {
        posture_ui::gtk_test::run("output picker freed", || {
            let audio = AudioService::fixture(AudioState {
                connected: true,
                sinks: vec![sink("a", "Speakers"), sink("b", "Dock")],
                ..AudioState::default()
            });
            let (sound, names) = (audio.changes().len(), posture_model::store::slot_count());
            posture_ui::gtk_test::assert_freed("output picker", output_picker(&audio));
            assert_eq!(audio.changes().len(), sound, "the sound service's slot");
            assert_eq!(
                posture_model::store::slot_count(),
                names,
                "the device names' slot (on the settings)"
            );
            drop(audio);
        });
    }

    #[test]
    fn every_kind_has_a_glyph_of_its_own() {
        let kinds = [
            DeviceKind::Speakers,
            DeviceKind::Headphones,
            DeviceKind::Headset,
            DeviceKind::Hdmi,
            DeviceKind::Bluetooth,
            DeviceKind::Usb,
            DeviceKind::Microphone,
            DeviceKind::Webcam,
        ];
        let glyphs: std::collections::HashSet<_> = kinds.iter().map(|k| device_glyph(*k)).collect();
        assert_eq!(glyphs.len(), kinds.len());
    }
}
