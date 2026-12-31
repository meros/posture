//! NetworkManager's secret agent: it asks us when a network or a VPN needs a
//! password that is not saved, or that was not taken.
//!
//! [`start`] keeps us registered, and puts each question on a channel for a
//! card (`posture polkit-agent`). [`OwnJoin`] is the other half: the panel's
//! forms say themselves that a password is wrong, so for their joins they
//! answer "nobody" and there is no card.
//!
//! A password is never logged, and is kept only from the card to
//! NetworkManager; with "Remember", until the connection is up.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::sync::{Notify, oneshot, watch};
use zbus::blocking;
use zbus::fdo::DBusProxy;
use zbus::message::Header;
use zbus::names::BusName;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::snapshot::{Settings, owned, settings_of, ssid_of, update};
use super::vpn::{kind_of, text};
use super::vpn_file::clean;
use super::{NM_TYPE_ETHERNET, NM_TYPE_VPN, NM_TYPE_WIFI, NM_TYPE_WIREGUARD, nm};

const PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";
const MANAGER_PATH: &str = "/org/freedesktop/NetworkManager/AgentManager";
const MANAGER_IFACE: &str = "org.freedesktop.NetworkManager.AgentManager";
const IDENTIFIER: &str = "dev.posture.passwords";
const OWN_IDENTIFIER: &str = "dev.posture.join";
/// `NM_SECRET_AGENT_CAPABILITY_VPN_HINTS`.
const VPN_HINTS: u32 = 0x1;

/// `NM_SECRET_AGENT_GET_SECRETS_FLAG_...`.
const MAY_ASK: u32 = 0x1;
const REQUEST_NEW: u32 = 0x2;
const USER_REQUESTED: u32 = 0x4;
/// `NM_SETTING_SECRET_FLAG_AGENT_OWNED` and `..._NOT_SAVED`.
const AGENT_OWNED: u32 = 0x1;
const NOT_SAVED: u32 = 0x2;

/// NetworkManager waits two minutes for an answer, and does not say when they
/// are over.
const WAITS: Duration = Duration::from_secs(125);
/// How long after an answer the same question means that it was wrong.
const SOON: Duration = Duration::from_secs(120);
/// How long "Remember" waits for the connection to be up.
const COMES_UP: Duration = Duration::from_secs(300);

/// Programs that ask for these passwords, by their names on the session bus.
const OTHERS: [&str; 4] = [
    "org.freedesktop.network-manager-applet",
    "org.gnome.Shell",
    "org.kde.plasmanetworkmanagement",
    "org.Cinnamon",
];

const WIFI_SECURITY: &str = "802-11-wireless-security";
const COMPANY: &str = "802-1x";

// ── The question ────────────────────────────────────────────────────────

#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    /// NetworkManager's name for it.
    pub key: String,
    pub label: String,
    pub secret: bool,
    /// The fewest characters it can have.
    pub least: usize,
}

/// What to ask, in the words of the card.
#[derive(Clone)]
pub struct Request {
    pub id: u64,
    pub title: String,
    pub message: String,
    pub fields: Vec<Field>,
    /// The last answer was not right.
    pub again: bool,
    /// The connection asks each time, and could remember instead.
    pub can_remember: bool,
    /// It is not for one user only: what it remembers works for all.
    pub everyone: bool,
    /// A person started the connection just now, so the card is expected.
    pub expected: bool,
}

pub struct Answer {
    /// One for each field.
    pub values: Vec<String>,
    pub remember: bool,
}

pub enum Event {
    /// `None` is Cancel.
    Ask(Request, oneshot::Sender<Option<Answer>>),
    /// NetworkManager does not wait for it any more: it ended the connection,
    /// or the time was over (`expired`).
    Gone { id: u64, expired: bool },
}

/// What NetworkManager needs for `setting`; `None` for what a password does
/// not help.
struct Need {
    fields: Vec<Field>,
    /// Who the password is of.
    who: Option<String>,
    /// What the server itself asks, in its own words.
    says: Option<String>,
}

fn password(key: &str, label: &str) -> Field {
    Field {
        key: key.into(),
        label: label.into(),
        secret: true,
        least: 1,
    }
}

/// The text map in a VPN's `data` or `secrets`.
fn map(settings: &Settings, section: &str, key: &str) -> HashMap<String, String> {
    settings
        .get(section)
        .and_then(|s| s.get(key))
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::try_from(v).ok())
        .unwrap_or_default()
}

fn flags_key(key: &str) -> String {
    if key.starts_with("wep-key") {
        "wep-key-flags".into()
    } else {
        format!("{key}-flags")
    }
}

/// Who keeps the secret `key`: 0 for NetworkManager.
fn flags(settings: &Settings, setting: &str, key: &str) -> u32 {
    if setting == NM_TYPE_VPN {
        let data = map(settings, NM_TYPE_VPN, "data");
        return data
            .get(&flags_key(key))
            .and_then(|f| f.parse().ok())
            .unwrap_or(0);
    }
    settings
        .get(setting)
        .and_then(|s| s.get(&flags_key(key)))
        .and_then(|v| v.downcast_ref::<u32>().ok())
        .unwrap_or(0)
}

/// Whether an agent has it, so that it can be remembered. Not one that is
/// never saved, such as a code.
fn by_agent(flags: u32) -> bool {
    flags & (AGENT_OWNED | NOT_SAVED) == AGENT_OWNED
}

/// Whether a Wi-Fi network's password is not saved with it.
pub(super) fn asked_each_time(settings: &Settings) -> bool {
    [WIFI_SECURITY, COMPANY].iter().any(|setting| {
        settings.get(*setting).is_some_and(|s| {
            s.iter().any(|(key, v)| {
                key.ends_with("-flags")
                    && v.downcast_ref::<u32>()
                        .is_ok_and(|f| f & (AGENT_OWNED | NOT_SAVED) != 0)
            })
        })
    })
}

fn company_need(settings: &Settings, hints: &[String]) -> Option<Need> {
    let known = [
        ("password", "Password"),
        ("private-key-password", "Certificate password"),
        ("phase2-private-key-password", "Certificate password"),
        ("pin", "PIN"),
    ];
    let mut fields: Vec<Field> = known
        .iter()
        .filter(|(key, _)| hints.iter().any(|h| h == key))
        .map(|(key, label)| password(key, label))
        .collect();
    if fields.is_empty() {
        let eap = settings.get(COMPANY)?.get("eap")?.try_clone().ok()?;
        let eap = Vec::<String>::try_from(eap).ok()?;
        fields.push(match eap.first()?.as_str() {
            "tls" => password("private-key-password", "Certificate password"),
            _ => password("password", "Password"),
        });
    }
    Some(Need {
        fields,
        who: text(settings, COMPANY, "identity"),
        says: None,
    })
}

fn wifi_need(settings: &Settings) -> Option<Need> {
    let security = settings.get(WIFI_SECURITY)?;
    let field = match text(settings, WIFI_SECURITY, "key-mgmt")?.as_str() {
        "wpa-psk" => Field {
            least: 8,
            ..password("psk", "Password")
        },
        "sae" => password("psk", "Password"),
        "none" => {
            let index = security
                .get("wep-tx-keyidx")
                .and_then(|v| v.downcast_ref::<u32>().ok())
                .unwrap_or(0);
            password(&format!("wep-key{}", index.min(3)), "Password")
        }
        "ieee8021x" => password("leap-password", "Password"),
        _ => return None,
    };
    Some(Need {
        fields: vec![field],
        who: text(settings, WIFI_SECURITY, "leap-username"),
        says: None,
    })
}

/// How the second step of a VPN's sign-in begins.
const CHALLENGE: &str = "x-dynamic-challenge:";
const CHALLENGE_SHOWN: &str = "x-dynamic-challenge-echo:";

fn is_challenge(field: &Field) -> bool {
    field.key.starts_with(CHALLENGE) || field.key.starts_with(CHALLENGE_SHOWN)
}

/// The secrets each kind of VPN may have.
fn vpn_secrets(service: &str) -> &'static [(&'static str, &'static str)] {
    match service.rsplit('.').next().unwrap_or_default() {
        "openvpn" => &[
            ("password", "Password"),
            ("cert-pass", "Certificate password"),
            ("http-proxy-password", "Proxy password"),
        ],
        "vpnc" => &[
            ("Xauth password", "Password"),
            ("IPSec secret", "Group password"),
        ],
        "openswan" | "libreswan" | "strongswan" => &[
            ("xauthpassword", "Password"),
            ("pskvalue", "Group password"),
        ],
        // It signs in on a web page.
        "openconnect" => &[],
        _ => &[("password", "Password")],
    }
}

fn vpn_need(settings: &Settings, hints: &[String]) -> Option<Need> {
    const MESSAGE: &str = "x-vpn-message:";
    let service = text(settings, NM_TYPE_VPN, "service-type")?;
    let known = vpn_secrets(&service);
    if known.is_empty() {
        return None;
    }
    let data = map(settings, NM_TYPE_VPN, "data");
    let user = ["username", "user", "Xauth username"]
        .iter()
        .find_map(|k| data.get(*k))
        .cloned()
        // OpenVPN signs in with this account's name when it has none.
        .or_else(|| {
            service
                .ends_with(".openvpn")
                .then(posture_base_core::user::current)
                .flatten()
        });
    let mut says = None;
    let mut no_name = false;
    let mut fields: Vec<Field> = Vec::new();
    for hint in hints {
        let field = if let Some(message) = hint.strip_prefix(MESSAGE) {
            says = Some(message.to_string());
            continue;
        } else if hint.starts_with(CHALLENGE) || hint.starts_with(CHALLENGE_SHOWN) {
            Field {
                secret: hint.starts_with(CHALLENGE),
                ..password(hint, "Answer")
            }
        } else if let Some((key, label)) = known.iter().find(|(key, _)| key == hint) {
            password(key, label)
        } else if hint.ends_with("username") {
            // The plugins read it from the connection, and from nowhere else.
            no_name = true;
            continue;
        } else {
            password(hint, &clean(hint, 40))
        };
        if fields.iter().all(|f| f.key != field.key) {
            fields.push(field);
        }
    }
    if fields.iter().any(is_challenge) {
        // The password was taken; this is the second step.
        fields.retain(is_challenge);
    } else {
        // The plugin's own "A password is required".
        says = says.filter(|s| !s.contains(" required"));
    }
    if fields.is_empty() && no_name {
        return None;
    }
    if fields.is_empty() {
        let each_time = |key: &str| flags(settings, NM_TYPE_VPN, key) & (AGENT_OWNED | NOT_SAVED);
        fields = known
            .iter()
            .filter(|(key, _)| each_time(key) != 0)
            .map(|(key, label)| password(key, label))
            .collect();
    }
    if fields.is_empty() {
        let (key, label) = known[0];
        fields.push(password(key, label));
    }
    Some(Need {
        who: user.filter(|_| fields.iter().any(|f| f.label == "Password")),
        fields,
        says,
    })
}

fn need(settings: &Settings, setting: &str, hints: &[String]) -> Option<Need> {
    let one = |key: &str, label: &str, who: Option<String>| {
        Some(Need {
            fields: vec![password(key, label)],
            who,
            says: None,
        })
    };
    match setting {
        WIFI_SECURITY => wifi_need(settings),
        COMPANY => company_need(settings, hints),
        NM_TYPE_VPN => vpn_need(settings, hints),
        NM_TYPE_WIREGUARD if hints.iter().all(|h| !h.starts_with("peers.")) => {
            one("private-key", "Private key", None)
        }
        "pppoe" => one("password", "Password", text(settings, setting, "username")),
        "gsm" if hints.iter().any(|h| h == "pin") => one("pin", "PIN", None),
        "gsm" | "cdma" => one("password", "Password", text(settings, setting, "username")),
        _ => None,
    }
}

/// The kind of a connection, as in "This … asks for a password".
fn kind(settings: &Settings) -> &'static str {
    match text(settings, "connection", "type").as_deref() {
        Some(NM_TYPE_WIFI) => "Wi-Fi network",
        Some(NM_TYPE_ETHERNET) => "wired network",
        Some("gsm" | "cdma") => "mobile connection",
        _ => match kind_of(settings) {
            Some("WireGuard") => "WireGuard VPN",
            Some("OpenVPN") => "OpenVPN connection",
            Some("Cisco") => "Cisco VPN",
            Some(_) => "VPN",
            None => "connection",
        },
    }
}

/// Somebody else's words, marked as theirs: nothing in them ends the quote.
fn quoted(words: &str, most: usize) -> String {
    let mut plain = String::new();
    for c in words.chars() {
        match c {
            '"' | '“' | '”' | '„' | '‟' | '«' | '»' | '‹' | '›' | '″' | '‴' | '〝' | '〞'
            | '〟' | '＂' | '❝' | '❞' | '❠' | 'ʺ' | 'ˮ' | '״' => {}
            // Two of these look like one of those.
            '\'' | '‘' | '’' | '‚' | '‛' | '′' | 'ʹ' | 'ʼ' | '❛' | '❜' | '`' | '´' => {
                if !plain.ends_with('\'') {
                    plain.push('\'');
                }
            }
            c => plain.push(c),
        }
    }
    let words = plain;
    let words: Vec<&str> = words.split_whitespace().collect();
    format!("“{}”", clean(&words.join(" "), most))
}

fn message(kind: &str, need: &Need, stale: bool) -> String {
    if let Some(says) = &need.says {
        // What a server says is not Posture's to say.
        return format!("The server asks: {}", quoted(says, 160));
    }
    if stale {
        return format!("The saved password of this {kind} was not accepted.");
    }
    let labels: Vec<String> = need
        .fields
        .iter()
        .map(|f| match f.label.as_str() {
            "PIN" => "PIN".to_string(),
            label => label.to_lowercase(),
        })
        .collect();
    match (&labels[..], &need.who) {
        ([label], Some(who)) if label == "password" => {
            format!("This {kind} asks for the password of {}.", quoted(who, 40))
        }
        ([label], _) => format!("This {kind} asks for a {label}."),
        ([most @ .., last], _) => {
            format!("This {kind} asks for a {} and a {last}.", most.join(", a "))
        }
        ([], _) => String::new(),
    }
}

/// The answer, as NetworkManager takes it.
fn answer(setting: &str, fields: &[Field], values: &[String]) -> Result<Settings, String> {
    let given = fields.iter().map(|f| f.key.clone()).zip(values.iter());
    let inner = if setting == NM_TYPE_VPN {
        let secrets: HashMap<String, String> = given.map(|(k, v)| (k, v.clone())).collect();
        HashMap::from([("secrets".to_string(), owned(Value::from(secrets))?)])
    } else {
        given
            .map(|(k, v)| Ok((k, owned(Value::from(v.as_str()))?)))
            .collect::<Result<HashMap<_, _>, String>>()?
    };
    Ok(HashMap::from([(setting.to_string(), inner)]))
}

// ── The agent ───────────────────────────────────────────────────────────

/// What NetworkManager is told instead of a password.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.NetworkManager.SecretAgent")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotAuthorized(String),
    /// It asks nobody else.
    UserCanceled(String),
    AgentCanceled(String),
    /// It asks the next agent.
    NoSecrets(String),
}

struct Waiting {
    id: u64,
    path: String,
    setting: String,
    /// Dropped when NetworkManager gives up.
    _gone: oneshot::Sender<()>,
}

struct Given {
    at: Instant,
    clock: u64,
    keys: Vec<String>,
}

/// A connection's path, and the setting the password belongs to.
type About = (String, String);

#[derive(Default)]
struct State {
    next: u64,
    waiting: Vec<Waiting>,
    /// The last answer for each connection and setting.
    given: HashMap<About, Given>,
    /// Connections whose card was cancelled: they ask again only when a
    /// person starts them. NetworkManager would try them by itself each time
    /// an agent registers.
    refused: HashSet<String>,
    /// The same for those whose card nobody answered, until [`Handle::ask_again`].
    unanswered: HashSet<String>,
    /// How many answers wait for "Remember".
    remembering: usize,
    /// The answers that are being saved. NetworkManager asks for it once more
    /// then, because the connection still says that an agent has it.
    saving: HashMap<About, (Vec<Field>, Vec<String>)>,
}

impl State {
    fn is_refused(&self, path: &str) -> bool {
        self.refused.contains(path) || self.unanswered.contains(path)
    }
}

#[derive(Clone)]
struct Agent {
    events: async_channel::Sender<Event>,
    state: Arc<Mutex<State>>,
    /// The tests have no bus that says who calls.
    #[cfg(test)]
    anyone: bool,
}

/// Only the service that owns NetworkManager's name, and that root runs.
fn may_ask(sender: Option<&str>, owner: Option<&str>, uid: Option<u32>) -> bool {
    sender.is_some() && sender == owner && uid == Some(0)
}

impl Agent {
    fn new(events: async_channel::Sender<Event>, quiet: Quiet) -> Self {
        Agent {
            events,
            state: Arc::new(Mutex::new(State {
                refused: quiet.refused.into_iter().collect(),
                unanswered: quiet.unanswered.into_iter().collect(),
                ..State::default()
            })),
            #[cfg(test)]
            anyone: false,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn check(&self, header: &Header<'_>, conn: &zbus::Connection) -> Result<(), Refused> {
        #[cfg(test)]
        if self.anyone {
            return Ok(());
        }
        let sender = header.sender().map(|s| s.as_str());
        let dbus = DBusProxy::new(conn).await?;
        let name = BusName::try_from(nm::SERVICE).map_err(zbus::Error::from)?;
        let owner = dbus.get_name_owner(name).await.ok();
        let uid = match header.sender() {
            Some(sender) => {
                let sender = BusName::from(sender.clone());
                dbus.get_connection_unix_user(sender).await.ok()
            }
            None => None,
        };
        if may_ask(sender, owner.as_ref().map(|o| o.as_str()), uid) {
            return Ok(());
        }
        log::warn!("network passwords: refused somebody who is not NetworkManager");
        Err(Refused::NotAuthorized("Only for NetworkManager".into()))
    }

    /// Take the questions that `which` names off the screen.
    fn drop_waiting(&self, expired: bool, which: impl Fn(&Waiting) -> bool) {
        let gone: Vec<Waiting> = {
            let mut state = self.state();
            let (gone, kept) = std::mem::take(&mut state.waiting)
                .into_iter()
                .partition(|w| which(w));
            state.waiting = kept;
            gone
        };
        for w in gone {
            let _ = self.events.try_send(Event::Gone { id: w.id, expired });
        }
    }
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)] // the interface's
    async fn get_secrets(
        &self,
        connection: Settings,
        connection_path: OwnedObjectPath,
        setting_name: String,
        hints: Vec<String>,
        flags_given: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> Result<Settings, Refused> {
        self.check(&header, conn).await?;
        let path = connection_path.as_str().to_string();
        let about = (path.clone(), setting_name.clone());
        if flags_given & MAY_ASK == 0 {
            let mut state = self.state();
            if let Some((fields, values)) = state.saving.get(&about) {
                return answer(&setting_name, fields, values)
                    .map_err(|_| Refused::NoSecrets("The answer does not fit".into()));
            }
            // "Do you have it already?", which is how a VPN starts anew.
            state.given.remove(&about);
            return Err(Refused::NoSecrets("Nothing is kept here".into()));
        }
        let by_person = flags_given & USER_REQUESTED != 0;
        if by_person {
            let mut state = self.state();
            state.refused.remove(&path);
            state.unanswered.remove(&path);
        } else if self.state().is_refused(&path) {
            return Err(Refused::UserCanceled("Cancelled before".into()));
        }
        let Some(need) = need(&connection, &setting_name, &hints) else {
            log::info!("network passwords: not one for a card ({setting_name})");
            return Err(Refused::NoSecrets("Not one that is asked for here".into()));
        };

        let keys: Vec<String> = need.fields.iter().map(|f| f.key.clone()).collect();
        let kept = |key: &String| flags(&connection, &setting_name, key);
        // A WireGuard VPN's peers do not survive being written back.
        let can_remember = setting_name != NM_TYPE_WIREGUARD
            && need
                .fields
                .iter()
                .any(|f| f.secret && by_agent(kept(&f.key)));
        let everyone = connection
            .get("connection")
            .and_then(|c| c.get("permissions"))
            .and_then(|p| p.try_clone().ok())
            .and_then(|p| Vec::<String>::try_from(p).ok())
            .is_none_or(|p| p.is_empty());
        let saved = keys.iter().all(|k| kept(k) == 0);
        // A second try of the same password is a wrong one. A Wi-Fi network does
        // not always say that it wants a new one, and somebody may only have
        // joined it once more: then it has been up in between.
        let last = {
            let state = self.state();
            let given = state.given.get(&about);
            given
                .filter(|g| g.at.elapsed() < SOON && g.keys == keys)
                .map(|g| g.clock)
        };
        let (reply, answered) = oneshot::channel();
        let (gone_tx, gone) = oneshot::channel();
        let id = {
            let mut state = self.state();
            state.next += 1;
            let id = state.next;
            state.waiting.push(Waiting {
                id,
                path: path.clone(),
                setting: setting_name.clone(),
                _gone: gone_tx,
            });
            id
        };
        let again = match last {
            None => false,
            Some(_) if setting_name == NM_TYPE_VPN || flags_given & REQUEST_NEW != 0 => true,
            Some(clock) => last_up(conn, &path).await.is_some_and(|up| up < clock),
        };
        if self.state().waiting.iter().all(|w| w.id != id) {
            return Err(Refused::AgentCanceled("Given up meanwhile".into()));
        }
        let name = clean(
            &text(&connection, "connection", "id").unwrap_or_default(),
            40,
        );
        let title = if need.fields.iter().any(|f| f.secret && f.label == "PIN") {
            format!("PIN for {name}")
        } else {
            format!("Password for {name}")
        };
        let request = Request {
            id,
            title,
            message: message(
                kind(&connection),
                &need,
                saved && !again && flags_given & REQUEST_NEW != 0,
            ),
            fields: need.fields.clone(),
            again,
            can_remember,
            everyone,
            // Not one that comes later in the same try, when they may be
            // typing somewhere else already.
            expected: by_person
                && !again
                && flags_given & REQUEST_NEW == 0
                && !need.fields.iter().any(is_challenge),
        };
        log::info!(
            "network passwords: asking for {} of a {}{}",
            need.fields.len(),
            kind(&connection),
            if again { ", again" } else { "" }
        );
        let asked = self.events.try_send(Event::Ask(request, reply)).is_ok();
        let said = tokio::select! {
            said = answered, if asked => said.ok(),
            _ = gone => None,
            _ = tokio::time::sleep(WAITS) => {
                self.drop_waiting(true, |w| w.id == id);
                self.state().unanswered.insert(path.clone());
                None
            }
        };
        self.state().waiting.retain(|w| w.id != id);
        match said {
            None => Err(Refused::AgentCanceled("Nobody answered".into())),
            Some(None) => {
                self.state().refused.insert(path);
                Err(Refused::UserCanceled("Cancelled".into()))
            }
            Some(Some(said)) => {
                let given = answer(&setting_name, &need.fields, &said.values)
                    .map_err(|_| Refused::NoSecrets("The answer does not fit".into()))?;
                let at = Instant::now();
                let clock = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                self.state().given.insert(about, Given { at, clock, keys });
                if said.remember && can_remember {
                    self.remember(path, setting_name, need.fields, said.values, at);
                }
                Ok(given)
            }
        }
    }

    async fn cancel_get_secrets(
        &self,
        connection_path: OwnedObjectPath,
        setting_name: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> Result<(), Refused> {
        self.check(&header, conn).await?;
        self.drop_waiting(false, |w| {
            w.path == connection_path.as_str() && w.setting == setting_name
        });
        Ok(())
    }

    /// Nothing is kept here, so there is nothing to save or to delete.
    fn save_secrets(&self, _connection: Settings, _connection_path: OwnedObjectPath) {}

    fn delete_secrets(&self, _connection: Settings, _connection_path: OwnedObjectPath) {}
}

/// When the connection at `path` was up last, by NetworkManager's record; 0
/// for never.
async fn last_up(conn: &zbus::Connection, path: &str) -> Option<u64> {
    let call = conn.call_method(
        Some(nm::SERVICE),
        path,
        Some(nm::IFACE_CONNECTION),
        "GetSettings",
        &(),
    );
    let said = tokio::time::timeout(Duration::from_secs(2), call).await;
    let settings: Settings = said.ok()?.ok()?.body().deserialize().ok()?;
    let at = settings.get("connection")?.get("timestamp");
    Some(at.and_then(|v| v.downcast_ref::<u64>().ok()).unwrap_or(0))
}

// ── Remember ────────────────────────────────────────────────────────────

impl Agent {
    /// Have NetworkManager save the answer, once it has proved right.
    fn remember(
        &self,
        path: String,
        setting: String,
        fields: Vec<Field>,
        values: Vec<String>,
        at: Instant,
    ) {
        let state = self.state.clone();
        self.state().remembering += 1;
        let about = (path.clone(), setting.clone());
        let ends = Remembering(state.clone(), about.clone());
        posture_base_core::spawn::spawn_thread("network-remember", move || {
            let _ends = ends;
            let latest = || {
                let state = state.lock().unwrap_or_else(|e| e.into_inner());
                let about = (path.clone(), setting.clone());
                state.given.get(&about).is_some_and(|g| g.at == at)
            };
            let done = posture_base_core::dbus::system().and_then(|conn| {
                if !comes_up(&conn, &path, latest) {
                    return Ok(false);
                }
                let answer = (fields.clone(), values.clone());
                let mut open = state.lock().unwrap_or_else(|e| e.into_inner());
                open.saving.insert(about.clone(), answer);
                drop(open);
                save(&conn, &path, &setting, &fields, &values).map(|()| true)
            });
            match done {
                Ok(true) => log::info!("network passwords: NetworkManager keeps it now"),
                Ok(false) => log::info!("network passwords: not up, so not remembered"),
                Err(e) => {
                    let e = posture_base_core::logring::unnamed(&e);
                    log::warn!("network passwords: not remembered: {e}");
                }
            }
        });
    }
}

/// An answer that waits to be saved. Nothing of it stays.
struct Remembering(Arc<Mutex<State>>, About);

impl Drop for Remembering {
    fn drop(&mut self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.remembering -= 1;
        state.saving.remove(&self.1);
    }
}

/// Wait until the connection at `path` is up. Not once it is asked for again
/// or has ended.
fn comes_up(conn: &blocking::Connection, path: &str, latest: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + COMES_UP;
    let mut missing = 0;
    while Instant::now() < deadline && missing < 5 && latest() {
        let state = nm::paths(
            conn,
            nm::MANAGER_PATH,
            nm::IFACE_MANAGER,
            "ActiveConnections",
        )
        .iter()
        .find(|a| nm::path_prop(conn, a, nm::IFACE_ACTIVE, "Connection").as_deref() == Some(path))
        .and_then(|a| nm::prop::<u32>(conn, a, nm::IFACE_ACTIVE, "State"));
        match state {
            Some(2) => return true,
            Some(0 | 1) => missing = 0,
            _ => missing += 1,
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

/// Put the answer into the saved connection. `Update` replaces all of it, so
/// the secrets it has already are read first and go back with it.
fn save(
    conn: &blocking::Connection,
    path: &str,
    setting: &str,
    fields: &[Field],
    values: &[String],
) -> Result<(), String> {
    let mut settings = settings_of(conn, path).ok_or("it is not saved any more")?;
    let names: Vec<String> = settings.keys().cloned().collect();
    for name in names {
        let with_secrets = [WIFI_SECURITY, COMPANY, NM_TYPE_VPN, "pppoe", "gsm", "cdma"];
        if !with_secrets.contains(&name.as_str()) {
            continue;
        }
        let secrets: zbus::Result<Settings> =
            nm::proxy(conn, path, nm::IFACE_CONNECTION)?.call("GetSecrets", &(name.as_str(),));
        let secrets = match secrets {
            Ok(secrets) => secrets,
            Err(e) if name != setting && has_none(&e, &settings[&name]) => continue,
            Err(e) => return Err(nm::dbus_message(&e)),
        };
        for (section, secrets) in secrets {
            settings.entry(section).or_default().extend(secrets);
        }
    }
    keep(&mut settings, setting, fields, values)?;
    update(conn, path, &settings)
}

/// Whether NetworkManager's error for a section means that it has no secret,
/// as the security of a company's Wi-Fi. One that somebody else keeps could be
/// saved beside others, which the answer would then take away.
fn has_none(e: &zbus::Error, section: &HashMap<String, OwnedValue>) -> bool {
    let kept_elsewhere = section.iter().any(|(key, v)| {
        key.ends_with("-flags") && v.downcast_ref::<u32>().is_ok_and(|flags| flags != 0)
    });
    matches!(e, zbus::Error::MethodError(name, _, _)
        if name.as_str() == "org.freedesktop.NetworkManager.AgentManager.NoSecrets")
        && !kept_elsewhere
}

/// `settings` with the answer in it, for NetworkManager to keep.
fn keep(
    settings: &mut Settings,
    setting: &str,
    fields: &[Field],
    values: &[String],
) -> Result<(), String> {
    let mut secrets = map(settings, NM_TYPE_VPN, "secrets");
    let mut data = map(settings, NM_TYPE_VPN, "data");
    for (field, value) in fields.iter().zip(values) {
        // A name is not a secret, and one that is never saved stays so.
        let was = flags(settings, setting, &field.key);
        if !field.secret || !by_agent(was) {
            continue;
        }
        let flags = was & !AGENT_OWNED;
        if setting == NM_TYPE_VPN {
            secrets.insert(field.key.clone(), value.clone());
            data.insert(flags_key(&field.key), flags.to_string());
        } else {
            let section = settings.entry(setting.into()).or_default();
            section.insert(field.key.clone(), owned(Value::from(value.as_str()))?);
            section.insert(flags_key(&field.key), OwnedValue::from(flags));
        }
    }
    if setting == NM_TYPE_VPN {
        let section = settings.entry(setting.into()).or_default();
        section.insert("secrets".into(), owned(Value::from(secrets))?);
        section.insert("data".into(), owned(Value::from(data))?);
    }
    Ok(())
}

/// Connections that are refused in silence.
#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct Quiet {
    /// Somebody cancelled their card.
    pub refused: Vec<String>,
    /// Nobody saw it: until [`Handle::ask_again`].
    pub unanswered: Vec<String>,
}

// ── Registering ─────────────────────────────────────────────────────────

/// What the card's process tells the agent.
pub struct Handle {
    on: watch::Sender<bool>,
    again: Arc<Notify>,
    state: Arc<Mutex<State>>,
}

impl Handle {
    /// The setting `network.ask_passwords`.
    pub fn set_on(&self, on: bool) {
        self.on
            .send_if_modified(|was| std::mem::replace(was, on) != on);
    }

    /// Register anew. NetworkManager then tries what had no password again,
    /// so a question that nobody saw is put once more.
    pub fn ask_again(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.unanswered.clear();
        drop(state);
        self.again.notify_one();
    }

    /// Whether an answer still waits to be saved.
    pub fn is_remembering(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.remembering > 0
    }

    /// The connections that ask only for a person, for the next [`start`].
    pub fn quiet(&self) -> Quiet {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Quiet {
            refused: state.refused.iter().cloned().collect(),
            unanswered: state.unanswered.iter().cloned().collect(),
        }
    }
}

/// Ask for passwords from now on, when `on` and nobody else does. The
/// questions come on the channel.
pub fn start(on: bool, quiet: Quiet) -> (async_channel::Receiver<Event>, Handle) {
    let (events, questions) = async_channel::unbounded();
    let (on_tx, on_rx) = watch::channel(on);
    let agent = Agent::new(events, quiet);
    let handle = Handle {
        on: on_tx,
        again: Arc::new(Notify::new()),
        state: agent.state.clone(),
    };
    let again = handle.again.clone();
    posture_base_core::spawn::spawn_tokio("network-passwords", async move {
        if let Err(e) = follow(agent, on_rx, again).await {
            log::warn!("network passwords: not asked for here: {e}");
        }
    });
    (questions, handle)
}

/// Whether to be registered, in the words of the log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stand {
    Asks,
    Off,
    NoManager,
    /// Another program does.
    Other(&'static str),
}

fn stand(on: bool, manager: bool, others: &HashSet<&'static str>) -> Stand {
    if !on {
        return Stand::Off;
    }
    if !manager {
        return Stand::NoManager;
    }
    match OTHERS.iter().find(|o| others.contains(*o)) {
        Some(other) => Stand::Other(other),
        None => Stand::Asks,
    }
}

async fn call_manager(
    conn: &zbus::Connection,
    method: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> zbus::Result<()> {
    conn.call_method(
        Some(nm::SERVICE),
        MANAGER_PATH,
        Some(MANAGER_IFACE),
        method,
        body,
    )
    .await
    .map(|_| ())
}

async fn follow(
    agent: Agent,
    mut on: watch::Receiver<bool>,
    again: Arc<Notify>,
) -> zbus::Result<()> {
    let system = zbus::Connection::system().await?;
    system.object_server().at(PATH, agent.clone()).await?;
    let dbus = DBusProxy::new(&system).await?;
    let mut manager_changes = dbus
        .receive_name_owner_changed_with_args(&[(0, nm::SERVICE)])
        .await?;

    // Without a session bus there is nobody else.
    let session = match zbus::Connection::session().await {
        Ok(session) => Some(DBusProxy::new(&session).await?),
        Err(_) => None,
    };
    let mut other_changes = futures_util::stream::SelectAll::new();
    if let Some(session) = &session {
        for other in OTHERS {
            other_changes.push(
                session
                    .receive_name_owner_changed_with_args(&[(0, other)])
                    .await?,
            );
        }
    }

    let mut said = None;
    let mut registered = false;
    let mut retry = Duration::from_secs(1);
    loop {
        let has = async |dbus: &DBusProxy<'_>, name: &'static str| match BusName::try_from(name) {
            Ok(name) => dbus.name_has_owner(name).await.unwrap_or(false),
            Err(_) => false,
        };
        let manager = has(&dbus, nm::SERVICE).await;
        let mut others = HashSet::new();
        if let Some(session) = &session {
            for other in OTHERS {
                if has(session, other).await {
                    others.insert(other);
                }
            }
        }
        let now = stand(*on.borrow_and_update(), manager, &others);
        if said.replace(now) != Some(now) {
            match now {
                Stand::Asks => log::info!("network passwords: asked for here"),
                Stand::Off => log::info!("network passwords: turned off"),
                Stand::NoManager => log::info!("network passwords: no NetworkManager"),
                Stand::Other(other) => log::info!("network passwords: {other} asks for them"),
            }
        }
        let mut failed = false;
        if now == Stand::Asks && !registered {
            let given = call_manager(
                &system,
                "RegisterWithCapabilities",
                &(IDENTIFIER, VPN_HINTS),
            );
            match given.await {
                Ok(()) => {
                    registered = true;
                    retry = Duration::from_secs(1);
                }
                // The one before this process may not be gone yet.
                Err(e) => {
                    failed = true;
                    log::warn!("network passwords: not registered: {e}");
                }
            }
        } else if now != Stand::Asks && registered {
            registered = false;
            if manager {
                let _ = call_manager(&system, "Unregister", &()).await;
            }
            agent.drop_waiting(false, |_| true);
        }

        tokio::select! {
            change = manager_changes.next() => {
                if change.is_none() {
                    return Err(zbus::Error::Failure("the bus is gone".into()));
                }
                // Another NetworkManager, which knows nothing of the last.
                registered = false;
                agent.drop_waiting(false, |_| true);
                let mut state = agent.state();
                state.refused.clear();
                state.unanswered.clear();
                state.given.clear();
            }
            changed = on.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
            Some(_) = other_changes.next() => {}
            () = again.notified() => {
                if registered {
                    registered = false;
                    let _ = call_manager(&system, "Unregister", &()).await;
                }
            }
            () = tokio::time::sleep(retry), if failed => {
                retry = (retry * 2).min(Duration::from_secs(60));
            }
        }
    }
}

// ── The panel's own joins ───────────────────────────────────────────────

/// While it lives, a password that the network does not take ends the join
/// instead of asking somebody. NetworkManager asks the agent of the process
/// that started a connection first.
pub(super) struct OwnJoin<'a> {
    conn: &'a blocking::Connection,
    served: bool,
}

struct Nobody {
    ssid: Option<String>,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl Nobody {
    fn get_secrets(
        &self,
        connection: Settings,
        _connection_path: OwnedObjectPath,
        _setting_name: String,
        _hints: Vec<String>,
        _flags: u32,
    ) -> Result<Settings, Refused> {
        if self.ssid.is_some() && ssid_of(&connection) == self.ssid {
            Err(Refused::UserCanceled("The form says it".into()))
        } else {
            Err(Refused::NoSecrets("Not this join".into()))
        }
    }
    fn cancel_get_secrets(&self, _connection_path: OwnedObjectPath, _setting_name: String) {}
    fn save_secrets(&self, _connection: Settings, _connection_path: OwnedObjectPath) {}
    fn delete_secrets(&self, _connection: Settings, _connection_path: OwnedObjectPath) {}
}

impl<'a> OwnJoin<'a> {
    pub(super) fn of(conn: &'a blocking::Connection, settings: &Settings) -> Self {
        let ssid = ssid_of(settings);
        // zbus starts to serve on its own runtime. With the hints that the
        // card's agent takes: NetworkManager drops them for all otherwise,
        // and a VPN that comes up with this network may need them.
        let served = zbus::block_on(async {
            let server = conn.inner().object_server();
            server.at(PATH, Nobody { ssid }).await.unwrap_or(false)
        });
        let own = OwnJoin { conn, served };
        if served && let Err(e) = own.call("RegisterWithCapabilities", &(OWN_IDENTIFIER, VPN_HINTS))
        {
            // Then the card may ask as well.
            log::warn!("network: a join without its own agent: {e}");
        }
        own
    }

    fn call(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    ) -> zbus::Result<()> {
        self.conn
            .call_method(
                Some(nm::SERVICE),
                MANAGER_PATH,
                Some(MANAGER_IFACE),
                method,
                body,
            )
            .map(|_| ())
    }
}

impl Drop for OwnJoin<'_> {
    fn drop(&mut self) {
        if self.served {
            let _ = self.call("Unregister", &());
            zbus::block_on(async {
                let server = self.conn.inner().object_server();
                let _ = server.remove::<Nobody, _>(PATH).await;
            });
        }
    }
}

#[cfg(test)]
mod tests;
