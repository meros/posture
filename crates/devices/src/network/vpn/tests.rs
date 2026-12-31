//! VPNs of a NetworkManager made up here: no real one is touched.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};

use super::*;
use crate::network::snapshot::owned;

const ONE: &str = "/org/freedesktop/NetworkManager/Settings/1";
const TWO: &str = "/org/freedesktop/NetworkManager/Settings/2";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const IP4: &str = "/org/freedesktop/NetworkManager/IP4Config/1";

#[derive(Default)]
struct Asked {
    calls: Vec<String>,
    /// The state that a VPN ends in, and why.
    ends: (u32, u32),
}
type Shared = Arc<Mutex<Asked>>;

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).unwrap()
}

struct Manager(Shared);
#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn active_connections(&self) -> Vec<OwnedObjectPath> {
        vec![path(ACTIVE)]
    }
    async fn activate_connection(
        &self,
        connection: OwnedObjectPath,
        device: OwnedObjectPath,
        _specific: OwnedObjectPath,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> OwnedObjectPath {
        let (state, reason) = {
            let mut asked = self.0.lock().unwrap();
            asked.calls.push(format!("up {connection} on {device}"));
            asked.ends
        };
        let active = SignalEmitter::new(emitter.connection(), ACTIVE).unwrap();
        Active::state_changed_to(&active, 1, 1).await.unwrap();
        Active::state_changed_to(&active, state, reason)
            .await
            .unwrap();
        if state > ACTIVATED {
            Active::state_changed_to(&active, 4, 0).await.unwrap();
        }
        path(ACTIVE)
    }
}

struct Active(Shared);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        path(TWO)
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.0.lock().unwrap().ends.0
    }
    #[zbus(property)]
    fn ip4_config(&self) -> OwnedObjectPath {
        path(IP4)
    }
    #[zbus(signal, name = "StateChanged")]
    async fn state_changed_to(
        emitter: &SignalEmitter<'_>,
        state: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

struct Ip4;
#[zbus::interface(name = "org.freedesktop.NetworkManager.IP4Config")]
impl Ip4 {
    #[zbus(property)]
    fn address_data(&self) -> Vec<HashMap<String, OwnedValue>> {
        let address = owned(Value::from("10.8.0.2")).unwrap();
        vec![HashMap::from([("address".to_string(), address)])]
    }
}

struct Saved;
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl Saved {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        vec![path(ONE), path(TWO)]
    }
}

struct Stored(Shared, &'static str);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Stored {
    #[zbus(property)]
    fn filename(&self) -> String {
        format!("{}/NetworkManager/system-connections/x", self.1)
    }
    fn get_settings(&self) -> Settings {
        let section = |entries: Vec<(&str, Value)>| -> HashMap<String, OwnedValue> {
            entries
                .into_iter()
                .map(|(k, v)| (k.into(), owned(v).unwrap()))
                .collect()
        };
        // Two with one name.
        let mut connection = vec![("id", Value::from("Office"))];
        if self.1 == "/var/run" {
            let peer = HashMap::from([("endpoint", Value::from("vpn.example.org:51820"))]);
            connection.push(("type", "wireguard".into()));
            connection.push(("uuid", "one".into()));
            connection.push(("autoconnect", false.into()));
            return HashMap::from([
                ("connection".into(), section(connection)),
                (
                    "wireguard".into(),
                    section(vec![("peers", Value::from(vec![peer]))]),
                ),
            ]);
        }
        connection.push(("type", "vpn".into()));
        connection.push(("uuid", "two".into()));
        let data = HashMap::from([("remote", "vpn.example.com:1194:udp, 203.0.113.7")]);
        let service = "org.freedesktop.NetworkManager.openvpn";
        HashMap::from([
            ("connection".into(), section(connection)),
            (
                "vpn".into(),
                section(vec![
                    ("service-type", service.into()),
                    ("data", Value::from(data)),
                ]),
            ),
        ])
    }
    fn delete(&self) {
        let call = format!("delete {}", self.1);
        self.0.lock().unwrap().calls.push(call);
    }
}

fn network_manager(ends: (u32, u32)) -> (Shared, Connection, Connection) {
    let shared: Shared = Arc::new(Mutex::new(Asked {
        ends,
        ..Default::default()
    }));
    let s = shared.clone();
    let (server, client) = zbus::block_on(async move {
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let server = zbus::connection::Builder::unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(nm::MANAGER_PATH, Manager(s.clone()))
            .and_then(|b| b.serve_at(nm::SETTINGS_PATH, Saved))
            .and_then(|b| b.serve_at(ACTIVE, Active(s.clone())))
            .and_then(|b| b.serve_at(IP4, Ip4))
            .and_then(|b| b.serve_at(ONE, Stored(s.clone(), "/var/run")))
            .and_then(|b| b.serve_at(TWO, Stored(s.clone(), "/etc")))
            .unwrap()
            .build();
        let client = zbus::connection::Builder::unix_stream(b).p2p().build();
        let (server, client) = tokio::join!(server, client);
        (server.unwrap(), client.unwrap())
    });
    (shared, server.into(), client.into())
}

#[test]
fn two_with_one_name_are_two_and_each_says_what_it_is() {
    let (_, _server, conn) = network_manager((ACTIVATED, 1));
    let all = all(&conn);
    let [one, two] = &all[..] else {
        panic!("{all:?}")
    };
    assert!(!one.active && one.temporary);
    assert_eq!(one.vpn_type, "WireGuard");
    assert_eq!(one.details.kind, Kind::Tunnel);
    assert_eq!(one.details.server, "vpn.example.org:51820");
    assert!(!one.details.autoconnect && one.details.ip4.is_none());

    assert!(two.active && !two.coming && !two.temporary);
    assert_eq!(two.vpn_type, "OpenVPN");
    assert_eq!(two.details.kind, Kind::Vpn);
    assert_eq!(two.details.server, "vpn.example.com:1194:udp\n203.0.113.7");
    assert_eq!(two.details.ip4.as_deref(), Some("10.8.0.2"));
    let stored = two.details.connection.as_ref().unwrap();
    assert_eq!((stored.path.as_str(), stored.uuid.as_str()), (TWO, "two"));
}

#[test]
fn a_vpn_goes_up_by_its_path_and_says_why_it_did_not() {
    let (asked, _server, conn) = network_manager((ACTIVATED, 1));
    up_on(&conn, TWO).unwrap();
    // On no device: on the Wi-Fi card NetworkManager would refuse it.
    let calls = asked.lock().unwrap().calls.clone();
    assert_eq!(calls, [format!("up {TWO} on /")]);
    for (reason, words) in [
        (6, "The server did not answer"),
        (9, "Password needed"),
        (10, "The server did not take the sign-in"),
        (0, "Could not connect"),
    ] {
        let (_, _server, conn) = network_manager((3, reason));
        assert_eq!(up_on(&conn, TWO).unwrap_err(), words);
    }
    let (_, _server, conn) = network_manager((3, REASON_USER));
    assert!(up_on(&conn, TWO).is_ok(), "somebody switched it off");
}

#[test]
fn a_vpn_is_removed_by_its_path() {
    let (asked, _server, conn) = network_manager((ACTIVATED, 1));
    remove_on(&conn, TWO).unwrap();
    assert_eq!(asked.lock().unwrap().calls, ["delete /etc"]);
    assert!(remove_on(&conn, "/org/freedesktop/NetworkManager/Settings/9").is_err());
}
