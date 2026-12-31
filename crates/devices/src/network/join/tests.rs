//! A join against a NetworkManager made up here, on a bus of its own: what it
//! is asked, and what is left when a join fails.

use std::sync::{Arc, Mutex};

use zbus::object_server::SignalEmitter;

use super::*;

const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/1";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const NEW: &str = "/org/freedesktop/NetworkManager/Settings/1";
const SAVED: &str = "/org/freedesktop/NetworkManager/Settings/2";
const OTHER: &str = "/org/freedesktop/NetworkManager/Settings/3";
/// Nobody gives up.
static GO: AtomicBool = AtomicBool::new(false);

/// What the fake was asked, and how a join there ends.
#[derive(Default)]
struct Asked {
    calls: Vec<String>,
    settings: Option<Settings>,
    persist: Option<String>,
    /// The reason a join fails with, or it comes up.
    fails: Option<u32>,
    saved: Vec<Settings>,
    /// A join neither comes up nor fails.
    hangs: bool,
    /// What the panel's own agent says to a wrong password for "Attic", and
    /// for another network.
    agent: Vec<String>,
}

type Shared = Arc<Mutex<Asked>>;

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).unwrap()
}

struct Agents(Shared);

#[zbus::interface(name = "org.freedesktop.NetworkManager.AgentManager")]
impl Agents {
    fn register_with_capabilities(&self, id: String, _capabilities: u32) {
        self.0.lock().unwrap().calls.push(format!("agent {id}"));
    }
    fn unregister(&self) {
        self.0.lock().unwrap().calls.push("no agent".into());
    }
}

struct Manager(Shared);

impl Manager {
    async fn ends(&self, emitter: &SignalEmitter<'_>) {
        let (fails, agent) = {
            let asked = self.0.lock().unwrap();
            let last = asked.calls.iter().rfind(|c| c.contains("agent"));
            (asked.fails, last.is_some_and(|c| c != "no agent"))
        };
        for name in ["Attic", "Cellar"].into_iter().filter(|_| agent) {
            let settings = new_connection(name, "wrong-one", "WPA2", false).unwrap();
            let hints: Vec<&str> = Vec::new();
            let said = emitter
                .connection()
                .call_method(
                    None::<&str>,
                    "/org/freedesktop/NetworkManager/SecretAgent",
                    Some("org.freedesktop.NetworkManager.SecretAgent"),
                    "GetSecrets",
                    &(settings, path(NEW), SECURITY, hints, 3u32),
                )
                .await;
            let said = match said {
                Err(zbus::Error::MethodError(name, _, _)) => name.to_string(),
                other => format!("{other:?}"),
            };
            self.0.lock().unwrap().agent.push(said);
        }
        if let Some(reason) = fails {
            let device = SignalEmitter::new(emitter.connection(), DEVICE).unwrap();
            // As the real one does: the reason, and at once a device at rest.
            Device::moved(&device, 60, 50, REASON_REFUSED)
                .await
                .unwrap();
            Device::moved(&device, DEVICE_FAILED, 60, reason)
                .await
                .unwrap();
            Device::moved(&device, 30, DEVICE_FAILED, 0).await.unwrap();
        }
    }
}

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn devices(&self) -> Vec<OwnedObjectPath> {
        vec![path(DEVICE)]
    }

    async fn add_and_activate_connection2(
        &self,
        settings: Settings,
        device: OwnedObjectPath,
        _specific: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> (
        OwnedObjectPath,
        OwnedObjectPath,
        HashMap<String, OwnedValue>,
    ) {
        assert_eq!(device.as_str(), DEVICE);
        {
            let mut asked = self.0.lock().unwrap();
            asked.calls.push("add".into());
            asked.settings = Some(settings);
            asked.persist = options.get("persist").and_then(dbus::as_string);
        }
        self.ends(&emitter).await;
        (path(NEW), path(ACTIVE), HashMap::new())
    }

    fn deactivate_connection(&self, active: OwnedObjectPath) {
        assert_eq!(active.as_str(), ACTIVE);
        self.0.lock().unwrap().calls.push("deactivate".into());
    }

    async fn activate_connection(
        &self,
        connection: OwnedObjectPath,
        _device: OwnedObjectPath,
        _specific: OwnedObjectPath,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> OwnedObjectPath {
        self.0
            .lock()
            .unwrap()
            .calls
            .push(format!("activate {}", connection.as_str()));
        self.ends(&emitter).await;
        path(ACTIVE)
    }
}

struct Stored(Shared);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl Stored {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        let saved = self.0.lock().unwrap().saved.len();
        [SAVED, OTHER][..saved].iter().map(|p| path(p)).collect()
    }
}

struct Device;

#[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn interface(&self) -> String {
        "wlan0".into()
    }
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        nm::DEVICE_TYPE_WIFI
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        30
    }
    #[zbus(signal, name = "StateChanged")]
    async fn moved(
        emitter: &SignalEmitter<'_>,
        new: u32,
        old: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

struct Active(Shared);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn state(&self) -> u32 {
        let asked = self.0.lock().unwrap();
        if asked.hangs {
            1
        } else if asked.fails.is_some() {
            4
        } else {
            2
        }
    }
}

struct One(Shared, &'static str);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl One {
    fn get_settings(&self) -> Settings {
        let asked = self.0.lock().unwrap();
        let saved = &asked.saved[usize::from(self.1 == "other")];
        let copy = |v: &OwnedValue| v.try_clone().unwrap();
        saved
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.iter().map(|(k, v)| (k.clone(), copy(v))).collect(),
                )
            })
            .collect()
    }
    fn update(&self, settings: Settings) {
        let mut asked = self.0.lock().unwrap();
        asked.calls.push(format!("update {}", self.1));
        asked.settings = Some(settings);
    }
    fn update2(
        &self,
        settings: Settings,
        flags: u32,
        _args: HashMap<String, OwnedValue>,
    ) -> HashMap<String, OwnedValue> {
        assert!(settings.is_empty(), "the connection stays as it is");
        let mut asked = self.0.lock().unwrap();
        asked.calls.push(format!("keep {} {flags}", self.1));
        HashMap::new()
    }
    fn delete(&self) {
        let mut asked = self.0.lock().unwrap();
        asked.calls.push(format!("delete {}", self.1));
    }
}

/// The fake, and a connection to it. The first has to stay.
fn network_manager(
    fails: Option<u32>,
    saved: impl IntoIterator<Item = Settings>,
) -> (Shared, Connection, Connection) {
    let shared: Shared = Arc::new(Mutex::new(Asked {
        fails,
        saved: saved.into_iter().collect(),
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
            .and_then(|b| b.serve_at(nm::SETTINGS_PATH, Stored(s.clone())))
            .and_then(|b| {
                b.serve_at(
                    "/org/freedesktop/NetworkManager/AgentManager",
                    Agents(s.clone()),
                )
            })
            .and_then(|b| b.serve_at(DEVICE, Device))
            .and_then(|b| b.serve_at(ACTIVE, Active(s.clone())))
            .and_then(|b| b.serve_at(NEW, One(s.clone(), "new")))
            .and_then(|b| b.serve_at(SAVED, One(s.clone(), "saved")))
            .and_then(|b| b.serve_at(OTHER, One(s.clone(), "other")))
            .unwrap()
            .build();
        let client = zbus::connection::Builder::unix_stream(b).p2p().build();
        let (server, client) = tokio::join!(server, client);
        (server.unwrap(), client.unwrap())
    });
    (shared, server.into(), client.into())
}

fn text(settings: &Settings, section: &str, key: &str) -> Option<String> {
    settings.get(section)?.get(key).and_then(dbus::as_string)
}

fn sent(shared: &Shared) -> Settings {
    shared.lock().unwrap().settings.take().expect("settings")
}

fn calls(shared: &Shared) -> Vec<String> {
    let mut calls = shared.lock().unwrap().calls.clone();
    calls.retain(|c| !c.contains("agent"));
    calls
}

#[test]
fn a_join_answers_for_itself_so_that_no_card_asks() {
    let one = |s: &str| format!("org.freedesktop.NetworkManager.SecretAgent.{s}");
    let (asked, _server, conn) = network_manager(Some(REASON_NO_SECRETS), Some(attic()));
    for password in ["wrong-one", ""] {
        join_on(&conn, "Attic", password, "WPA2", false, &GO).unwrap_err();
        let mut asked = asked.lock().unwrap();
        let first = asked.calls.first().cloned();
        assert_eq!(first.as_deref(), Some("agent dev.posture.join"));
        assert_eq!(asked.calls.last().map(String::as_str), Some("no agent"));
        // Another network's question is for the card.
        assert_eq!(asked.agent, [one("UserCanceled"), one("NoSecrets")]);
        asked.agent.clear();
        asked.calls.clear();
    }
    // One whose password is asked for each time has the card.
    let mut each_time = attic();
    let security = each_time.get_mut(SECURITY).unwrap();
    security.insert("psk-flags".into(), OwnedValue::from(1u32));
    let (asked, _server, conn) = network_manager(None, Some(each_time));
    join_on(&conn, "Attic", "", "WPA2", false, &GO).unwrap();
    assert_eq!(
        asked.lock().unwrap().calls,
        ["activate /org/freedesktop/NetworkManager/Settings/2"]
    );
}

#[test]
fn a_hidden_network_is_asked_for_by_name_and_kept_once_it_is_up() {
    let (asked, _server, conn) = network_manager(None, None);
    join_on(&conn, "Attic", "hunter22", "WPA2", true, &GO).unwrap();
    let s = sent(&asked);
    assert!(is_hidden(&s));
    let ssid = Vec::<u8>::try_from(s[WIRELESS]["ssid"].try_clone().unwrap()).unwrap();
    assert_eq!(ssid, b"Attic");
    assert_eq!(text(&s, "connection", "type").as_deref(), Some(WIRELESS));
    assert_eq!(text(&s, WIRELESS, "security").as_deref(), Some(SECURITY));
    // Which NetworkManager takes for WPA2 and WPA3 both.
    assert_eq!(text(&s, SECURITY, "key-mgmt").as_deref(), Some("wpa-psk"));
    assert_eq!(text(&s, SECURITY, "psk").as_deref(), Some("hunter22"));
    assert_eq!(calls(&asked), ["add", "keep new 1"]);
    let persist = asked.lock().unwrap().persist.clone();
    assert_eq!(persist.as_deref(), Some("volatile"));
}

#[test]
fn an_open_network_has_no_security_and_a_listed_one_is_not_hidden() {
    let (asked, _server, conn) = network_manager(None, None);
    join_on(&conn, "Attic", "", "", true, &GO).unwrap();
    let s = sent(&asked);
    assert!(is_hidden(&s) && !s.contains_key(SECURITY));
    assert!(!s[WIRELESS].contains_key("security"));
    join_on(&conn, "Attic", "", "", false, &GO).unwrap();
    assert!(!is_hidden(&sent(&asked)));
}

#[test]
fn a_join_that_fails_leaves_nothing_saved_and_says_why() {
    for (reason, words) in [
        (REASON_NO_SECRETS, "Wrong password"),
        (53, "The network did not answer"),
    ] {
        let (asked, _server, conn) = network_manager(Some(reason), None);
        let e = join_on(&conn, "Attic", "hunter22", "WPA2", true, &GO).unwrap_err();
        assert_eq!(e, words);
        assert_eq!(calls(&asked), ["add", "delete new"]);
    }
}

#[test]
fn a_password_too_short_is_said_before_anything_is_asked() {
    let (asked, _server, conn) = network_manager(None, None);
    let e = join_on(&conn, "Attic", "hunter2", "WPA2", true, &GO).unwrap_err();
    assert_eq!(e, "The password has at least 8 characters");
    assert!(calls(&asked).is_empty());
}

/// A saved network with a password and choices of its own.
fn attic() -> Settings {
    let mut s = new_connection("Attic", "right-one", "WPA2", false).unwrap();
    let c = s.get_mut("connection").unwrap();
    for (key, v) in [
        ("uuid", Value::from("0f5c")),
        ("timestamp", Value::from(17u64)),
        ("zone", Value::from("home")),
        ("autoconnect", Value::from(false)),
    ] {
        c.insert(key.into(), owned(v).unwrap());
    }
    s
}

#[test]
fn a_saved_password_goes_only_once_the_new_one_works() {
    let (asked, _server, conn) = network_manager(Some(REASON_NO_SECRETS), Some(attic()));
    let e = join_on(&conn, "Attic", "wrong-one", "WPA2", false, &GO).unwrap_err();
    assert_eq!(e, "Wrong password");
    // The saved one is not touched.
    assert_eq!(calls(&asked), ["add", "delete new"]);
    let persist = asked.lock().unwrap().persist.clone();
    assert_eq!(persist.as_deref(), Some("volatile"));

    let (asked, _server, conn) = network_manager(None, Some(attic()));
    join_on(&conn, "Attic", "newer-one", "WPA2", true, &GO).unwrap();
    assert_eq!(calls(&asked), ["add", "keep new 1", "delete saved"]);
    let s = sent(&asked);
    assert!(is_hidden(&s));
    assert_eq!(text(&s, SECURITY, "psk").as_deref(), Some("newer-one"));
    // Its choices come along; what tells two connections apart does not.
    let c = &s["connection"];
    assert_eq!(text(&s, "connection", "zone").as_deref(), Some("home"));
    assert_eq!(c["autoconnect"].downcast_ref::<bool>(), Ok(false));
    assert!(!c.contains_key("uuid") && !c.contains_key("timestamp"));
}

#[test]
fn a_saved_password_outlives_a_join_given_up() {
    let (asked, _server, conn) = network_manager(None, Some(attic()));
    let given_up = AtomicBool::new(true);
    assert!(join_on(&conn, "Attic", "wrong-one", "WPA2", false, &given_up).is_err());
    assert!(calls(&asked).is_empty());
}

#[test]
fn a_saved_network_is_joined_as_it_is_without_a_new_password() {
    let activate = format!("activate {SAVED}");
    let (asked, _server, conn) = network_manager(None, Some(attic()));
    join_on(&conn, "Attic", "", "", false, &GO).unwrap();
    assert_eq!(calls(&asked), [activate.as_str()]);

    // It no longer broadcasts its name.
    let (asked, _server, conn) = network_manager(None, Some(attic()));
    join_on(&conn, "Attic", "", "", true, &GO).unwrap();
    assert!(is_hidden(&sent(&asked)));
    assert_eq!(calls(&asked), ["update saved", &activate]);
}

#[test]
fn a_wpa3_join_carries_its_key() {
    let of = |security, password| security_block(security, password).unwrap().unwrap();
    let is = |s: &HashMap<String, OwnedValue>, key: &str, v: &str| {
        assert_eq!(dbus::as_string(&s[key]).as_deref(), Some(v));
    };
    let s = of("WPA3", "short");
    is(&s, "key-mgmt", "sae");
    is(&s, "psk", "short");
    let s = of("WEP", "abcde");
    is(&s, "key-mgmt", "none");
    is(&s, "wep-key0", "abcde");
    is(&of("OWE", ""), "key-mgmt", "owe");
}

fn company() -> Company {
    Company {
        ssid: "Campus".into(),
        user: "ada@example.org".into(),
        password: "sesame-41".into(),
        server: "wifi.example.org".into(),
        ..Default::default()
    }
}

#[test]
fn a_company_network_is_never_saved_with_one_password_for_all() {
    let (asked, _server, conn) = network_manager(None, None);
    assert!(join_on(&conn, "Campus", "sesame-41", "WPA2 802.1X", false, &GO).is_err());
    assert!(join_on(&conn, "Campus", "", "WPA2 802.1X", false, &GO).is_err());
    assert!(calls(&asked).is_empty());

    // Nor when an access point with its name asks for a password only.
    let saved = company().connection("ada", None).ok();
    let (asked, _server, conn) = network_manager(None, saved);
    assert!(join_on(&conn, "Campus", "sesame-41", "WPA2", false, &GO).is_err());
    assert!(calls(&asked).is_empty());
    // The saved one is joined as it is.
    join_on(&conn, "Campus", "", "WPA2 802.1X", false, &GO).unwrap();
    assert_eq!(calls(&asked), [format!("activate {SAVED}")]);
}

#[test]
fn a_sign_in_without_a_check_is_refused_before_anything_is_sent() {
    let (asked, _server, conn) = network_manager(None, None);
    let mut c = company();
    c.server.clear();
    assert!(sign_in_on(&conn, &c, "ada", &GO).is_err());
    c = company();
    c.authority = crate::network::company::Authority::File;
    assert!(sign_in_on(&conn, &c, "ada", &GO).is_err());
    assert!(calls(&asked).is_empty());
    sign_in_on(&conn, &company(), "ada", &GO).unwrap();
    assert_eq!(calls(&asked), ["add", "keep new 1"]);
    let s = sent(&asked);
    assert_eq!(text(&s, SECURITY, "key-mgmt").as_deref(), Some("wpa-eap"));
}

#[test]
fn a_saved_sign_in_is_replaced_only_by_one_that_works() {
    let saved = || company().connection("ada", None).ok();
    let (asked, _server, conn) = network_manager(Some(53), saved());
    assert!(sign_in_on(&conn, &company(), "ada", &GO).is_err());
    assert_eq!(calls(&asked), ["add", "delete new"]);
    let (asked, _server, conn) = network_manager(None, saved());
    sign_in_on(&conn, &company(), "ada", &GO).unwrap();
    assert_eq!(calls(&asked), ["add", "keep new 1", "delete saved"]);
}

#[test]
fn a_sign_in_replaces_every_one_of_its_own_and_no_other() {
    let mine = || company().connection("ada", None).ok().unwrap();
    let for_all = || {
        let c = Company {
            everybody: true,
            ..company()
        };
        c.connection("ada", None).ok().unwrap()
    };
    let deleted = |saved: Vec<Settings>| {
        let (asked, _server, conn) = network_manager(None, saved);
        sign_in_on(&conn, &company(), "ada", &GO).unwrap();
        let calls = calls(&asked).into_iter();
        calls
            .filter(|c| c.starts_with("delete"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        deleted(vec![mine(), mine()]),
        ["delete saved", "delete other"]
    );
    assert_eq!(deleted(vec![for_all(), mine()]), ["delete other"]);
    let home = new_connection("Campus", "hunter22", "WPA2", false).unwrap();
    assert_eq!(deleted(vec![home, mine()]), ["delete other"]);
}

#[test]
fn a_password_is_not_put_beside_a_sign_in_whichever_was_saved_first() {
    let home = new_connection("Campus", "hunter22", "WPA2", false).unwrap();
    let own = company().connection("ada", None).ok().unwrap();
    let (asked, _server, conn) = network_manager(None, [home, own]);
    assert!(join_on(&conn, "Campus", "sesame-41", "WPA2", false, &GO).is_err());
    assert!(calls(&asked).is_empty());
}

#[test]
fn a_join_given_up_is_neither_begun_nor_kept() {
    let given_up = AtomicBool::new(true);
    let saved = company().connection("ada", None).ok();
    let (asked, _server, conn) = network_manager(None, saved);
    assert!(sign_in_on(&conn, &company(), "ada", &given_up).is_err());
    assert!(calls(&asked).is_empty());

    let (asked, _server, conn) = network_manager(None, None);
    asked.lock().unwrap().hangs = true;
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while calls(&asked).is_empty() {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Relaxed);
        });
        assert!(join_on(&conn, "Attic", "hunter22", "WPA2", true, &stop).is_err());
    });
    assert_eq!(calls(&asked), ["add", "deactivate", "delete new"]);
}
