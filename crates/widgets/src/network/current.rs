//! The connection in use: its name, how it is, and the way out of it.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, Label, Spinner};

use posture_devices::network::model::{self, Activation, Details, Snapshot};
use posture_devices::network::service::{Ask, Command, NetworkService};
use posture_devices::network::{
    ActiveConnection, ConnectivityState, ICON_DISCONNECTED, ICON_ETHERNET, display_name,
    signal_icon,
};
use posture_ui::ui;

use super::company;
use super::details::ConnectionDetails;
use super::{set_signal_glyph, signal_tone};
use crate::Place;

pub struct Current {
    pub root: gtk4::Box,
    place: Place,
    row: ui::Row,
    spinner: Spinner,
    disconnect: Button,
    portal: gtk4::Box,
    /// Anybody can pass for this network.
    anyone: Label,
    /// Only in the settings.
    details: Option<ConnectionDetails>,
}

/// What the card is about.
enum Shown<'a> {
    Wifi {
        ssid: &'a str,
        signal: u8,
        details: Option<&'a Details>,
        /// It carries the traffic, so what is known of that is its.
        leads: bool,
    },
    Cable {
        device: &'a str,
    },
    Coming(&'a Activation),
}

/// The launcher shows what carries the traffic. The settings have the cables
/// in a group of their own, and show the Wi-Fi beside one too.
fn shown(s: &Snapshot, place: Place) -> Option<Shown<'_>> {
    if let ActiveConnection::Wifi { ssid, signal, .. } = &s.active {
        return Some(Shown::Wifi {
            ssid,
            signal: *signal,
            details: s.wifi_details.as_ref(),
            leads: true,
        });
    }
    if let (ActiveConnection::Ethernet { device }, Place::Launcher) = (&s.active, place) {
        return Some(Shown::Cable { device });
    }
    if let Some(n) = s.networks.iter().find(|n| n.in_use) {
        return Some(Shown::Wifi {
            ssid: &n.ssid,
            signal: n.signal,
            details: s.wifi_details.as_ref(),
            leads: false,
        });
    }
    s.activating.as_ref().map(Shown::Coming)
}

/// The network that the card has, so that the list has not.
pub fn network(s: &Snapshot, place: Place) -> Option<&str> {
    match shown(s, place)? {
        Shown::Wifi { ssid, .. } => Some(ssid),
        Shown::Coming(a) => Some(&a.ssid),
        Shown::Cable { .. } => None,
    }
}

impl Current {
    pub fn new(service: &Rc<NetworkService>, place: Place) -> Current {
        let root = match place {
            Place::Launcher => ui::group(1),
            Place::Settings => ui::vbox(0),
        };
        root.add_css_class("network-hero");
        let row = ui::row(ICON_DISCONNECTED, "", "");
        ui::glyph::adopt(&row.icon, ui::Text::Title, ui::Tone::Fg);
        let spinner = Spinner::new();
        spinner.set_visible(false);
        let disconnect = ui::button_with(
            ui::Face::Label("Disconnect"),
            ui::Kind::Secondary,
            ui::Size::Small,
        );
        {
            let service = service.clone();
            disconnect.connect_clicked(move |_| service.send(Command::Network(Ask::Stop)));
        }
        row.end.append(&spinner);
        row.end.append(&disconnect);
        root.append(&row.root);

        let portal = ui::hbox(3);
        portal.add_css_class("network-hero-line");
        let words = ui::text(
            "This network wants you to sign in",
            ui::Text::Label,
            ui::Tone::Warning,
        );
        words.set_hexpand(true);
        words.set_xalign(0.0);
        let sign_in = ui::button_with(
            ui::Face::Label("Sign in"),
            ui::Kind::Primary,
            ui::Size::Small,
        );
        {
            let service = service.clone();
            sign_in.connect_clicked(move |_| service.send(Command::SignIn));
        }
        portal.append(&words);
        portal.append(&sign_in);
        portal.set_visible(false);
        root.append(&portal);
        let anyone = company::anyone_line(&row);

        let details = (place == Place::Settings).then(|| {
            let details = ConnectionDetails::new(service, &row.title);
            row.end.append(&details.button);
            root.append(&details.tray);
            details
        });
        root.set_visible(false);
        Current {
            root,
            place,
            row,
            spinner,
            disconnect,
            portal,
            anyone,
            details,
        }
    }

    pub fn update(&self, s: &Snapshot) {
        let shown = shown(s, self.place);
        self.root.set_visible(shown.is_some());
        let Some(shown) = shown else {
            self.spinner.stop();
            return;
        };
        let coming = matches!(shown, Shown::Coming(_));
        self.spinner.set_visible(coming);
        self.spinner.set_spinning(coming);
        self.disconnect
            .set_visible(!matches!(shown, Shown::Cable { .. }));
        self.disconnect
            .set_label(if coming { "Cancel" } else { "Disconnect" });

        let mut connectivity = &s.connectivity;
        let (icon, tone, title, details) = match &shown {
            Shown::Wifi {
                ssid,
                signal,
                details,
                leads,
            } => {
                if !leads {
                    connectivity = &ConnectivityState::Unknown;
                }
                (
                    signal_icon(*signal),
                    signal_tone(*signal),
                    ssid.to_string(),
                    *details,
                )
            }
            Shown::Cable { device } => {
                // The adapter's name, as the settings show it.
                let adapter = s.interfaces.iter().find(|i| i.device == *device);
                let name = adapter.map_or_else(
                    || format!("Wired · {device}"),
                    |i| display_name(&i.label, i.mac.as_deref()),
                );
                (ICON_ETHERNET, ui::Tone::Fg, name, s.details.as_ref())
            }
            Shown::Coming(a) => (signal_icon(60), ui::Tone::Fg, a.ssid.clone(), None),
        };
        set_signal_glyph(&self.row.icon, icon, tone);
        self.row.title.set_label(&title);

        let (words, tone) = match &shown {
            Shown::Coming(a) => (a.stage.to_string(), ui::Tone::Accent),
            _ => (
                model::active_subtitle(connectivity, details),
                match connectivity {
                    ConnectivityState::Full | ConnectivityState::Unknown => ui::Tone::Muted,
                    _ => ui::Tone::Warning,
                },
            ),
        };
        self.row.subtitle.set_label(&words);
        self.row.subtitle.set_visible(true);
        ui::set_tone(&self.row.subtitle, tone);
        self.portal
            .set_visible(!coming && *connectivity == ConnectivityState::Portal);
        self.anyone
            .set_visible(network(s, self.place).is_some_and(|n| model::is_unchecked(&s.saved, n)));

        if let Some(tray) = &self.details {
            tray.button.set_visible(details.is_some());
            tray.tray.set_visible(details.is_some());
            if let Some(d) = details {
                tray.update(d, &d.device);
            }
        }
    }
}
