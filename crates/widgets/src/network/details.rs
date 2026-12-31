//! What a connection is made of: its addresses, to read and to copy, and
//! what can be set for it. It folds out under the connection's row.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{Button, Label, Revealer, RevealerTransitionType, Switch};

use posture_base_core::spawn::Timeout;
use posture_devices::network::freq_band_label;
use posture_devices::network::model::{Details, Kind};
use posture_devices::network::service::{Command, NetworkService, has_editor};
use posture_ui::ui;

/// The lines, in order. All are always built; one without a value is hidden.
const LINES: [&str; 9] = [
    "Server",
    "Address",
    "IPv6 address",
    "Router",
    "DNS servers",
    "Speed",
    "Connection",
    "Adapter",
    "Hardware address",
];

pub struct Line {
    pub root: gtk4::Box,
    pub value: Label,
}

pub struct ConnectionDetails {
    /// Folds [`Self::tray`] out.
    pub button: Button,
    pub tray: Revealer,
    /// Under the lines, for what a caller adds.
    pub actions: gtk4::Box,
    lines: Vec<Line>,
    auto: (gtk4::Box, Switch),
    auto_title: Label,
    metered: (gtk4::Box, Switch),
    powersave: (gtk4::Box, Switch),
    edit: Button,
    has_editor: bool,
    shown: Rc<RefCell<Option<Details>>>,
    /// Set while the switches are moved to match the state, so the handlers
    /// know it was not a hand.
    syncing: Rc<Cell<bool>>,
}

impl ConnectionDetails {
    /// `of` is the name of the connection, for a screen reader.
    pub fn new(service: &Rc<NetworkService>, of: &Label) -> Self {
        let button = ui::button_with(ui::Face::Label("Details"), ui::Kind::Flat, ui::Size::Small);
        ui::a11y::describe(&button, of);
        let tray = ui::revealer(
            RevealerTransitionType::SlideDown,
            posture_tokens::motion::EXPAND,
        );
        {
            let tray = tray.downgrade();
            button.connect_clicked(move |b| {
                let Some(tray) = tray.upgrade() else { return };
                let open = !tray.reveals_child();
                tray.set_reveal_child(open);
                b.set_label(if open { "Less" } else { "Details" });
            });
        }

        let body = ui::vbox(0);
        body.add_css_class("network-details");
        let lines = LINES.map(|name| line(&body, name)).into();
        let shown: Rc<RefCell<Option<Details>>> = Rc::default();
        let syncing: Rc<Cell<bool>> = Rc::default();
        let switch = |title: &str, words: &str, command: fn(&Details, bool) -> Option<Command>| {
            let (row, switch) = ui::switch_row(title, words);
            body.append(&row.root);
            let (service, shown, syncing) = (service.clone(), shown.clone(), syncing.clone());
            switch.connect_state_set(move |_, on| {
                if !syncing.get()
                    && let Some(command) = shown.borrow().as_ref().and_then(|d| command(d, on))
                {
                    service.send(command);
                }
                gtk4::glib::Propagation::Proceed
            });
            (row, switch)
        };
        let (auto, auto_switch) = switch("Joins by itself", "", |d, on| {
            Some(Command::Autoconnect {
                connection: d.connection.as_ref()?.path.clone(),
                on,
            })
        });
        let (metered, metered_switch) = switch(
            "Metered",
            "Programs hold back big downloads on it",
            |d, on| {
                Some(Command::Metered {
                    connection: d.connection.as_ref()?.path.clone(),
                    device: d.device.clone(),
                    on,
                })
            },
        );
        let (powersave, powersave_switch) = switch(
            "Power saving",
            "Saves battery, answers more slowly",
            |d, on| {
                Some(Command::PowerSaving {
                    connection: d.connection.as_ref()?.path.clone(),
                    on,
                })
            },
        );

        let actions = ui::hbox(2);
        actions.add_css_class("network-actions");
        let edit = ui::button_with(
            ui::Face::Label("Change addresses and DNS…"),
            ui::Kind::Flat,
            ui::Size::Small,
        );
        edit.set_tooltip_text(Some("Opens the connection editor"));
        {
            let (service, shown) = (service.clone(), shown.clone());
            edit.connect_clicked(move |_| {
                let shown = shown.borrow();
                let connection = shown.as_ref().and_then(|d| d.connection.as_ref());
                service.send(Command::Editor(connection.map(|c| c.uuid.clone())));
            });
        }
        actions.append(&edit);
        body.append(&actions);
        tray.set_child(Some(&body));

        // For the pictures.
        if posture_base_core::demo::var("POSTURE_DEMO_DETAILS").is_some() {
            button.emit_clicked();
        }
        ConnectionDetails {
            button,
            tray,
            actions,
            lines,
            auto: (auto.root, auto_switch),
            auto_title: auto.title,
            metered: (metered.root, metered_switch),
            powersave: (powersave.root, powersave_switch),
            edit,
            has_editor: has_editor(),
            shown,
            syncing,
        }
    }

    /// `adapter` is what the adapter is, in words.
    pub fn update(&self, details: &Details, adapter: &str) {
        let of = |v: &Option<String>| v.clone().unwrap_or_default();
        let link = [
            details.security.clone(),
            details
                .freq_mhz
                .map(|f| freq_band_label(f).to_string())
                .unwrap_or_default(),
        ];
        let link: Vec<String> = link.into_iter().filter(|s| !s.is_empty()).collect();
        let mut address = of(&details.ip4);
        if details.fixed && !address.is_empty() {
            address.push_str(" (fixed)");
        }
        let values = [
            details.server.clone(),
            address,
            of(&details.ip6),
            of(&details.gateway),
            details.dns.join("\n"),
            details
                .bitrate_mbps
                .filter(|b| *b > 0)
                .map(|b| format!("{b} Mb/s"))
                .unwrap_or_default(),
            link.join(" · "),
            adapter.to_string(),
            of(&details.hw_address),
        ];
        for (line, value) in self.lines.iter().zip(&values) {
            line.root.set_visible(!value.is_empty());
            if line.value.label() != *value {
                line.value.set_label(value);
            }
        }

        let stored = details.connection.is_some();
        self.auto_title.set_label(match details.kind {
            Kind::Network => "Joins by itself",
            Kind::Tunnel | Kind::Vpn => "Connects by itself",
        });
        self.syncing.set(true);
        for ((row, switch), there, on) in [
            (
                &self.auto,
                stored && details.kind != Kind::Vpn,
                details.autoconnect,
            ),
            (
                &self.metered,
                stored && details.kind == Kind::Network,
                details.metered.is_metered(),
            ),
            (
                &self.powersave,
                stored && details.freq_mhz.is_some(),
                details.power_saving,
            ),
        ] {
            row.set_visible(there);
            switch.set_active(on);
            switch.set_state(on);
        }
        self.syncing.set(false);
        self.edit.set_visible(stored && self.has_editor);
        *self.shown.borrow_mut() = Some(details.clone());
    }

    /// It is set elsewhere. After each [`Self::update`].
    pub fn only_read(&self) {
        self.auto.0.set_visible(false);
        self.edit.set_visible(false);
    }
}

/// `name` and its value.
pub fn fact(into: &gtk4::Box, name: &str) -> Line {
    let row = ui::row("", name, "");
    let line = value_of(&row);
    into.append(&row.root);
    line
}

/// A value at the end of `row`.
fn value_of(row: &ui::Row) -> Line {
    let value = ui::text("", ui::Text::Label, ui::Tone::Muted);
    value.set_xalign(1.0);
    value.set_justify(gtk4::Justification::Right);
    value.set_wrap(true);
    value.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    // Whole on one line for as long as there is room.
    value.set_natural_wrap_mode(gtk4::NaturalWrapMode::None);
    row.end.append(&value);
    Line {
        root: row.root.clone(),
        value,
    }
}

/// `name`, its value, and Copy for what one types elsewhere.
fn line(into: &gtk4::Box, name: &str) -> Line {
    let row = ui::row("", name, "");
    let line = value_of(&row);
    if !matches!(name, "Speed" | "Connection" | "Adapter") {
        let copy = ui::button_with(ui::Face::Label("Copy"), ui::Kind::Flat, ui::Size::Small);
        ui::a11y::describe(&copy, &row.title);
        let back = Timeout::new();
        let value = line.value.downgrade();
        copy.connect_clicked(move |b| {
            let Some(value) = value.upgrade() else { return };
            let text = value.label().replace(" (fixed)", "").replace('\n', ", ");
            b.clipboard().set_text(&text);
            b.set_label("Copied");
            ui::a11y::say(b, &format!("Copied {text}"));
            let b = b.downgrade();
            back.arm(Duration::from_secs(2), move || {
                if let Some(b) = b.upgrade() {
                    b.set_label("Copy");
                }
            });
        });
        row.end.append(&copy);
    }
    into.append(&row.root);
    line
}
