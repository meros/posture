//! The network: the radios, the networks in range, cables, VPNs and what is
//! saved. [`NetworkControls`] is all of it in parts, and stands in two places:
//! on the launcher's page ([`NetworkSection`]), which has what one needs
//! quickly, and in the settings, which have the rest too.
//!
//! State comes from [`posture_devices::network::service`]: both places draw
//! the one state, and a join goes on in both. Each says that it wants
//! networks looked for while it is on screen, and says so no more when it is
//! not. Nothing is drawn for a page that nobody sees; showing it draws it.
//!
//! A network keeps its row for as long as it is in range (`wifi.rs`), so that
//! what is typed in it stays.
//!
//! `POSTURE_NET_FIXTURE=<state>` draws a made-up state instead
//! (`posture_devices::network::fixture`), and nothing then touches the
//! computer's network.

mod company;
mod current;
mod details;
mod hidden;
mod saved;
mod section;
mod tailscale;
#[cfg(test)]
mod tests;
mod vpn;
mod vpn_form;
mod wifi;
mod wired;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, Label, ListBox, Spinner, Switch};

use posture_base_core::service::Wanted;
use posture_devices::network::model::{self, Missing, Snapshot};
use posture_devices::network::service::{Command, NetState, NetworkService};
use posture_devices::network::signal_icon;
use posture_ui::ui;

use crate::Place;
use current::Current;
use hidden::HiddenForm;
use saved::Saved;
use tailscale::Tailscale;
use vpn_form::VpnForm;
use wifi::WifiRow;
use wired::Adapters;

pub use vpn_form::Chooser;

pub use section::{NetworkSection, wifi_tile_status};

/// Rows shown before "Show all".
const FIRST_ROWS: usize = 8;

fn more_words(all: bool, count: usize) -> String {
    if all {
        "Show fewer".to_string()
    } else {
        format!("Show all {count}")
    }
}

/// A signal is only coloured when it is a problem: weak is a warning, none
/// is danger, and anything usable stays in the icon's own tone.
fn signal_tone(strength: u8) -> ui::Tone {
    match strength {
        0..=20 => ui::Tone::Danger,
        21..=40 => ui::Tone::Warning,
        _ => ui::Tone::Fg,
    }
}

/// A network glyph at title size, in the tone its signal earns.
fn set_signal_glyph(icon: &Label, glyph: &str, tone: ui::Tone) {
    icon.set_label(glyph);
    ui::glyph::adopt(icon, ui::Text::Title, tone);
}

// ── Why there is nothing to show ──────────────────────────────────────────────

/// What stands where something is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Note {
    title: &'static str,
    words: &'static str,
    /// The system's configuration has to say [`NIX_OPTION`].
    nix: bool,
}

const NIX_OPTION: &str = "networking.networkmanager.enable = true;";

/// Without NetworkManager there is no page.
fn service_note(state: &NetState, nixos: bool) -> Option<Note> {
    Some(match (state.missing()?, nixos) {
        (Missing::Service, true) => Note {
            title: "NetworkManager is not turned on in this system",
            words: "Posture joins networks through it. Add networking.networkmanager.enable \
                    to your NixOS configuration and rebuild.",
            nix: true,
        },
        (Missing::Service, false) => Note {
            title: "NetworkManager is not turned on in this system",
            words: "Posture joins networks through it. Install it and turn on its service.",
            nix: false,
        },
        _ => Note {
            title: "The network service is not answering",
            words: "It has stopped, or it is starting. Your networks return when it does.",
            nix: false,
        },
    })
}

/// What stands in place of the networks in range.
fn wifi_note(s: &Snapshot) -> Option<Note> {
    let say = |title, words| {
        Some(Note {
            title,
            words,
            nix: false,
        })
    };
    if !s.available {
        None
    } else if !s.has_wifi {
        say("No Wi-Fi hardware", "Wired connections still work")
    } else if s.wifi_blocked {
        say(
            "Wi-Fi is off at a hardware switch",
            "Turn it on with the switch or key on the computer",
        )
    } else if !s.wifi_enabled {
        say("Wi-Fi is off", "Turn it on to see networks in range")
    } else {
        None
    }
}

/// [`Note`], drawn.
struct NoteBox {
    root: gtk4::Box,
    title: Label,
    words: Label,
    copy: Button,
}

impl NoteBox {
    fn new(place: Place) -> NoteBox {
        let root = ui::vbox(1);
        root.add_css_class(match place {
            Place::Launcher => "network-disabled",
            Place::Settings => "device-trouble",
        });
        let title = ui::text("", ui::Text::Body, ui::Tone::Fg);
        ui::set_weight(&title, ui::Weight::Strong);
        let words = ui::text("", ui::Text::Label, ui::Tone::Muted);
        for label in [&title, &words] {
            label.set_wrap(true);
            label.set_xalign(0.0);
            root.append(label);
        }
        let copy = crate::nixos::copy_button(NIX_OPTION);
        ui::a11y::describe(&copy, &title);
        root.append(&copy);
        root.set_visible(false);
        NoteBox {
            root,
            title,
            words,
            copy,
        }
    }

    fn update(&self, note: Option<Note>) {
        self.root.set_visible(note.is_some());
        if let Some(note) = note {
            self.title.set_label(note.title);
            self.words.set_label(note.words);
            self.copy.set_visible(note.nix);
        }
    }
}

// ── The controls ──────────────────────────────────────────────────────────────

/// Everything about the network, in parts that whoever builds it puts where
/// they belong. A part hides itself when it has nothing to say, so a frame
/// around it follows its visibility.
pub struct NetworkControls {
    /// Why there is nothing else.
    pub trouble: gtk4::Box,
    /// The radios, and the network in use.
    pub wifi: gtk4::Box,
    /// The networks in range.
    pub networks: gtk4::Box,
    pub vpn: gtk4::Box,
    /// What only the settings have.
    pub rest: Option<Rest>,
    parts: Rc<Parts>,
}

/// The parts that only the settings have.
#[derive(Clone)]
pub struct Rest {
    pub wired: gtk4::Box,
    /// Adapters that are neither Wi-Fi nor wired.
    pub others: gtk4::Box,
    pub saved: gtk4::Box,
}

struct Lists {
    wired: Adapters,
    others: Adapters,
    saved: Saved,
    vpn_form: Rc<VpnForm>,
}

struct Parts {
    place: Place,
    service: Rc<NetworkService>,
    /// The page, for whether anybody sees it.
    page: gtk4::glib::WeakRef<gtk4::Box>,
    trouble: NoteBox,

    wifi: gtk4::Box,
    radios: gtk4::Box,
    wifi_row: gtk4::Box,
    wifi_switch: Switch,
    airplane_row: gtk4::Box,
    airplane: Switch,
    off: NoteBox,
    current: Current,

    networks: gtk4::Box,
    list: ListBox,
    rows: RefCell<HashMap<String, WifiRow>>,
    order: RefCell<Vec<String>>,
    empty: Label,
    more: Button,
    hidden: Rc<HiddenForm>,
    show_all: Cell<bool>,
    /// In the launcher, that a look goes on, and one more.
    scan: Option<(Spinner, Button)>,

    vpn: gtk4::Box,
    vpns: vpn::VpnList,
    tailscale: Tailscale,
    lists: Option<Lists>,

    /// Networks are looked for, while the page is on screen.
    wanted: RefCell<Option<[Wanted; 2]>>,
    /// The last join whose end was said.
    said: Cell<u64>,
    /// Set while this code moves a switch, so it is not read as a hand.
    syncing: Cell<bool>,
    drawing: Cell<bool>,
}

impl NetworkControls {
    /// The parts are for `page`, and live while it is on screen.
    pub fn new(service: Rc<NetworkService>, place: Place, page: &gtk4::Box) -> Self {
        let launcher = place == Place::Launcher;
        let trouble = NoteBox::new(place);

        // ── The radios ──────────────────────────────────────────────────
        let wifi = ui::vbox(if launcher { 4 } else { 0 });
        let radios = match place {
            Place::Launcher => ui::group(0),
            Place::Settings => ui::vbox(0),
        };
        let radio = |icon: &str, title: &str, words: &str| {
            let (row, switch) = ui::switch_row(title, words);
            row.icon.set_label(icon);
            row.icon.set_visible(true);
            ui::glyph::adopt(&row.icon, ui::Text::Title, ui::Tone::Fg);
            radios.append(&row.root);
            (row.root, switch)
        };
        let (wifi_row, wifi_switch) = radio(signal_icon(100), "Wi-Fi", "");
        let (airplane_row, airplane) = radio("󰀝", "Airplane mode", "Wi-Fi and Bluetooth off");
        wifi.append(&radios);
        let off = NoteBox::new(place);
        wifi.append(&off.root);
        let current = Current::new(&service, place);
        wifi.append(&current.root);

        // ── Networks in range ───────────────────────────────────────────
        let networks = ui::vbox(if launcher { 2 } else { 1 });
        let scan = launcher.then(|| {
            let head = ui::hbox(2);
            let heading = ui::heading("Networks");
            heading.set_hexpand(true);
            heading.set_xalign(0.0);
            let spinner = Spinner::new();
            spinner.set_visible(false);
            let button = ui::button_with(ui::Face::Label("Scan"), ui::Kind::Flat, ui::Size::Small);
            let service = service.clone();
            button.connect_clicked(move |_| service.send(Command::Scan));
            head.append(&heading);
            head.append(&spinner);
            head.append(&button);
            networks.append(&head);
            (spinner, button)
        });
        let list = ui::list("Networks");
        networks.append(&list);
        let empty = ui::text("Looking for networks…", ui::Text::Label, ui::Tone::Muted);
        empty.add_css_class("device-note");
        empty.set_xalign(if launcher { 0.5 } else { 0.0 });
        empty.set_visible(false);
        networks.append(&empty);
        let more = ui::button_with(ui::Face::Label("Show all"), ui::Kind::Flat, ui::Size::Small);
        more.set_visible(false);
        let below = ui::hbox(2);
        below.set_halign(gtk4::Align::Center);
        below.append(&more);
        networks.append(&below);
        let hidden = {
            let (asked, seen) = (service.clone(), service.clone());
            HiddenForm::new(
                Rc::new(move |ask| asked.send(Command::Network(ask))),
                Rc::new(move || seen.state().snap),
            )
        };
        below.append(&hidden.opener);
        networks.append(&hidden.root);

        // ── VPN ─────────────────────────────────────────────────────────
        let vpn = ui::vbox(if launcher { 2 } else { 0 });
        if launcher {
            vpn.append(&ui::heading("VPN"));
        }
        let vpns = vpn::VpnList::new(&service, place);
        vpn.append(&vpns.list);
        let vpn_form = (!launcher).then(|| VpnForm::new(&service));
        if let Some(form) = &vpn_form {
            vpn.append(&form.root);
        }
        let tailscale = Tailscale::new(&service, place);
        vpn.append(&tailscale.root);

        let lists = vpn_form.map(|vpn_form| Lists {
            vpn_form,
            wired: Adapters::new(&service, true),
            others: Adapters::new(&service, false),
            saved: Saved::new(&service),
        });
        let rest = lists.as_ref().map(|l| Rest {
            wired: l.wired.root.clone(),
            others: l.others.root.clone(),
            saved: l.saved.root.clone(),
        });

        let ended = service.state().ended.map_or(0, |(n, _)| n);
        let parts = Rc::new(Parts {
            place,
            service,
            page: page.downgrade(),
            trouble,
            wifi,
            radios,
            wifi_row,
            wifi_switch,
            airplane_row,
            airplane,
            off,
            current,
            networks,
            list,
            rows: RefCell::default(),
            order: RefCell::default(),
            empty,
            more,
            hidden,
            show_all: Cell::new(false),
            scan,
            vpn,
            vpns,
            tailscale,
            lists,
            wanted: RefCell::default(),
            said: Cell::new(ended),
            syncing: Cell::new(false),
            drawing: Cell::new(false),
        });
        parts.connect(page);
        // Drawn before the page is ever opened, so its first frame is not
        // empty.
        parts.draw();
        NetworkControls {
            trouble: parts.trouble.root.clone(),
            wifi: parts.wifi.clone(),
            networks: parts.networks.clone(),
            vpn: parts.vpn.clone(),
            rest,
            parts,
        }
    }

    /// How "Add from a file…" asks for the file. Settings are put away for it.
    pub fn choose_vpn_with(&self, chooser: Chooser) {
        if let Some(lists) = &self.parts.lists {
            lists.vpn_form.set_chooser(chooser);
        }
    }

    pub fn refresh(&self) {
        self.parts.service.refresh();
    }

    /// The first network row shown, and what Enter does there, which is
    /// something only when its verb is Join.
    fn first_network(&self) -> Option<crate::PageDefault> {
        let p = &self.parts;
        let order = p.order.borrow();
        let rows = p.rows.borrow();
        let ssid = order
            .iter()
            .find(|s| rows.get(*s).is_some_and(|r| r.list_row.is_visible()))?;
        let row = &rows[ssid];
        let act = row.joins().then(|| {
            let weak = Rc::downgrade(p);
            let ssid = ssid.clone();
            Rc::new(move || {
                // Out of the borrow first: the join redraws the rows.
                let act = weak
                    .upgrade()
                    .and_then(|p| p.rows.borrow().get(&ssid).map(|r| r.activator()));
                if let Some(act) = act {
                    act();
                }
            }) as Rc<dyn Fn()>
        });
        Some((row.list_row.clone().upcast(), act))
    }
}

impl Parts {
    /// Tied to the widgets, and holding the rest weakly: the settings are
    /// built again on open.
    fn connect(self: &Rc<Self>, page: &gtk4::Box) {
        for (switch, command) in [
            (&self.wifi_switch, Command::Wifi as fn(bool) -> Command),
            (&self.airplane, Command::Airplane),
        ] {
            let weak = Rc::downgrade(self);
            switch.connect_state_set(move |_, on| {
                if let Some(p) = weak.upgrade().filter(|p| !p.syncing.get()) {
                    p.service.send(command(on));
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        let with = |f: fn(&Rc<Parts>)| {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(parts) = weak.upgrade() {
                    f(&parts);
                }
            }
        };
        let more = with(|p| {
            p.show_all.set(!p.show_all.get());
            p.draw();
        });
        self.more.connect_clicked(move |_| more());
        let shown = with(|p| {
            let wanted = p.service.want_networks();
            p.wanted.replace(Some(wanted));
            p.draw();
        });
        page.connect_map(move |_| shown());
        let gone = with(|p| p.leave());
        page.connect_unmap(move |_| gone());
        let draw = with(|p| p.draw_if_seen());
        self.service.changes().watch(page, move |_| draw());
        // A name given to an adapter.
        let draw = with(|p| p.draw_if_seen());
        posture_devices::watch(page, move |_| draw());
    }

    fn leave(&self) {
        self.wanted.take();
        // A fresh open ranks by signal again (`model::settle`).
        self.order.borrow_mut().clear();
        // Nobody finds here what somebody typed.
        self.rows.borrow().values().for_each(WifiRow::forget);
        if let Some(lists) = &self.lists {
            lists.saved.forget();
            lists.vpn_form.leave();
        }
    }

    fn draw_if_seen(&self) {
        if self.page.upgrade().is_some_and(|page| page.is_mapped()) {
            self.draw();
        }
    }

    fn draw(&self) {
        // A widget that is shown or focused may ask for a draw itself.
        if self.drawing.replace(true) {
            return;
        }
        let state = self.service.state();
        let s = &state.snap;
        self.trouble
            .update(service_note(&state, posture_host::Host::here().nixos));
        self.syncing.set(true);
        self.draw_radios(s);
        self.syncing.set(false);
        self.current.update(s);
        self.draw_networks(&state);
        let no_focus = self.vpns.update(&s.vpns, &state.vpn_errors);
        self.tailscale.update(state.tailscale.as_ref());
        self.vpns.list.set_visible(!s.vpns.is_empty());
        let adds = self.lists.is_some() && s.available;
        self.vpn
            .set_visible(!s.vpns.is_empty() || state.tailscale.is_some() || adds);
        if let Some(lists) = &self.lists {
            lists.wired.update(s);
            lists.others.update(s);
            lists.saved.update(&state);
            lists.vpn_form.root.set_visible(s.available);
            lists.vpn_form.update(state.vpn_file.as_ref(), &s.vpns);
            if no_focus {
                lists.vpn_form.opener.grab_focus();
            }
        }
        if let Some((attempt, words)) = &state.ended
            && self.said.replace(*attempt) != *attempt
        {
            ui::a11y::say(&self.list, words);
        }
        self.drawing.set(false);
    }

    fn draw_radios(&self, s: &Snapshot) {
        // With a cable only, the settings have no Wi-Fi group. The launcher's
        // page says why it lists nothing.
        let airplane = s.has_wifi || s.bluetooth_powered.is_some();
        let note = wifi_note(s);
        self.wifi.set_visible(match self.place {
            Place::Launcher => s.available,
            Place::Settings => s.has_wifi,
        });
        self.radios.set_visible(airplane);
        self.wifi_row.set_visible(s.has_wifi);
        self.wifi_switch.set_active(s.wifi_enabled);
        self.wifi_switch.set_state(s.wifi_enabled);
        // A hardware switch outranks this one.
        self.wifi_switch.set_sensitive(!s.wifi_blocked);
        self.airplane_row.set_visible(airplane);
        let airplane = model::airplane(s);
        self.airplane.set_active(airplane);
        self.airplane.set_state(airplane);
        self.off.update(note);
        self.networks.set_visible(s.available && note.is_none());
    }

    /// Add, update, remove and (rarely) reorder the rows.
    fn draw_networks(&self, state: &NetState) {
        let snap = &state.snap;
        // The network in use, or the one coming up, has a card; it is not a
        // row too.
        let carded = current::network(snap, self.place);
        let fresh: Vec<_> = snap
            .networks
            .iter()
            .filter(|n| Some(n.ssid.as_str()) != carded)
            .cloned()
            .collect();
        let settled = model::settle(&self.order.borrow(), fresh);
        let order: Vec<String> = settled.iter().map(|n| n.ssid.clone()).collect();

        let joining = state.joining.as_deref();
        let failure = state.failure.as_ref();
        let mut rows = self.rows.borrow_mut();
        rows.retain(|ssid, row| {
            let listed = order.contains(ssid);
            if !listed && row.list_row.parent().is_some() {
                self.list.remove(&row.list_row);
            }
            // The one coming up has what was typed for it, for when it fails.
            listed || Some(ssid.as_str()) == carded
        });
        let reorder = *self.order.borrow() != order;
        for n in &settled {
            let row = rows.entry(n.ssid.clone()).or_insert_with(|| {
                let service = self.service.clone();
                WifiRow::new(
                    n,
                    snap,
                    Rc::new(move |ask| service.send(Command::Network(ask))),
                )
            });
            row.update(n, snap, joining, failure);
        }
        if reorder {
            // Detach and re-append in order. Rows keep their widgets, so a
            // field being typed in keeps its text.
            for n in &settled {
                let r = &rows[&n.ssid];
                if r.list_row.parent().is_some() {
                    self.list.remove(&r.list_row);
                }
                self.list.append(&r.list_row);
            }
            *self.order.borrow_mut() = order;
        }
        let all = self.show_all.get();
        for (at, n) in settled.iter().enumerate() {
            rows[&n.ssid]
                .list_row
                .set_visible(all || at < FIRST_ROWS || joining == Some(n.ssid.as_str()));
        }
        drop(rows);
        self.hidden.update(snap, joining, failure);
        self.more.set_visible(settled.len() > FIRST_ROWS);
        self.more.set_label(&more_words(all, settled.len()));
        self.empty.set_visible(settled.is_empty());
        self.empty.set_label(if state.scanning {
            "Looking for networks…"
        } else {
            "No other networks in range"
        });
        if let Some((spinner, button)) = &self.scan {
            spinner.set_visible(state.scanning);
            spinner.set_spinning(state.scanning);
            button.set_sensitive(!state.scanning);
        }
    }
}
