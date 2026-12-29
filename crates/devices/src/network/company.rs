//! A company or university network (802.1X): each person signs in with a user
//! name, to a server that has to prove who it is first.
//!
//! Two things make that proof, and one alone is none: an authority that
//! signed the server's certificate, and the server's name in it. Without the
//! authority anybody writes their own certificate, and without the name any
//! server with a real one passes. [`Company::missing`] holds a join back
//! until both are there, unless the user chose not to check.
//!
//! The user name and the password go to NetworkManager and nowhere else: no
//! type here that holds them can be printed ([`Company`] has no `Debug`), and
//! an error never repeats them ([`Company::without_secrets`]). NetworkManager
//! itself writes the user name, and no password, in the system's log.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use zbus::zvariant::{OwnedValue, Value};

use super::model;
use super::snapshot::{Settings, owned};
use posture_base_core::dbus;

const SECTION: &str = "802-1x";
const WIRELESS: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";

/// How a person signs in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Peap,
    TtlsPap,
    TtlsMschapv2,
    /// A certificate of the user's own, in a PKCS#12 file.
    Certificate,
}

/// Who vouches for the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Authority {
    /// The authorities that the system trusts.
    #[default]
    System,
    /// Those in a file (`Company::authority_file`).
    File,
    /// Nobody: any server will do. The user has to ask for it.
    Unchecked,
}

/// What a sign-in needs. It holds a password, so it cannot be printed.
#[derive(Clone, Default, PartialEq)]
pub struct Company {
    pub ssid: String,
    /// It does not broadcast its name.
    pub hidden: bool,
    pub user: String,
    /// With a certificate of the user's own, the password of its file.
    pub password: String,
    pub method: Method,
    pub authority: Authority,
    pub authority_file: String,
    /// The name that the server's certificate has to have, or its end.
    pub server: String,
    pub own_certificate: String,
    /// The name that is sent openly, before the server has proved anything.
    /// Empty: that is the user name.
    pub stranger_name: String,
    /// Everybody on this computer uses it, and whoever may change networks
    /// can read its password.
    pub everybody: bool,
}

/// The label of an access point that takes 192-bit security alone, which asks
/// for a sign-in that is not made here.
pub(super) const ONLY_192: &str = "802.1X 192-bit";

/// Whether an access point asks for a sign-in that cannot be made here.
pub fn is_beyond(security: &str) -> bool {
    security.contains(ONLY_192)
}

/// Whether an access point's label is a company network's.
pub fn is_company(security: &str) -> bool {
    security.contains("802.1X")
}

/// A server's name: at least two parts, of what a host's name is made of. One
/// part ("org") would let in half the world, and the supplicant takes a `;`
/// for a second name. Nor is a name that anybody can have one under, such as
/// `co.uk`: these are the ones that a country's names are made with.
fn is_server_name(name: &str) -> bool {
    const SHARED: [&str; 14] = [
        "ac", "co", "com", "edu", "go", "gob", "gouv", "gov", "ltd", "ne", "net", "nom", "or",
        "org",
    ];
    let name = name.to_ascii_lowercase();
    let parts: Vec<&str> = name.split('.').collect();
    let shared = matches!(parts[..], [kind, land] if land.len() == 2 && SHARED.contains(&kind));
    parts.len() >= 2
        && !shared
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// A path as typed, with `~` for the home folder.
fn full(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => path.to_string(),
    }
}

/// The supplicant opens a file that is not one user's own, and it is no user
/// and sees no home folder. Where anybody can write, anybody can put another
/// authority in its place.
fn everybody_reads(path: &str) -> bool {
    let path = Path::new(path);
    let homes = ["/home", "/root", "/run/user"];
    !homes.iter().any(|h| path.starts_with(h))
        && path.ancestors().all(|p| {
            let bits = if p == path { 0o004 } else { 0o001 };
            std::fs::metadata(p).is_ok_and(|m| {
                let mode = m.permissions().mode();
                mode & bits != 0 && mode & 0o002 == 0
            })
        })
}

impl Company {
    /// What stands between this and a join, in words for whoever fills it in.
    /// Nothing is sent before this is `None`.
    pub fn missing(&self) -> Option<&'static str> {
        if self.user.trim().is_empty() {
            return Some("Your user name is needed");
        }
        if self.password.is_empty() {
            return Some("Your password is needed");
        }
        if self.authority != Authority::Unchecked {
            if self.server.trim().is_empty() {
                return Some("The server name is needed: it tells the real network from a copy");
            }
            if !is_server_name(self.server.trim()) {
                return Some("The server name is like wifi.example.org");
            }
        }
        if self.authority == Authority::File
            && let Some(why) = self.wrong_file(&self.authority_file)
        {
            return Some(why);
        }
        if self.method == Method::Certificate {
            if self.everybody {
                return Some("A certificate of your own is for you only");
            }
            if let Some(why) = self.wrong_file(&self.own_certificate) {
                return Some(why);
            }
        }
        None
    }

    fn wrong_file(&self, typed: &str) -> Option<&'static str> {
        let path = full(typed.trim());
        if !path.starts_with('/') {
            Some("The certificate's file is needed")
        // What it is first: opening a pipe would wait for its other end.
        } else if !Path::new(&path).is_file() || std::fs::File::open(&path).is_err() {
            Some("The certificate's file cannot be read")
        } else if self.everybody && !everybody_reads(&path) {
            Some(
                "For everybody, the certificate has to be outside your home folder, where not everybody can change it",
            )
        } else {
            None
        }
    }

    /// An error from NetworkManager, unless it repeats what nobody may see.
    pub(super) fn without_secrets(&self, error: String) -> String {
        let told = [&self.user, &self.password, &self.stranger_name]
            .iter()
            .map(|s| s.trim())
            .any(|s| !s.is_empty() && error.contains(s));
        if told {
            "NetworkManager refused the settings".into()
        } else {
            error
        }
    }

    /// Why a sign-in that began at `since` failed with `error`.
    pub(super) fn why(&self, error: String, since: u64) -> String {
        // What NetworkManager says when the supplicant gives up, whatever the
        // supplicant had against it.
        let gave_up = [7, 8, 10, 11, 53].map(model::failure_text);
        if gave_up.contains(&error) {
            why_refused(since, self.authority != Authority::Unchecked).to_string()
        } else {
            self.without_secrets(error)
        }
    }

    /// The connection that NetworkManager makes of this, for `login` alone
    /// unless it is for everybody. `before` is one saved earlier, of which all
    /// but the sign-in stays: whether it joins by itself, its firewall zone,
    /// its VPN, its addresses.
    pub(super) fn connection(
        &self,
        login: &str,
        before: Option<&Settings>,
    ) -> Result<Settings, String> {
        if let Some(why) = self.missing() {
            return Err(why.into());
        }
        let mut settings: Settings = HashMap::new();
        for (name, section) in before.into_iter().flatten() {
            let copy = settings.entry(name.clone()).or_default();
            for (key, v) in section {
                copy.insert(key.clone(), v.try_clone().map_err(|e| e.to_string())?);
            }
        }
        let connection = settings.entry("connection".into()).or_default();
        for key in ["uuid", "timestamp", "permissions"] {
            connection.remove(key);
        }
        if !connection.contains_key("id") {
            connection.insert("id".into(), owned(Value::from(self.ssid.as_str()))?);
        }
        connection.insert("type".into(), owned(Value::from(WIRELESS))?);
        if !self.everybody {
            if login.is_empty() {
                return Err("This computer does not say who you are".into());
            }
            let me = vec![format!("user:{login}:")];
            connection.insert("permissions".into(), owned(Value::from(me))?);
        }

        let wireless = settings.entry(WIRELESS.into()).or_default();
        wireless.remove("seen-bssids");
        wireless.insert(
            "ssid".into(),
            owned(Value::from(self.ssid.as_bytes().to_vec()))?,
        );
        wireless.insert("security".into(), owned(Value::from(SECURITY))?);
        if self.hidden {
            wireless.insert("hidden".into(), owned(Value::from(true))?);
        }
        let security = HashMap::from([("key-mgmt".to_string(), owned(Value::from("wpa-eap"))?)]);
        settings.insert(SECURITY.into(), security);
        settings.insert(SECTION.into(), self.sign_in()?);
        Ok(settings)
    }

    /// Whether this takes the place of a saved connection, for `login`: one
    /// for the same people, or their own before they shared it. Any other
    /// stays, as others may need it: one for everybody, or a network at home
    /// with the same name and one password.
    pub(super) fn replaces(&self, saved: &Settings, login: &str) -> bool {
        let people = people(saved);
        let own = people.len() == 1 && people[0].trim_end_matches(':') == format!("user:{login}");
        saved.contains_key(SECTION) && (own || self.everybody && people.is_empty())
    }

    fn sign_in(&self) -> Result<HashMap<String, OwnedValue>, String> {
        let text = |s: &str| owned(Value::from(s));
        // A path has its scheme before it and a zero after it.
        let file = |path: &str| {
            let path = format!("file://{}\0", full(path.trim()));
            owned(Value::from(path.into_bytes()))
        };
        let (eap, inner) = match self.method {
            Method::Peap => ("peap", Some("mschapv2")),
            Method::TtlsPap => ("ttls", Some("pap")),
            Method::TtlsMschapv2 => ("ttls", Some("mschapv2")),
            Method::Certificate => ("tls", None),
        };
        let mut s = HashMap::from([
            ("eap".to_string(), owned(Value::from(vec![eap]))?),
            ("identity".to_string(), text(self.user.trim())?),
        ]);
        if let Some(inner) = inner {
            s.insert("phase2-auth".into(), text(inner)?);
            s.insert("password".into(), text(&self.password)?);
        } else {
            // One file holds both.
            s.insert("client-cert".into(), file(&self.own_certificate)?);
            s.insert("private-key".into(), file(&self.own_certificate)?);
            s.insert("private-key-password".into(), text(&self.password)?);
        }
        if !self.stranger_name.trim().is_empty() {
            s.insert(
                "anonymous-identity".into(),
                text(self.stranger_name.trim())?,
            );
        }
        match self.authority {
            Authority::System => {
                s.insert("system-ca-certs".into(), owned(Value::from(true))?);
            }
            Authority::File => {
                s.insert("ca-cert".into(), file(&self.authority_file)?);
            }
            Authority::Unchecked => return Ok(s),
        }
        s.insert("domain-suffix-match".into(), text(self.server.trim())?);
        Ok(s)
    }

    /// The sign-in of a saved connection, without its password, which
    /// NetworkManager leaves out. `None` for a network of another kind.
    pub(super) fn of(ssid: &str, settings: &Settings) -> Option<Company> {
        let s = settings.get(SECTION)?;
        let text = |key: &str| s.get(key).and_then(dbus::as_string).unwrap_or_default();
        let file = |key: &str| {
            let bytes = s
                .get(key)
                .and_then(|v| v.try_clone().ok())
                .and_then(|v| Vec::<u8>::try_from(v).ok())
                .unwrap_or_default();
            String::from_utf8(bytes)
                .ok()
                .and_then(|p| {
                    Some(
                        p.strip_prefix("file://")?
                            .trim_end_matches('\0')
                            .to_string(),
                    )
                })
                .unwrap_or_default()
        };
        let eap = s
            .get("eap")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| Vec::<String>::try_from(v).ok())
            .unwrap_or_default();
        let method = match (
            eap.first().map(String::as_str),
            text("phase2-auth").as_str(),
        ) {
            (Some("tls"), _) => Method::Certificate,
            // The one method that hands the server the password as it is.
            (Some("ttls"), "pap") => Method::TtlsPap,
            (Some("ttls"), _) => Method::TtlsMschapv2,
            _ => Method::Peap,
        };
        let yes = |section: &str, key: &str| {
            settings
                .get(section)
                .and_then(|w| w.get(key)?.downcast_ref::<bool>().ok())
                .unwrap_or(false)
        };
        let authority = if yes(SECTION, "system-ca-certs") {
            Authority::System
        } else if s.contains_key("ca-cert") || s.contains_key("ca-path") {
            Authority::File
        } else {
            Authority::Unchecked
        };
        Some(Company {
            ssid: ssid.into(),
            hidden: yes(WIRELESS, "hidden"),
            user: text("identity"),
            password: String::new(),
            method,
            authority,
            authority_file: file("ca-cert"),
            server: text("domain-suffix-match"),
            own_certificate: file("private-key"),
            stranger_name: text("anonymous-identity"),
            // NetworkManager shows nobody what is for one other person.
            everybody: people(settings).len() != 1,
        })
    }
}

/// Whom a saved connection is for; nobody named is everybody.
fn people(settings: &Settings) -> Vec<String> {
    settings
        .get("connection")
        .and_then(|c| c.get("permissions")?.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
}

/// Whether anybody could pass for the network that these settings join: they
/// name no authority, or no server. (`subject-match` is no name: it finds its
/// words anywhere in the certificate's.)
pub(super) fn is_unchecked(settings: &Settings) -> bool {
    let Some(s) = settings.get(SECTION) else {
        return false;
    };
    let system = s
        .get("system-ca-certs")
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false);
    let has = |keys: &[&str]| keys.iter().any(|k| s.contains_key(*k));
    let named = has(&["domain-suffix-match", "domain-match", "altsubject-matches"]);
    let vouched = system || has(&["ca-cert", "ca-path"]);
    !(vouched && named)
}

/// What a join that ended without a reason of its own is told: nobody but root
/// hears from the supplicant what a server did.
pub const REFUSED: &str =
    "The network could not prove who it is, or did not take the user name and password";
pub const NOT_PROVED: &str = "The network could not prove who it is. Your password was not sent";
pub const NOT_TAKEN: &str = "Wrong user name or password";

/// Why a sign-in failed, from the supplicant's lines in the system's log.
/// `checked`: the server had to prove who it is.
fn from_log(log: &str, checked: bool) -> Option<&'static str> {
    // Each access point it tried, and whether the proof was what failed. Only
    // the start of a line counts: a certificate's own words are in there too.
    let mut tries: Vec<bool> = Vec::new();
    let mut unproved = false;
    for line in log.lines() {
        let event = line.split_once(": ").map_or("", |(_, event)| event);
        if event.starts_with("CTRL-EVENT-EAP-STARTED") {
            unproved = false;
        } else if event.starts_with("CTRL-EVENT-EAP-TLS-CERT-ERROR") {
            unproved = true;
        } else if event.starts_with("CTRL-EVENT-EAP-FAILURE")
            || event.starts_with("CTRL-EVENT-EAP-SUCCESS")
        {
            tries.push(unproved);
        }
    }
    let none_proved = tries.iter().all(|u| *u) && (unproved || !tries.is_empty());
    if checked && none_proved {
        // The proof comes first, so none of them saw a password.
        Some(NOT_PROVED)
    } else if !tries.is_empty() && !tries.contains(&true) {
        Some(NOT_TAKEN)
    } else {
        None
    }
}

/// Why a sign-in that began at `since` (seconds since the epoch) failed. The
/// log is read and not kept: the supplicant may name the user in it.
fn why_refused(since: u64, checked: bool) -> &'static str {
    let log = std::process::Command::new("journalctl")
        .args(["-b", "-q", "-o", "cat", "-u", "wpa_supplicant", "--since"])
        .arg(format!("@{since}"))
        .stdin(std::process::Stdio::null())
        .output();
    log.ok()
        .and_then(|o| from_log(&String::from_utf8_lossy(&o.stdout), checked))
        .unwrap_or(REFUSED)
}

#[cfg(test)]
mod tests;
