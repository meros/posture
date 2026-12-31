//! The Network page: everything the launcher's Wi-Fi page has, each part as a
//! group, and what is needed less often: cables, saved networks and what a
//! connection is made of.
//!
//! The controls are `posture_widgets::network::NetworkControls`, a second
//! time. NetworkManager keeps what is set there, so the page has no Reset. The
//! one switch in the settings file is who asks for passwords.

use std::path::PathBuf;
use std::rc::Rc;

use posture_devices::network::service::NetworkService;
use posture_model::store::{self, Network};
use posture_settings_kit::search::{Entry, row};
use posture_settings_kit::{away, form};
use posture_widgets::Place;
use posture_widgets::network::NetworkControls;

use gtk4::gio;
use gtk4::prelude::*;

use super::{View, frame};

pub struct NetworkPane {
    root: gtk4::Box,
    controls: Option<NetworkControls>,
}

impl NetworkPane {
    pub fn new(service: Option<Rc<NetworkService>>) -> Self {
        let root = form::pane();
        let controls = service.map(|s| NetworkControls::new(s, Place::Settings, &root));
        if let Some(c) = &controls {
            c.choose_vpn_with(Rc::new(choose_vpn));
            root.append(&frame("Network", "", &c.trouble));
            root.append(&frame("Wi-Fi", "", &c.wifi));
            root.append(&frame(
                "Networks in range",
                "Posture looks for them while this page is open.",
                &c.networks,
            ));
            if let Some(rest) = &c.rest {
                root.append(&frame("Wired", "", &rest.wired));
                root.append(&frame("Other adapters", "", &rest.others));
            }
            root.append(&frame("VPN", "", &c.vpn));
            if let Some(rest) = &c.rest {
                root.append(&frame(
                    "Saved networks",
                    "With the switch on, the computer joins the network by itself.",
                    &rest.saved,
                ));
            }
        }
        let passwords = passwords();
        root.append(&passwords);
        NetworkPane { root, controls }
    }
}

const ASKS: form::Toggle<Network> = form::Toggle {
    label: "Ask when a network or a VPN needs a password",
    hint: "Turn it off to have another program ask. Posture leaves it to nm-applet, GNOME and Plasma by itself.",
    line: None,
    get: |n| n.ask_passwords,
    set: |n, on| n.ask_passwords = on,
};

/// The switch of the agent (`posture polkit-agent`).
fn passwords() -> gtk4::Box {
    let group = form::section_box("Passwords", "");
    let (row, switch) = ASKS.row(&store::current().network());
    group.append(&row);
    switch.connect_active_notify(|s| {
        let on = s.is_active();
        if store::current().network().ask_passwords != on {
            store::edit::<Network>(|n| (ASKS.set)(n, on));
        }
    });
    store::watch_section(
        &switch,
        |s| s.network(),
        |switch, n| {
            switch.set_active(n.ask_passwords);
        },
    );
    group
}

/// Ask for a VPN's file.
fn choose_vpn(button: &gtk4::Button, chosen: Box<dyn FnOnce(PathBuf)>) {
    let filters = gio::ListStore::new::<gtk4::FileFilter>();
    let vpns = gtk4::FileFilter::new();
    vpns.set_name(Some("VPN files"));
    vpns.add_suffix("conf");
    vpns.add_suffix("ovpn");
    filters.append(&vpns);
    let all = gtk4::FileFilter::new();
    all.set_name(Some("All files"));
    all.add_pattern("*");
    filters.append(&all);
    let dialog = gtk4::FileDialog::builder()
        .title("Choose a VPN file")
        .modal(false)
        .filters(&filters)
        .build();
    away::choose_file(button, dialog, chosen);
}

impl View for NetworkPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn refresh(&self) {
        if let Some(controls) = &self.controls {
            controls.refresh();
        }
    }
}

pub const SEARCH: &[Entry] = &[
    row(
        "Wi-Fi",
        "",
        "Turn Wi-Fi on or off, and see the network in use",
        &[
            "airplane mode",
            "flight mode",
            "details",
            "ip address",
            "address",
            "router",
            "gateway",
            "dns",
            "mac address",
            "hardware address",
            "speed",
            "metered",
            "wifi power saving",
        ],
    ),
    row(
        "Networks in range",
        "",
        "Join a Wi-Fi network",
        &[
            "join wifi",
            "connect to wifi",
            "hidden network",
            "company network",
            "eduroam",
            "wifi password",
        ],
    ),
    row(
        "Wired",
        "",
        "Cables and their adapters",
        &[
            "ethernet",
            "cable",
            "lan",
            "network adapter",
            "ip address",
            "dns",
            "block adapter",
            "rename adapter",
        ],
    ),
    row(
        "VPN",
        "",
        "Turn a VPN on or off, add one from a file, or remove one",
        &[
            "wireguard",
            "openvpn",
            "add vpn",
            "vpn from a file",
            "import vpn",
            "ovpn",
            "remove vpn",
            "tailscale",
            "exit node",
            "tunnel",
        ],
    ),
    row(
        "Saved networks",
        "",
        "Forget a network, or stop joining it by itself",
        &[
            "forget wifi",
            "forget network",
            "known networks",
            "auto join",
            "autoconnect",
            "join by itself",
            "connection editor",
        ],
    ),
    row(
        "Passwords",
        "Ask when a network or a VPN needs a password",
        "Posture's own card, or another program's",
        &[
            "nm-applet",
            "secret agent",
            "vpn password",
            "wifi password",
            "ask for password",
            "keyring",
        ],
    )
    .keys(&["network.ask_passwords"])
    .toggle("network.ask_passwords"),
];
