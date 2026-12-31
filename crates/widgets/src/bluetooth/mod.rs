//! Bluetooth: its switch, the devices you have and the ones nearby.
//! [`BluetoothControls`] is all of it in parts, and stands in two places: on
//! the launcher's page ([`BluetoothSection`]) and in the settings. Both draw
//! the one service, and a pairing goes on in both.
//!
//! State comes from [`posture_devices::bluetooth`], which follows BlueZ's
//! signals, so a device that connects by itself appears here without a
//! refresh, and what a device is doing (connecting, pairing, a code to
//! confirm, why it failed) is part of that state rather than of the row's
//! widgets. Rows are kept per device and updated in place; a group is
//! rebuilt only when who is in it changes, so a button never loses focus
//! to an unrelated battery reading.
//!
//! The search for new devices belongs to nobody: each place wants it while its
//! Nearby is on screen (`BluetoothService::want_search`), and it stops with
//! the last.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk4::prelude::*;

use posture_base_core::service::Wanted;
use posture_base_core::spawn::Timeout;
use posture_devices::bluetooth::blocking::Device;
use posture_devices::bluetooth::{BluetoothService, BtState, Command, Missing, Op};
use posture_system::rfkill::Block;
use posture_ui::ui;
use posture_ui::ui::icons;

use crate::Place;

mod row;
#[cfg(test)]
mod tests;

use row::DeviceRow;

/// The glyph for a device, from BlueZ's `Icon` hint.
pub fn device_icon(hint: Option<&str>) -> &'static str {
    match hint.unwrap_or_default() {
        h if h.contains("headset") => icons::HEADSET,
        h if h.contains("headphone") || h.starts_with("audio") => icons::HEADPHONES,
        h if h.contains("keyboard") => icons::KEYBOARD,
        h if h.contains("mouse") || h.contains("tablet") => icons::MOUSE,
        h if h.contains("phone") => icons::PHONE,
        h if h.contains("watch") => icons::WATCH,
        h if h.contains("gaming") || h.contains("joystick") => icons::GAMEPAD,
        h if h.contains("computer") => icons::COMPUTER,
        h if h.contains("video") || h.contains("display") => icons::TV,
        _ => icons::BLUETOOTH,
    }
}

/// Which list a device belongs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Connected,
    Mine,
    Nearby,
}

/// Where each device goes, in order. Nearby shows only named devices seen
/// by a scan (or with something under way), strongest first: an address
/// alone is not something a person can pick.
pub fn grouped(state: &BtState) -> Vec<(Group, &Device)> {
    let mut out: Vec<(Group, &Device)> = Vec::new();
    for d in &state.snapshot.devices {
        let group = if d.connected {
            Group::Connected
        } else if d.paired {
            Group::Mine
        } else if d.named && (d.rssi.is_some() || state.ops.contains_key(&d.mac)) {
            Group::Nearby
        } else {
            continue;
        };
        out.push((group, d));
    }
    let order = |g: &Group| match g {
        Group::Connected => 0,
        Group::Mine => 1,
        Group::Nearby => 2,
    };
    out.sort_by(|(ga, a), (gb, b)| {
        order(ga).cmp(&order(gb)).then_with(|| match ga {
            Group::Nearby => b.rssi.cmp(&a.rssi),
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        })
    });
    out
}

/// The line under a device's name, and its tone.
pub fn subtitle(d: &Device, group: Group, op: Option<&Op>) -> (String, ui::Tone) {
    match op {
        Some(Op::Connecting) => ("Connecting…".into(), ui::Tone::Muted),
        Some(Op::Disconnecting) => ("Disconnecting…".into(), ui::Tone::Muted),
        Some(Op::Pairing) => ("Pairing…".into(), ui::Tone::Muted),
        Some(Op::Forgetting) => ("Forgetting…".into(), ui::Tone::Muted),
        Some(Op::Confirm(code)) => (format!("Does {} show {code}?", d.name), ui::Tone::Fg),
        Some(Op::Show(code)) => (format!("Type {code} on it, then Enter"), ui::Tone::Fg),
        Some(Op::Failed(why)) => (why.clone(), ui::Tone::Danger),
        None => match (group, d.battery) {
            (Group::Connected, Some(p)) => {
                (format!("{} {p} %", icons::battery(p)), ui::Tone::Muted)
            }
            (Group::Connected, None) => ("Connected".into(), ui::Tone::Muted),
            (Group::Mine, _) => ("Not connected".into(), ui::Tone::Faint),
            (Group::Nearby, _) => ("Not paired".into(), ui::Tone::Faint),
        },
    }
}

// ── What is wrong ─────────────────────────────────────────────────────────────

/// What there is to say when Bluetooth cannot be used, and the way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trouble {
    title: &'static str,
    words: &'static str,
    way_out: Option<WayOut>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WayOut {
    /// The system's configuration has to say it.
    Nix(&'static str),
    Send(&'static str, SimpleCommand),
}

/// The commands a [`Trouble`] is undone with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimpleCommand {
    TryAgain,
    TurnOn,
    LeaveAirplane,
}

impl SimpleCommand {
    fn command(self) -> Command {
        match self {
            SimpleCommand::TryAgain => Command::TryAgain,
            SimpleCommand::TurnOn => Command::Power(true),
            SimpleCommand::LeaveAirplane => Command::LeaveAirplane,
        }
    }
}

const NIX_OPTION: &str = "hardware.bluetooth.enable = true;";
const LEAVE_AIRPLANE: &str = "Turn off airplane mode";

/// What stands in place of the switch and the lists, if anything has to.
fn trouble(state: &BtState, nixos: bool) -> Option<Trouble> {
    let say = |title, words, way_out| {
        Some(Trouble {
            title,
            words,
            way_out,
        })
    };
    if state.block == Some(Block::Switch) {
        return say(
            "A switch on this computer turns Bluetooth off",
            "Look for a switch at its edge, or for a key with a radio or an aeroplane on it.",
            None,
        );
    }
    if state.snapshot.available {
        return None;
    }
    match (state.missing, state.block) {
        (Missing::Unread, _) => None,
        (Missing::Adapter, Some(Block::Airplane)) => say(
            "Airplane mode turns Bluetooth off",
            "Wi-Fi is off too.",
            Some(WayOut::Send(LEAVE_AIRPLANE, SimpleCommand::LeaveAirplane)),
        ),
        (Missing::Adapter, Some(_)) => say(
            "Bluetooth is off",
            "A program or a key turned it off for the whole computer.",
            Some(WayOut::Send("Turn on", SimpleCommand::TurnOn)),
        ),
        (Missing::Adapter, None) => say(
            "No Bluetooth adapter found",
            "Plug one in, or look for it in the settings of the computer's firmware.",
            None,
        ),
        (Missing::Service, _) if nixos => say(
            "Bluetooth is not turned on in this system",
            "Add hardware.bluetooth.enable to your NixOS configuration and rebuild.",
            Some(WayOut::Nix(NIX_OPTION)),
        ),
        (Missing::Service, _) => say(
            "Bluetooth is not turned on in this system",
            "Install BlueZ and turn on its service.",
            None,
        ),
        (Missing::Answer, _) => say(
            "The Bluetooth service is not answering",
            "It has stopped, or it is starting.",
            Some(WayOut::Send("Try again", SimpleCommand::TryAgain)),
        ),
    }
}

/// [`Trouble`], drawn: a title, a line and one button.
struct TroubleBox {
    root: gtk4::Box,
    title: gtk4::Label,
    words: gtk4::Label,
    act: gtk4::Button,
    copy: gtk4::Button,
    shown: Rc<Cell<Option<Trouble>>>,
}

impl TroubleBox {
    fn new(service: &Rc<BluetoothService>) -> Self {
        let root = ui::vbox(1);
        root.add_css_class("device-trouble");
        root.set_visible(false);
        let title = ui::text("", ui::Text::Body, ui::Tone::Fg);
        ui::set_weight(&title, ui::Weight::Strong);
        let words = ui::text("", ui::Text::Label, ui::Tone::Muted);
        for label in [&title, &words] {
            label.set_wrap(true);
            label.set_xalign(0.0);
            root.append(label);
        }
        let shown: Rc<Cell<Option<Trouble>>> = Rc::default();
        let act = ui::button("Try again", ui::Kind::Secondary);
        act.set_halign(gtk4::Align::Start);
        {
            let (service, shown) = (service.clone(), shown.clone());
            act.connect_clicked(move |_| {
                if let Some(WayOut::Send(_, what)) = shown.get().and_then(|t| t.way_out) {
                    service.send(what.command());
                }
            });
        }
        let copy = crate::nixos::copy_button(NIX_OPTION);
        for button in [&act, &copy] {
            ui::a11y::describe(button, &title);
            root.append(button);
        }
        TroubleBox {
            root,
            title,
            words,
            act,
            copy,
            shown,
        }
    }

    fn update(&self, trouble: Option<Trouble>) {
        if self.shown.replace(trouble) == trouble {
            return;
        }
        self.root.set_visible(trouble.is_some());
        let Some(t) = trouble else { return };
        self.title.set_label(t.title);
        self.words.set_label(t.words);
        self.copy
            .set_visible(matches!(t.way_out, Some(WayOut::Nix(_))));
        let send = match t.way_out {
            Some(WayOut::Send(label, _)) => Some(label),
            _ => None,
        };
        self.act.set_visible(send.is_some());
        if let Some(label) = send {
            self.act.set_label(label);
        }
    }
}

// ── The controls ──────────────────────────────────────────────────────────────

/// How long a look for new devices runs before it says it found nothing.
/// Its one wake-up (`Parts::look`) lives only while Nearby is on screen.
const LOOK_FOR: std::time::Duration = std::time::Duration::from_secs(12);

/// Everything about Bluetooth, in three parts that whoever builds it puts
/// where they belong. A part hides itself when it has nothing to say, so a
/// frame around it follows its visibility.
pub struct BluetoothControls {
    /// The switch, or why there is none.
    pub power: gtk4::Box,
    /// The devices this computer knows.
    pub mine: gtk4::Box,
    /// The ones it does not.
    pub nearby: gtk4::Box,
    parts: Rc<Parts>,
}

/// One list of devices, and the groups in it.
struct List {
    groups: &'static [Group],
    rows: gtk4::Box,
    /// Its name over it, in the launcher.
    head: Option<gtk4::Label>,
}

struct Parts {
    place: Place,
    service: Rc<BluetoothService>,
    power: gtk4::Box,
    mine: gtk4::Box,
    nearby: gtk4::Box,
    switch: gtk4::Switch,
    /// The power switch's row: gone while there is nothing to switch.
    switch_row: gtk4::Box,
    off_note: gtk4::Label,
    leave_airplane: gtk4::Button,
    trouble: TroubleBox,
    lists: [List; 3],
    /// That the search goes on, in the settings: the launcher's heading says
    /// it.
    searching: gtk4::Label,
    /// A search that found no one new, with a way to look again.
    nothing: gtk4::Box,
    /// The search, while Nearby is on screen.
    search: RefCell<Option<Wanted>>,
    /// When this look for new devices began: on show, and on Look again.
    look_from: Cell<Option<std::time::Instant>>,
    /// The one wake-up that says "nothing found" once a look has run long
    /// enough.
    look_timer: Timeout,
    rows: RefCell<HashMap<String, DeviceRow>>,
    /// Who is in each list, in order, as last drawn.
    members: RefCell<[Vec<String>; 3]>,
    /// Set while this code moves the switch, so it is not read as a click.
    updating: Cell<bool>,
    drawing: Cell<bool>,
}

impl BluetoothControls {
    pub fn new(service: Rc<BluetoothService>, place: Place) -> Self {
        let step = match place {
            Place::Launcher => 3,
            Place::Settings => 1,
        };
        let (power, mine, nearby) = (ui::vbox(step), ui::vbox(step), ui::vbox(step));

        let (switch_row, switch) = ui::switch_row("Bluetooth", "");
        power.append(&switch_row.root);
        let off_note = ui::text("", ui::Text::Caption, ui::Tone::Faint);
        off_note.add_css_class("device-note");
        off_note.set_wrap(true);
        off_note.set_xalign(0.0);
        power.append(&off_note);
        let leave_airplane = ui::button(LEAVE_AIRPLANE, ui::Kind::Secondary);
        leave_airplane.set_halign(gtk4::Align::Start);
        leave_airplane.add_css_class("device-act");
        {
            let service = service.clone();
            leave_airplane.connect_clicked(move |_| service.send(Command::LeaveAirplane));
        }
        power.append(&leave_airplane);
        let trouble = TroubleBox::new(&service);
        power.append(&trouble.root);

        let list = |into: &gtk4::Box, title: &str, groups: &'static [Group]| {
            let head = (place == Place::Launcher).then(|| {
                let head = ui::overline(title, ui::Tone::Muted);
                head.set_xalign(0.0);
                into.append(&head);
                head
            });
            let rows = ui::vbox(1);
            into.append(&rows);
            List { groups, rows, head }
        };
        let lists = match place {
            Place::Launcher => [
                list(&mine, "Connected", &[Group::Connected]),
                list(&mine, "My devices", &[Group::Mine]),
                list(&nearby, "Nearby", &[Group::Nearby]),
            ],
            // One list, by name: a device that connects stays where it is.
            Place::Settings => [
                list(&mine, "My devices", &[Group::Connected, Group::Mine]),
                list(&mine, "", &[]),
                list(&nearby, "Nearby", &[Group::Nearby]),
            ],
        };

        let searching = ui::text("Searching…", ui::Text::Label, ui::Tone::Muted);
        searching.add_css_class("device-note");
        searching.set_xalign(0.0);
        searching.set_visible(false);
        nearby.append(&searching);

        // Nobody new turned up: say what to do, and offer to look again.
        let nothing = ui::hbox(3);
        nothing.add_css_class("device-note");
        let nothing_text = ui::text(
            "Nothing new nearby. Put the device in pairing mode, then look again.",
            ui::Text::Label,
            ui::Tone::Muted,
        );
        nothing_text.set_wrap(true);
        nothing_text.set_xalign(0.0);
        nothing_text.set_hexpand(true);
        let look_again = ui::button_with(
            ui::Face::Label("Look again"),
            ui::Kind::Secondary,
            ui::Size::Small,
        );
        look_again.set_valign(gtk4::Align::Center);
        nothing.append(&nothing_text);
        nothing.append(&look_again);
        nothing.set_visible(false);
        nearby.append(&nothing);

        let parts = Rc::new(Parts {
            place,
            service: service.clone(),
            power,
            mine,
            nearby,
            switch,
            switch_row: switch_row.root.clone(),
            off_note,
            leave_airplane,
            trouble,
            lists,
            searching,
            nothing,
            search: RefCell::default(),
            look_from: Cell::new(None),
            look_timer: Timeout::new(),
            rows: RefCell::default(),
            members: RefCell::default(),
            updating: Cell::new(false),
            drawing: Cell::new(false),
        });
        parts.connect(&look_again);
        parts.draw();
        BluetoothControls {
            power: parts.power.clone(),
            mine: parts.mine.clone(),
            nearby: parts.nearby.clone(),
            parts,
        }
    }

    pub fn refresh(&self) {
        self.parts.draw();
    }
}

impl Parts {
    /// Tied to the widgets, and holding the rest weakly: the settings are
    /// built again on open.
    fn connect(self: &Rc<Self>, look_again: &gtk4::Button) {
        let weak = Rc::downgrade(self);
        let with = |f: fn(&Rc<Parts>)| {
            let weak = weak.clone();
            move || {
                if let Some(parts) = weak.upgrade() {
                    f(&parts);
                }
            }
        };
        {
            let weak = weak.clone();
            self.switch.connect_active_notify(move |s| {
                if let Some(parts) = weak.upgrade()
                    && !parts.updating.get()
                {
                    parts.service.send(Command::Power(s.is_active()));
                }
            });
        }
        let draw = with(|p| p.draw());
        self.power.connect_map(move |_| draw());
        let start = with(|p| {
            p.search.replace(Some(p.service.want_search()));
            p.look();
        });
        self.nearby.connect_map(move |_| start());
        let stop = with(|p| {
            p.search.take();
            p.look_timer.cancel();
            p.look_from.set(None);
        });
        self.nearby.connect_unmap(move |_| stop());
        let again = with(|p| {
            p.service.search_again();
            p.look();
        });
        look_again.connect_clicked(move |_| again());
        let draw = with(|p| p.draw());
        self.service.changes().watch(&self.power, move |_| draw());
    }

    /// Start a look for new devices, and wake once it has run long
    /// enough to say it found nothing.
    fn look(self: &Rc<Self>) {
        self.look_from.set(Some(std::time::Instant::now()));
        let weak = Rc::downgrade(self);
        self.look_timer.arm(LOOK_FOR, move || {
            if let Some(parts) = weak.upgrade() {
                parts.draw();
            }
        });
        self.draw();
    }

    fn draw(&self) {
        // Showing Nearby maps it, and that draws.
        if self.drawing.replace(true) {
            return;
        }
        self.draw_now();
        self.drawing.set(false);
    }

    fn draw_now(&self) {
        let state = self.service.state();
        let snap = &state.snapshot;
        let trouble = trouble(&state, posture_host::Host::here().nixos);
        let there = snap.available && trouble.is_none();
        let on = there && snap.powered;

        self.updating.set(true);
        self.switch.set_active(snap.powered);
        self.updating.set(false);
        self.trouble.update(trouble);
        self.switch_row.set_visible(there);
        let airplane = there && state.block == Some(Block::Airplane);
        self.off_note.set_visible(there && !snap.powered);
        self.off_note.set_label(if airplane {
            "Airplane mode is on. Bluetooth can be used in it all the same."
        } else {
            "Turn Bluetooth on to use your devices and find new ones."
        });
        self.leave_airplane.set_visible(airplane);

        let groups = if on { grouped(&state) } else { Vec::new() };
        let mut lists = self.lists.each_ref().map(|list| {
            let members = groups.iter().filter(|(g, _)| list.groups.contains(g));
            members.copied().collect::<Vec<(Group, &Device)>>()
        });
        if self.place == Place::Settings {
            lists[0].sort_by_key(|(_, d)| d.name.to_lowercase());
        }
        self.mine
            .set_visible(!lists[0].is_empty() || !lists[1].is_empty());
        self.nearby.set_visible(on);

        // The rows only while they can be seen. A scan (a phone companion's
        // BLE agent starts one every couple of minutes) changes the nearby
        // list every few seconds, and rebuilding rows nobody sees costs
        // allocations all day. The map hook draws them on arrival.
        if !self.power.is_mapped() {
            return;
        }

        // A look that has run its time with nobody new is a look that
        // found nothing.
        let looked = self.look_from.get().map(|t| t.elapsed());
        let looked_long = looked.is_some_and(|t| t >= LOOK_FOR);
        let searching = looked.is_some() && !looked_long;
        let nobody = lists[2].is_empty();
        self.searching
            .set_visible(self.place == Place::Settings && searching);
        self.nothing.set_visible(nobody && looked_long);

        let focused = self.focused_row();
        for ((list, members), drawn) in self
            .lists
            .iter()
            .zip(&lists)
            .zip(self.members.borrow_mut().iter_mut())
        {
            if let Some(head) = &list.head {
                let search = searching && list.groups.contains(&Group::Nearby);
                head.set_visible(!members.is_empty() || search);
                // An overline is upper case (`ui::overline`); a relabel
                // has to say so itself.
                if list.groups.contains(&Group::Nearby) {
                    let words = if search {
                        "Nearby · searching…"
                    } else {
                        "Nearby"
                    };
                    head.set_label(&words.to_uppercase());
                }
            }
            let macs: Vec<String> = members.iter().map(|(_, d)| d.mac.clone()).collect();
            let changed = *drawn != macs;
            let mut rows = self.rows.borrow_mut();
            if changed {
                ui::clear_children(&list.rows);
                for (_, d) in members {
                    // A row that moved from another list starts fresh.
                    rows.remove(&d.mac);
                }
            }
            for (group, d) in members {
                let row = rows
                    .entry(d.mac.clone())
                    .or_insert_with(|| DeviceRow::new(&self.service, d, self.place));
                if changed {
                    list.rows.append(&row.root);
                }
                row.update(d, *group, state.ops.get(&d.mac));
            }
            *drawn = macs;
        }
        let listed: HashSet<&String> = groups.iter().map(|(_, d)| &d.mac).collect();
        self.rows.borrow_mut().retain(|mac, _| listed.contains(mac));
        // The button pressed is gone while the device connects, and its row is
        // another one once it is paired.
        if let Some(mac) = focused
            && self.focused_row().is_none()
            && let Some(row) = self.rows.borrow().get(&mac)
        {
            row.take_focus();
        }
    }

    /// The device whose row has the keyboard's focus.
    fn focused_row(&self) -> Option<String> {
        let focus = self.power.root()?.focus()?;
        let rows = self.rows.borrow();
        let on = |row: &DeviceRow| focus.is_ancestor(&row.root) && focus.is_mapped();
        rows.iter()
            .find(|(_, row)| on(row))
            .map(|(mac, _)| mac.clone())
    }
}

// ── The launcher's page ───────────────────────────────────────────────────────

/// [`BluetoothControls`] under a header with what is connected.
pub struct BluetoothSection {
    section: ui::Section,
    controls: BluetoothControls,
    service: Rc<BluetoothService>,
    /// The Helm's Bluetooth tile's status line, told on every draw.
    tile_status: crate::TileStatus,
}

impl BluetoothSection {
    pub fn new(service: Rc<BluetoothService>) -> Rc<Self> {
        let section = ui::section(icons::BLUETOOTH, "Bluetooth", "");
        ui::glyph::adopt(&section.icon, ui::Text::Title, ui::Tone::Fg);
        let controls = BluetoothControls::new(service.clone(), Place::Launcher);
        for part in [&controls.power, &controls.mine, &controls.nearby] {
            section.body.append(part);
        }

        // A full manager when one is installed, for what the panel does not
        // do (device classes, files). Hidden when there is none.
        let manager = ui::button("Bluetooth manager…", ui::Kind::Secondary);
        manager.set_halign(gtk4::Align::Start);
        manager.set_visible(glib::find_program_in_path("blueman-manager").is_some());
        manager.connect_clicked(|_| {
            let _ = std::process::Command::new("blueman-manager").spawn();
        });
        section.body.append(&manager);

        let this = Rc::new(BluetoothSection {
            section,
            controls,
            service,
            tile_status: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        this.service.changes().watch(&this.section.root, move |_| {
            if let Some(this) = weak.upgrade() {
                this.summarise();
            }
        });
        this.summarise();
        this
    }

    fn summarise(&self) {
        let state = self.service.state();
        let snap = &state.snapshot;
        let groups = grouped(&state);
        let connected: Vec<&Device> = groups
            .iter()
            .filter(|(g, _)| snap.powered && *g == Group::Connected)
            .map(|(_, d)| *d)
            .collect();
        let (icon, summary) = if !snap.available {
            (icons::BLUETOOTH_OFF, "Unavailable".to_string())
        } else if !snap.powered {
            (icons::BLUETOOTH_OFF, "Off".to_string())
        } else {
            match connected.as_slice() {
                [] => (icons::BLUETOOTH, "On".to_string()),
                [d] => (
                    icons::BLUETOOTH_CONNECTED,
                    match d.battery {
                        Some(p) => format!("{} · {p} %", d.name),
                        None => d.name.clone(),
                    },
                ),
                many => (
                    icons::BLUETOOTH_CONNECTED,
                    format!("{} devices", many.len()),
                ),
            }
        };
        self.section.icon.set_label(icon);
        self.section.summary.set_label(&summary);
        if let Some(f) = self.tile_status.borrow().as_ref() {
            let names: Vec<&str> = connected.iter().map(|d| d.name.as_str()).collect();
            f(
                &bt_tile_status(snap.available, snap.powered, &names),
                snap.available.then_some(snap.powered),
            );
        }
    }

    /// Tell `f` the Bluetooth tile's status line on every draw:
    /// the service pushes, so it is always live.
    /// `f` also hears whether the adapter is powered (`None` without one).
    pub fn connect_tile_status(&self, f: impl Fn(&str, Option<bool>) + 'static) {
        *self.tile_status.borrow_mut() = Some(Box::new(f));
        self.summarise();
    }

    /// Kept for the panel's open hook; the state is already current.
    pub fn refresh(&self) {
        self.summarise();
        self.controls.refresh();
    }

    /// The page's default: the first device row's verb, which
    /// Enter presses only when it is Connect: Disconnect never acts on Enter.
    pub fn first_device(&self) -> Option<crate::PageDefault> {
        let parts = &self.controls.parts;
        let members = parts.members.borrow();
        let rows = parts.rows.borrow();
        let row = rows.get(members.iter().find_map(|m| m.first())?)?;
        let primary = row.primary.clone();
        let connects = primary.is_visible() && primary.label().as_deref() == Some("Connect");
        let act = connects.then(|| {
            let p = primary.clone();
            Rc::new(move || p.emit_clicked()) as Rc<dyn Fn()>
        });
        let at: gtk4::Widget = if primary.is_visible() {
            primary.upcast()
        } else {
            row.row.root.clone().upcast()
        };
        Some((at, act))
    }

    pub fn expand_for_page(&self) {
        self.section.show_as_page();
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.section.root
    }
}

/// The Bluetooth tile's status line: the device connected, how
/// many, "On" with none, "Off"; empty when unavailable (the tile says why).
pub fn bt_tile_status(available: bool, powered: bool, connected: &[&str]) -> String {
    match (available, powered, connected) {
        (false, ..) => String::new(),
        (true, false, _) => "Off".to_string(),
        (true, true, []) => "On".to_string(),
        (true, true, [one]) => (*one).to_string(),
        (true, true, many) => format!("{} devices", many.len()),
    }
}
