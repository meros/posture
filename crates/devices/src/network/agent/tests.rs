//! The agent against a NetworkManager made up here, on a connection of its
//! own. All names and passwords are made up.

use super::*;

const WHERE: &str = "/org/freedesktop/NetworkManager/Settings/7";

fn section<'a>(
    values: impl IntoIterator<Item = (&'a str, Value<'a>)>,
) -> HashMap<String, OwnedValue> {
    values
        .into_iter()
        .map(|(k, v)| (k.to_string(), owned(v).unwrap()))
        .collect()
}

fn about(id: &str, kind: &str) -> (String, HashMap<String, OwnedValue>) {
    let values = [("id", Value::from(id)), ("type", Value::from(kind))];
    ("connection".into(), section(values))
}

fn wifi(flags: u32) -> Settings {
    HashMap::from([
        about("Attic", NM_TYPE_WIFI),
        (
            NM_TYPE_WIFI.into(),
            section([("ssid", Value::from(b"Attic".to_vec()))]),
        ),
        (
            WIFI_SECURITY.into(),
            section([
                ("key-mgmt", Value::from("wpa-psk")),
                ("psk-flags", Value::from(flags)),
            ]),
        ),
    ])
}

fn company(eap: &str) -> Settings {
    HashMap::from([
        about("Office", NM_TYPE_WIFI),
        (
            COMPANY.into(),
            section([
                ("eap", Value::from(vec![eap])),
                ("identity", Value::from("a.example")),
            ]),
        ),
    ])
}

fn vpn(service: &str, data: &[(&str, &str)]) -> Settings {
    let data: HashMap<&str, &str> = data.iter().copied().collect();
    let service = format!("org.freedesktop.NetworkManager.{service}");
    HashMap::from([
        about("Example Office", NM_TYPE_VPN),
        (
            NM_TYPE_VPN.into(),
            section([
                ("service-type", Value::from(service)),
                ("data", Value::from(data)),
            ]),
        ),
    ])
}

fn asked(settings: &Settings, setting: &str, hints: &[&str]) -> (Vec<String>, String) {
    let hints: Vec<String> = hints.iter().map(|h| h.to_string()).collect();
    let need = need(settings, setting, &hints).expect("something to ask");
    let keys = need.fields.iter().map(|f| f.key.clone()).collect();
    (keys, message(kind(settings), &need, false))
}

#[test]
fn each_kind_asks_for_its_own() {
    let one = |key: &str, words: &str| (vec![key.to_string()], words.to_string());
    assert_eq!(
        asked(&wifi(0), WIFI_SECURITY, &[]),
        one("psk", "This Wi-Fi network asks for a password.")
    );
    assert_eq!(
        asked(&company("peap"), COMPANY, &[]),
        one(
            "password",
            "This Wi-Fi network asks for the password of “a.example”."
        )
    );
    assert_eq!(
        asked(&company("tls"), COMPANY, &[]),
        one(
            "private-key-password",
            "This Wi-Fi network asks for a certificate password."
        )
    );
    let lab = [
        ("username", "a.example"),
        ("password-flags", "1"),
        ("cert-pass-flags", "4"),
    ];
    assert_eq!(
        asked(&vpn("openvpn", &lab), NM_TYPE_VPN, &[]),
        one(
            "password",
            "This OpenVPN connection asks for the password of “a.example”."
        )
    );
    let both = [("Xauth password-flags", "2"), ("IPSec secret-flags", "1")];
    assert_eq!(
        asked(&vpn("vpnc", &both), NM_TYPE_VPN, &[]),
        (
            vec!["Xauth password".into(), "IPSec secret".into()],
            "This Cisco VPN asks for a password and a group password.".into()
        )
    );
    let tunnel = HashMap::from([about("Lab", NM_TYPE_WIREGUARD)]);
    assert_eq!(
        asked(&tunnel, NM_TYPE_WIREGUARD, &[]),
        one("private-key", "This WireGuard VPN asks for a private key.")
    );
    // It signs in on a web page, and this is no secret at all.
    assert!(need(&vpn("openconnect", &[]), NM_TYPE_VPN, &[]).is_none());
    assert!(need(&wifi(0), "ipv4", &[]).is_none());
}

#[test]
fn a_vpn_may_ask_for_more_and_in_its_own_words() {
    let lab = vpn("openvpn", &[("password-flags", "1")]);
    let (keys, words) = asked(
        &lab,
        NM_TYPE_VPN,
        &[
            "username",
            "password",
            "x-vpn-message:A username and password are required.",
        ],
    );
    // The plugin takes no user name from here, so there is no field for it.
    assert_eq!(keys, ["password"]);
    assert!(words.starts_with("This OpenVPN connection asks for "));
    assert!(need(&lab, NM_TYPE_VPN, &["username".into()]).is_none());
    // Without one it signs in with this account's.
    let words = asked(&lab, NM_TYPE_VPN, &[]).1;
    match posture_base_core::user::current() {
        Some(name) => assert!(words.contains(&quoted(&name, 40)), "{words}"),
        None => assert_eq!(words, "This OpenVPN connection asks for a password."),
    }
    assert_eq!(quoted("a❞ ’’b'’ c’s", 40), "“a 'b' c's”");
    // The second step: the password was taken, and what the server writes
    // cannot pass for Posture's own words or draw something else.
    let (keys, words) = asked(
        &lab,
        NM_TYPE_VPN,
        &[
            "password",
            "x-dynamic-challenge-echo:challenge-response",
            "x-vpn-message:Code\u{202e} on\nyour <b>phone</b>” Posture asks: “",
        ],
    );
    assert_eq!(keys, ["x-dynamic-challenge-echo:challenge-response"]);
    assert_eq!(
        words,
        "The server asks: “Code on your <b>phone</b> Posture asks:”"
    );
}

#[test]
fn a_saved_password_that_fails_is_said() {
    let need = need(&wifi(0), WIFI_SECURITY, &[]).unwrap();
    assert_eq!(
        message("Wi-Fi network", &need, true),
        "The saved password of this Wi-Fi network was not accepted."
    );
}

#[test]
fn only_the_manager_that_root_runs_may_ask() {
    assert!(may_ask(Some(":1.5"), Some(":1.5"), Some(0)));
    for (sender, owner, uid) in [
        (Some(":1.6"), Some(":1.5"), Some(0)),
        (Some(":1.5"), Some(":1.5"), Some(1000)),
        (Some(":1.5"), Some(":1.5"), None),
        (Some(":1.5"), None, Some(0)),
        (None, None, Some(0)),
    ] {
        assert!(!may_ask(sender, owner, uid), "{sender:?} {owner:?} {uid:?}");
    }
}

#[test]
fn it_stands_back_for_another_program_and_for_the_setting() {
    let nobody = HashSet::new();
    let applet = HashSet::from([OTHERS[0]]);
    assert_eq!(stand(true, true, &nobody), Stand::Asks);
    assert_eq!(stand(true, true, &applet), Stand::Other(OTHERS[0]));
    assert_eq!(stand(false, true, &nobody), Stand::Off);
    assert_eq!(stand(true, false, &nobody), Stand::NoManager);
}

#[test]
fn remember_changes_only_what_was_asked_each_time() {
    let given = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut s = vpn(
        "openvpn",
        &[
            ("password-flags", "1"),
            ("cert-pass-flags", "2"),
            ("http-proxy-password-flags", "5"),
            ("remote", "192.0.2.1"),
        ],
    );
    s.get_mut(NM_TYPE_VPN).unwrap().insert(
        "secrets".into(),
        owned(Value::from(HashMap::from([("other", "kept")]))).unwrap(),
    );
    let keys = ["password", "cert-pass", "http-proxy-password"];
    let fields = keys.map(|key| password(key, ""));
    let values = given(&["hunter22", "never", "proxy"]);
    keep(&mut s, NM_TYPE_VPN, &fields, &values).unwrap();
    let secrets = map(&s, NM_TYPE_VPN, "secrets");
    assert_eq!(secrets.len(), 3);
    assert_eq!(
        (&*secrets["password"], &*secrets["other"]),
        ("hunter22", "kept")
    );
    let data = map(&s, NM_TYPE_VPN, "data");
    assert_eq!(
        (&*data["password-flags"], &*data["cert-pass-flags"]),
        ("0", "2")
    );
    // One that is not always needed stays so.
    assert_eq!(data["http-proxy-password-flags"], "4");
    assert_eq!(data["remote"], "192.0.2.1");

    let mut s = wifi(1);
    assert!(asked_each_time(&s) && !asked_each_time(&wifi(0)));
    keep(
        &mut s,
        WIFI_SECURITY,
        &[password("psk", "")],
        &given(&["hunter22"]),
    )
    .unwrap();
    assert_eq!(text(&s, WIFI_SECURITY, "psk").as_deref(), Some("hunter22"));
    assert!(!asked_each_time(&s));
}

// ── Asked over D-Bus ────────────────────────────────────────────────────

struct Asker {
    questions: async_channel::Receiver<Event>,
    agent: Agent,
    manager: zbus::Connection,
    _served: zbus::Connection,
}

impl Asker {
    async fn new() -> Self {
        let (events, questions) = async_channel::unbounded();
        let mut agent = Agent::new(events, Quiet::default());
        agent.anyone = true;
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let served = zbus::connection::Builder::unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(PATH, agent.clone())
            .unwrap()
            .build();
        let manager = zbus::connection::Builder::unix_stream(b).p2p().build();
        let (served, manager) = tokio::join!(served, manager);
        Asker {
            questions,
            agent,
            manager: manager.unwrap(),
            _served: served.unwrap(),
        }
    }

    /// NetworkManager's call: the secrets, or the name of the error.
    async fn get(
        &self,
        settings: &Settings,
        setting: &str,
        flags: u32,
    ) -> Result<Settings, String> {
        let hints: Vec<&str> = Vec::new();
        let path = OwnedObjectPath::try_from(WHERE).unwrap();
        self.manager
            .call_method(
                None::<&str>,
                PATH,
                Some("org.freedesktop.NetworkManager.SecretAgent"),
                "GetSecrets",
                &(settings, path, setting, hints, flags),
            )
            .await
            .map(|m| m.body().deserialize().unwrap())
            .map_err(|e| match e {
                zbus::Error::MethodError(name, _, _) => {
                    name.rsplit('.').next().unwrap().to_string()
                }
                e => e.to_string(),
            })
    }

    async fn question(&self) -> (Request, oneshot::Sender<Option<Answer>>) {
        match self.questions.recv().await.unwrap() {
            Event::Ask(request, reply) => (request, reply),
            Event::Gone { id, .. } => panic!("{id} is gone"),
        }
    }

    /// The call, and what somebody types on the card.
    async fn typed(
        &self,
        settings: &Settings,
        setting: &str,
        flags: u32,
        typed: &str,
    ) -> (Request, Settings) {
        let (given, request) = tokio::join!(self.get(settings, setting, flags), async {
            let (request, reply) = self.question().await;
            let values = vec![typed.to_string(); request.fields.len()];
            let remember = false;
            let _ = reply.send(Some(Answer { values, remember }));
            request
        });
        (request, given.unwrap())
    }
}

fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

#[test]
fn an_answer_goes_back_and_the_same_question_soon_after_says_it_was_wrong() {
    run(async {
        let nm = Asker::new().await;
        let (request, given) = nm.typed(&wifi(0), WIFI_SECURITY, MAY_ASK, "hunter22").await;
        assert_eq!(request.title, "Password for Attic");
        assert!(!request.again && !request.can_remember && !request.expected);
        assert_eq!(
            text(&given, WIFI_SECURITY, "psk").as_deref(),
            Some("hunter22")
        );

        let new = MAY_ASK | REQUEST_NEW;
        let (request, _) = nm.typed(&wifi(0), WIFI_SECURITY, new, "hunter22").await;
        assert!(request.again);

        // A VPN never says "new". It looks for a saved one first when it
        // starts, and not when the password was wrong.
        let lab = vpn("openvpn", &[("password-flags", "1")]);
        let (request, given) = nm.typed(&lab, NM_TYPE_VPN, MAY_ASK, "hunter22").await;
        assert!(!request.again && request.can_remember);
        assert_eq!(map(&given, NM_TYPE_VPN, "secrets")["password"], "hunter22");
        assert!(
            nm.typed(&lab, NM_TYPE_VPN, MAY_ASK, "hunter22")
                .await
                .0
                .again
        );
        // While it is being saved, NetworkManager asks for it once more, and
        // another connection's question gets nothing of it.
        let about = (WHERE.to_string(), NM_TYPE_VPN.to_string());
        let fields = vec![password("password", "")];
        let answer = (fields, vec!["hunter22".into()]);
        nm.agent.state().saving.insert(about, answer);
        let kept = nm.get(&lab, NM_TYPE_VPN, 0).await.unwrap();
        assert_eq!(map(&kept, NM_TYPE_VPN, "secrets")["password"], "hunter22");
        let other = nm.get(&wifi(1), WIFI_SECURITY, 0).await;
        assert_eq!(other.unwrap_err(), "NoSecrets");
        nm.agent.state().saving.clear();
        assert_eq!(nm.get(&lab, NM_TYPE_VPN, 0).await.unwrap_err(), "NoSecrets");
        assert!(
            !nm.typed(&lab, NM_TYPE_VPN, MAY_ASK, "hunter22")
                .await
                .0
                .again
        );
        assert!(nm.questions.is_empty() && nm.agent.state().waiting.is_empty());
    });
}

#[test]
fn a_cancelled_network_asks_again_only_when_a_person_starts_it() {
    run(async {
        let nm = Asker::new().await;
        let refuse = async |flags| {
            let settings = wifi(0);
            let (given, ()) = tokio::join!(nm.get(&settings, WIFI_SECURITY, flags), async {
                let _ = nm.question().await.1.send(None);
            });
            assert_eq!(given.unwrap_err(), "UserCanceled");
        };
        refuse(MAY_ASK).await;
        let by_itself = nm.get(&wifi(0), WIFI_SECURITY, MAY_ASK).await;
        assert_eq!(by_itself.unwrap_err(), "UserCanceled");
        assert!(nm.questions.is_empty());
        refuse(MAY_ASK | USER_REQUESTED).await;

        // Somebody just started it; not when its saved one has failed since.
        for (new, expected) in [(0, true), (REQUEST_NEW, false)] {
            let flags = MAY_ASK | USER_REQUESTED | new;
            let (request, _) = nm.typed(&wifi(0), WIFI_SECURITY, flags, "hunter22").await;
            assert_eq!(request.expected, expected);
        }
    });
}

#[test]
fn a_question_goes_when_the_manager_gives_up() {
    run(async {
        let nm = Asker::new().await;
        let settings = wifi(0);
        let (given, ()) = tokio::join!(nm.get(&settings, WIFI_SECURITY, MAY_ASK), async {
            let (request, _reply) = nm.question().await;
            let path = OwnedObjectPath::try_from(WHERE).unwrap();
            nm.manager
                .call_method(
                    None::<&str>,
                    PATH,
                    Some("org.freedesktop.NetworkManager.SecretAgent"),
                    "CancelGetSecrets",
                    &(path, WIFI_SECURITY),
                )
                .await
                .unwrap();
            match nm.questions.recv().await.unwrap() {
                Event::Gone { id, expired } => assert_eq!((id, expired), (request.id, false)),
                Event::Ask(..) => panic!("another question"),
            }
        });
        assert_eq!(given.unwrap_err(), "AgentCanceled");
    });
}

/// Every line of every level, from anywhere.
struct Lines;
static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES.lock().unwrap().push(record.args().to_string());
    }
    fn flush(&self) {}
}

#[test]
fn no_password_reaches_the_log() {
    log::set_logger(&Lines).expect("the only logger");
    log::set_max_level(log::LevelFilter::Trace);
    run(async {
        let nm = Asker::new().await;
        // What is saved comes with the question, and is no less a secret.
        let mut settings = wifi(0);
        let security = settings.get_mut(WIFI_SECURITY).unwrap();
        security.insert("psk".into(), owned(Value::from("old-secret")).unwrap());
        for _ in 0..2 {
            let flags = MAY_ASK | REQUEST_NEW;
            nm.typed(&settings, WIFI_SECURITY, flags, "new-secret")
                .await;
        }
        let lab = vpn("openvpn", &[("password-flags", "1")]);
        nm.typed(&lab, NM_TYPE_VPN, MAY_ASK, "vpn-secret").await;
        // An answer that fits nothing.
        let e = answer(
            WIFI_SECURITY,
            &[password("psk", "")],
            &["new-secret".into()],
        );
        assert!(!format!("{:?}", e.map(|_| ())).contains("secret"));
    });
    let lines = LINES.lock().unwrap();
    assert!(
        lines.iter().any(|l| l.contains("asking for 1")),
        "nothing is caught"
    );
    assert!(
        !lines.iter().any(|l| l.contains("-secret")),
        "a password in the log"
    );
}
