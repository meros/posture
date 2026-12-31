//! Canned network states, for screenshots.
//!
//! The render harness talks to the machine's real NetworkManager, and the
//! states worth a picture ("connecting", "wrong password", "sign-in
//! required", airplane mode) are ones nobody should cause on a real
//! machine to take one. `POSTURE_NET_FIXTURE=<name>` makes the pages draw
//! one of these instead, with every action turned into a no-op.

use std::sync::Arc;

use super::company::{Authority, Company};
use super::model::{
    Activation, Connection, Details, Failure, Kind, Metered, Missing, SavedNetwork, Snapshot,
};
use super::service::{Adding, NetState};
use super::tailscale::{Peer, Status};
use super::vpn_file::{Fault, VpnFile};
use super::{
    ActiveConnection, ConnectivityState, Link, NetworkInterface, VpnConnection, WifiNetwork, model,
};

/// The fixture the environment asks for, if any.
pub fn requested() -> Option<String> {
    posture_base_core::demo::var("POSTURE_NET_FIXTURE")
}

fn wifi(
    ssid: &str,
    signal: u8,
    security: &str,
    freq: u32,
    known: bool,
    in_use: bool,
) -> WifiNetwork {
    WifiNetwork {
        ssid: ssid.into(),
        signal,
        security: security.into(),
        in_use,
        is_known: known,
        freq_mhz: Some(freq),
    }
}

/// The connection numbered `n`.
fn stored(n: u32) -> Connection {
    Connection {
        path: format!("/org/freedesktop/NetworkManager/Settings/{n}"),
        uuid: format!("00000000-0000-4000-8000-{n:012}"),
    }
}

fn saved(n: u32, ssid: &str, autoconnect: bool, last_used: u64) -> SavedNetwork {
    SavedNetwork {
        path: stored(n).path,
        id: ssid.into(),
        ssid: ssid.into(),
        autoconnect,
        last_used,
        company: None,
        unchecked: false,
    }
}

/// A cable in the computer's own port.
fn cable() -> Details {
    Details {
        device: "enp0s31f6".into(),
        hw_address: Some("02:00:00:00:00:02".into()),
        ip4: Some("192.168.1.50".into()),
        gateway: Some("192.168.1.1".into()),
        dns: vec!["192.168.1.1".into()],
        bitrate_mbps: Some(1000),
        connection: Some(stored(9)),
        autoconnect: true,
        ..Default::default()
    }
}

/// A WireGuard VPN.
fn tunnel(n: u32, name: &str, server: &str, up: bool) -> VpnConnection {
    let mut details = Details {
        kind: Kind::Tunnel,
        server: server.into(),
        device: "wg-example".into(),
        connection: Some(stored(n)),
        ..Default::default()
    };
    if up {
        details.ip4 = Some("10.64.0.7".into());
        details.dns = vec!["10.64.0.1".into()];
    }
    VpnConnection {
        name: name.into(),
        active: up,
        coming: false,
        vpn_type: "WireGuard".into(),
        temporary: false,
        details,
    }
}

fn base() -> Snapshot {
    Snapshot {
        available: true,
        has_wifi: true,
        wifi_enabled: true,
        wifi_blocked: false,
        wwan_enabled: None,
        bluetooth_powered: Some(true),
        active: ActiveConnection::Wifi {
            ssid: "Example 5G".into(),
            signal: 82,
            device: "wlp0s20f3".into(),
            freq_mhz: Some(5180),
        },
        details: Some(Details {
            device: "wlp0s20f3".into(),
            hw_address: Some("02:00:00:00:00:01".into()),
            ip4: Some("192.168.1.42".into()),
            ip6: Some("2a02:aa1:1024:9e00::42".into()),
            gateway: Some("192.168.1.1".into()),
            dns: vec!["192.168.1.1".into(), "1.1.1.1".into()],
            bitrate_mbps: Some(866),
            freq_mhz: Some(5180),
            security: "WPA3".into(),
            metered: Metered::No,
            connection: Some(stored(1)),
            autoconnect: true,
            power_saving: false,
            fixed: false,
            ..Default::default()
        }),
        wifi_details: None,
        connectivity: ConnectivityState::Full,
        portal_uri: Some("http://nmcheck.gnome.org/check_network_status.txt".into()),
        iwd: false,
        networks: vec![
            wifi("Example 5G", 82, "WPA3", 5180, true, true),
            wifi("Example", 74, "WPA2", 2437, true, false),
            wifi("Demo Café", 61, "", 2412, false, false),
            wifi("Router-4F2C", 55, "WPA2", 5500, false, false),
            wifi("Demo phone", 44, "WPA2 WPA3", 5745, false, false),
            wifi("Guest network", 28, "WPA2", 2462, false, false),
        ],
        saved: vec![
            saved(1, "Example 5G", true, 1_790_400_000),
            saved(2, "Example", true, 1_790_300_000),
            saved(3, "SJ Resenär", false, 1_780_000_000),
        ],
        vpns: vec![
            tunnel(6, "Office", "vpn.example.org:51820", false),
            tunnel(7, "Example Abroad", "203.0.113.9:51820", true),
        ],
        interfaces: vec![NetworkInterface {
            device: "enp0s31f6".into(),
            iface_type: "ethernet".into(),
            enabled: false,
            banned: false,
            label: "Ethernet (built-in)".into(),
            chipset: Some("Intel I219-LM".into()),
            mac: Some("02:00:00:00:00:02".into()),
            link: Link::NoCable,
            details: None,
        }],
        activating: None,
        missing: Missing::Unread,
        last_scan: 1,
    }
}

/// The snapshot for `name`; unknown names get the connected state.
pub fn snapshot(name: &str) -> Snapshot {
    let mut s = state_of(name);
    if s.has_wifi && s.active != ActiveConnection::Disconnected {
        s.wifi_details = s.details.clone();
    }
    if name == "both" {
        plug_in(&mut s);
    }
    s
}

/// A cable carries the traffic.
fn plug_in(s: &mut Snapshot) {
    s.details = Some(cable());
    s.active = ActiveConnection::Ethernet {
        device: "enp0s31f6".into(),
    };
    s.interfaces[0].enabled = true;
    s.interfaces[0].link = Link::Up;
    s.interfaces[0].details = Some(cable());
}

fn state_of(name: &str) -> Snapshot {
    let mut s = base();
    match name {
        "connecting" => {
            s.active = ActiveConnection::Disconnected;
            s.details = None;
            s.connectivity = ConnectivityState::None;
            s.networks[0].in_use = false;
            s.activating = Some(Activation {
                ssid: "Example 5G".into(),
                stage: "Getting an address…",
            });
        }
        "wrong-password" => {
            s.active = ActiveConnection::Disconnected;
            s.details = None;
            s.connectivity = ConnectivityState::None;
            s.networks[0].in_use = false;
        }
        // A company's networks: one new, one saved that nobody checks.
        "company" | "company-iwd" => {
            s.iwd = name == "company-iwd";
            let staff = wifi("Example Staff", 71, "WPA2 802.1X", 5220, false, false);
            let guests = wifi("Example Guests", 58, "WPA2 802.1X", 5260, true, false);
            s.networks.splice(1..1, [staff, guests]);
            s.saved.insert(
                1,
                SavedNetwork {
                    company: Some(Company {
                        ssid: "Example Guests".into(),
                        user: "user".into(),
                        authority: Authority::Unchecked,
                        ..Default::default()
                    }),
                    unchecked: true,
                    ..saved(4, "Example Guests", true, 1_790_350_000)
                },
            );
        }
        "portal" => {
            s.active = ActiveConnection::Wifi {
                ssid: "Demo Café".into(),
                signal: 61,
                device: "wlp0s20f3".into(),
                freq_mhz: Some(2412),
            };
            if let Some(d) = s.details.as_mut() {
                d.freq_mhz = Some(2412);
                d.bitrate_mbps = Some(72);
                d.security = String::new();
                d.connection = Some(stored(5));
                d.metered = Metered::GuessYes;
            }
            s.connectivity = ConnectivityState::Portal;
            s.networks[0].in_use = false;
            s.networks[2].in_use = true;
            s.networks[2].is_known = true;
        }
        "airplane" => {
            s.wifi_enabled = false;
            s.bluetooth_powered = Some(false);
            s.active = ActiveConnection::Disconnected;
            s.details = None;
            s.connectivity = ConnectivityState::None;
            s.networks.clear();
            s.vpns.iter_mut().for_each(|v| v.active = false);
        }
        // NetworkManager is not on the bus.
        "service-down" => {
            s = Snapshot {
                missing: Missing::Answer,
                ..Default::default()
            };
        }
        // The system comes without NetworkManager.
        "no-service" => {
            s = Snapshot {
                missing: Missing::Service,
                ..Default::default()
            };
        }
        // The radio is off at a hardware switch.
        "blocked" => {
            s.wifi_enabled = false;
            s.wifi_blocked = true;
            s.active = ActiveConnection::Disconnected;
            s.details = None;
            s.connectivity = ConnectivityState::None;
            s.networks.clear();
        }
        // A machine with no Wi-Fi at all, on a cable.
        "no-wifi" => {
            s.has_wifi = false;
            s.wifi_enabled = false;
            s.bluetooth_powered = None;
            s.networks.clear();
            s.saved.clear();
            plug_in(&mut s);
        }
        _ => {}
    }
    s
}

/// Everything the pages draw for `name`.
pub fn state(name: &str) -> NetState {
    NetState {
        snap: snapshot(name),
        tailscale: tailscale(name),
        failure: (name == "wrong-password").then(|| Failure {
            ssid: "Example 5G".into(),
            text: model::failure_text(8),
            needs_password: true,
        }),
        vpn_file: vpn_file(name),
        ..Default::default()
    }
}

/// A VPN's file on its way in.
fn vpn_file(name: &str) -> Option<Adding> {
    Some(match name {
        "vpn-file" => Adding::Ready(Arc::new(VpnFile::fixture())),
        "vpn-file-refused" => Adding::Refused(
            Arc::new(VpnFile::fixture()),
            Fault::Words("You may not add networks on this computer".into()),
        ),
        "vpn-file-bad" => Adding::Bad(Fault::Words("The key on line 2 is not a valid one".into())),
        "vpn-no-plugin" => Adding::Bad(Fault::NoOpenVpn),
        _ => return None,
    })
}

pub fn tailscale(name: &str) -> Option<Status> {
    (!matches!(name, "airplane" | "no-service")).then(|| Status {
        state: "Running".into(),
        tailnet: Some("example.github".into()),
        self_ip: Some("100.64.0.1".into()),
        self_name: Some("laptop".into()),
        exit_node: None,
        exit_options: vec![
            Peer {
                name: "server".into(),
                ip: "100.64.0.2".into(),
                online: true,
            },
            Peer {
                name: "cabin-pi".into(),
                ip: "100.64.0.3".into(),
                online: false,
            },
        ],
        peers_online: 2,
        peers_total: 3,
    })
}
