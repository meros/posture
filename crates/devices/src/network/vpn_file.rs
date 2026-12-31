//! A VPN from a file: a WireGuard `.conf` or an OpenVPN `.ovpn`.
//!
//! The file is somebody else's text with keys in it.
//!
//! - It is never given to `openvpn` or `wg-quick`, and nothing in it is run.
//!   NetworkManager's importer reads it ([`importer`]), which knows no way to
//!   run a command. What it left out is said ([`VpnFile::commands`]).
//! - What is shown, checked and saved is what the importer made of it. The
//!   text is looked at here only for what is left out, so that a line these
//!   two read differently hides nothing that would count.
//! - It may name files in its own folder and nowhere else ([`beside`]):
//!   another one would be somebody else's choice of what to read.
//! - It is saved for this user alone, which also makes NetworkManager's
//!   services open its files with this user's rights, and it does not connect
//!   by itself.
//! - No type here that holds a key can be printed, and no error repeats the
//!   file, the importer or NetworkManager ([`Fault`]).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::join::copy_of;
use super::nm;
use super::snapshot::{Settings, owned};
use importer::{Failed, Folder, Imported, KeyFile};
use posture_base_core::dbus;

mod importer;

/// Certificates and keys make a file long, but not longer than this.
const LARGEST: u64 = 1 << 20;
/// Where the plugins keep keys, below the user's data folder. NetworkManager's
/// choice: SELinux has rules for it.
const KEYS: &str = "networkmanagement/certificates/nm-openvpn";
/// How many of a kind are shown. What matters may be the last one, so this is
/// only for a file that would fill the page.
const MOST: usize = 100;
/// How much of a command is shown.
const LONGEST_LINE: usize = 100;

/// `NM_SETTINGS_ADD_CONNECTION2_FLAG_TO_DISK` and `..._BLOCK_AUTOCONNECT`.
const ADD_FLAGS: u32 = 0x1 | 0x20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    WireGuard,
    OpenVpn,
}

impl Kind {
    /// What the importer calls it.
    fn nm_name(self) -> &'static str {
        match self {
            Kind::WireGuard => "wireguard",
            Kind::OpenVpn => "openvpn",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::WireGuard => "WireGuard",
            Kind::OpenVpn => "OpenVPN",
        }
    }
}

/// Why a file is not taken, for the screen. It never repeats a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// NetworkManager cannot do OpenVPN without its plugin.
    NoOpenVpn,
    Words(String),
}

impl Fault {
    fn say(words: impl Into<String>) -> Fault {
        Fault::Words(words.into())
    }

    pub fn words(&self) -> &str {
        match self {
            Fault::NoOpenVpn => "OpenVPN is not installed for NetworkManager",
            Fault::Words(words) => words,
        }
    }
}

/// What goes through the VPN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Traffic {
    All,
    /// All but IPv6, which goes past it.
    AllButV6,
    /// All, and IPv6 only when the server says so on connect.
    AllAsServed,
    /// Most addresses, with gaps.
    Most,
    Only(Vec<String>),
    /// The file says that no routes are set.
    Nothing,
}

impl Traffic {
    pub fn words(&self) -> String {
        match self {
            Traffic::All => "All traffic goes through it".into(),
            Traffic::AllButV6 => "All traffic goes through it, except over IPv6".into(),
            Traffic::AllAsServed => {
                "All traffic goes through it, over IPv6 only if the server has it".into()
            }
            Traffic::Most => "Almost all traffic goes through it".into(),
            Traffic::Only(to) => format!("Only for: {}", some_of(to, MOST)),
            Traffic::Nothing => "None, until routes are added by hand".into(),
        }
    }
}

/// The first `most` of them, and how many more there are.
pub fn some_of(all: &[String], most: usize) -> String {
    let mut text = all.iter().take(most).cloned().collect::<Vec<_>>();
    if all.len() > most {
        text.push(format!("and {} more", all.len() - most));
    }
    text.join(", ")
}

/// What is in a file, before anything is saved. Without `Debug`: it holds
/// keys.
pub struct VpnFile {
    /// From the file's name.
    pub name: String,
    pub kind: Kind,
    pub servers: Vec<String>,
    pub traffic: Traffic,
    /// The name servers it sets. An OpenVPN server sends its own on connect.
    pub dns: Vec<String>,
    /// The domains they answer for; none is every name.
    pub dns_for: Vec<String>,
    /// The lines that would run something, to show. They are not run.
    pub commands: Vec<String>,
    /// The names of other options that count and that NetworkManager ignores.
    pub ignored: Vec<String>,
    /// Files beside it that the VPN reads each time it connects.
    pub beside: Vec<String>,
    settings: Settings,
    files: Vec<KeyFile>,
}

impl VpnFile {
    /// Its name servers, and what they answer for.
    pub fn dns_words(&self) -> String {
        let servers = some_of(&self.dns, MOST);
        match (self.kind, self.dns.is_empty()) {
            (Kind::OpenVpn, true) => "The server says which".into(),
            (_, true) => "None in the file".into(),
            _ if self.dns_for.is_empty() => format!("{servers}, for every name"),
            _ => format!("{servers}, for {}", some_of(&self.dns_for, MOST)),
        }
    }

    /// One for pictures and tests, with no keys and nothing to save.
    pub(super) fn fixture() -> VpnFile {
        VpnFile {
            name: "Example Lab".into(),
            kind: Kind::WireGuard,
            servers: vec!["vpn.example.com:51820".into()],
            traffic: Traffic::Only(vec!["10.0.0.0/8".into()]),
            dns: vec!["10.0.0.1".into()],
            dns_for: Vec::new(),
            commands: vec!["PostUp = /usr/local/bin/kill-switch on".into()],
            ignored: Vec::new(),
            beside: Vec::new(),
            settings: Settings::new(),
            files: Vec::new(),
        }
    }
}

/// Read the VPN file at `path`. Blocking; nothing is saved.
pub fn look(path: &Path) -> Result<VpnFile, Fault> {
    look_with(path, importer::import)
}

type Importer = fn(Kind, &Path, &Folder) -> Result<Imported, Failed>;

fn look_with(path: &Path, import: Importer) -> Result<VpnFile, Fault> {
    let contents = read(path)?;
    // Some editors begin a file with a mark that only one importer skips.
    let contents = contents
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(&contents[..]);
    let text = String::from_utf8_lossy(contents);
    let kind = kind_of(&text)
        .ok_or_else(|| Fault::say("This is neither a WireGuard nor an OpenVPN file"))?;

    let broken = |e: std::io::Error| {
        log::warn!("network: a VPN file: {}", e.kind());
        Fault::say("The file could not be read")
    };
    if kind == Kind::OpenVpn {
        // The importer opens some of them.
        before_import(&text, path)?;
    }
    let folder = Folder::new().map_err(broken)?;
    let imported = match kind {
        // Its name would be the adapter's, which is chosen on Add.
        Kind::WireGuard => {
            let copy = folder.path().join("wg.conf");
            private_file(&copy, contents).map_err(broken)?;
            import(kind, &copy, &folder)
        }
        // The files it names are found from where it is.
        Kind::OpenVpn => import(kind, path, &folder),
    };
    let imported = imported.map_err(|failed| why(kind, failed))?;
    drop(folder);
    let name = path.file_stem().map(|s| s.to_string_lossy());
    let name = clean(name.as_deref().unwrap_or_default(), 60);
    let name = if name.is_empty() { "VPN".into() } else { name };
    understand(kind, name, &text, path, imported)
}

fn read(path: &Path) -> Result<Vec<u8>, Fault> {
    let cannot = || Fault::say("The file cannot be read");
    // What it is first: opening a pipe would wait for its other end.
    let about = std::fs::metadata(path).map_err(|_| cannot())?;
    if !about.is_file() {
        return Err(cannot());
    }
    let mut contents = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(LARGEST + 1).read_to_end(&mut contents))
        .map_err(|_| cannot())?;
    if contents.len() as u64 > LARGEST {
        return Err(Fault::say("The file is too large for a VPN file"));
    }
    if contents.is_empty() {
        return Err(Fault::say("The file is empty"));
    }
    Ok(contents)
}

/// What the text looks like. Its ending says less: both are often `.conf`.
fn kind_of(text: &str) -> Option<Kind> {
    if text.lines().any(|l| wg_line(l) == "[interface]") {
        return Some(Kind::WireGuard);
    }
    let options = openvpn_options(text);
    let has = |name: &str| options.iter().any(|(o, _)| o == name);
    (has("remote") || has("client") || has("tls-client")).then_some(Kind::OpenVpn)
}

/// A WireGuard line as its tools read it: without spaces and comments.
fn wg_line(line: &str) -> String {
    let line = line.split('#').next().unwrap_or_default();
    line.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// OpenVPN's options, each with its line. What stands between `<ca>` and
/// `</ca>` is no option.
fn openvpn_options(text: &str) -> Vec<(String, &str)> {
    let mut block: Option<String> = None;
    let mut options = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(end) = &block {
            if line.starts_with(end.as_str()) {
                block = None;
            }
            continue;
        }
        let word = line.split_whitespace().next().unwrap_or_default();
        let word = word.trim_matches(['"', '\'']);
        if word.is_empty() || word.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = word.strip_prefix('<').and_then(|w| w.strip_suffix('>')) {
            block = Some(format!("</{name}>"));
            continue;
        }
        let word = word.strip_prefix("--").unwrap_or(word);
        options.push((word.to_string(), line));
    }
    options
}

/// What follows the option on an OpenVPN line.
fn words(line: &str) -> Vec<String> {
    let (mut all, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '#' | ';') if word.is_none() => break,
            (None, c) if c.is_whitespace() => all.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    all.into_iter().skip(1).collect()
}

/// OpenVPN's options that name a file.
const OPENVPN_FILES: [&str; 10] = [
    "ca",
    "cert",
    "crl-verify",
    "extra-certs",
    "key",
    "pkcs12",
    "secret",
    "tls-auth",
    "tls-crypt",
    "tls-crypt-v2",
];

/// Refuse a file that names others outside of its folder before the importer
/// sees it. [`beside`] looks again at what came of it, and counts.
fn before_import(text: &str, path: &Path) -> Result<(), Fault> {
    let folder = folder_of(path)?;
    for (name, line) in openvpn_options(text) {
        let words = words(line);
        if name == "http-proxy" && words.len() > 2 {
            return Err(Fault::say(OTHER_PASSWORD));
        }
        let Some(file) = words.first().filter(|f| *f != "[inline]") else {
            continue;
        };
        // One that is missing is the importer's to say.
        let at = folder.join(file);
        if OPENVPN_FILES.contains(&name.as_str()) && at.exists() {
            in_folder(&at, &folder)?;
        }
    }
    Ok(())
}

/// WireGuard's options that run something.
const WG_COMMANDS: [&str; 4] = ["preup", "postup", "predown", "postdown"];
/// OpenVPN's options that run something, or load it.
const OPENVPN_COMMANDS: [&str; 19] = [
    "up",
    "down",
    "route-up",
    "route-pre-down",
    "ipchange",
    "tls-verify",
    "tls-crypt-v2-verify",
    "tls-export-cert",
    "client-crresponse",
    "dns-updown",
    "auth-user-pass-verify",
    "client-connect",
    "client-disconnect",
    "learn-address",
    "iproute",
    "plugin",
    "engine",
    "providers",
    "pkcs11-providers",
];
/// OpenVPN's options that change where traffic or names go, or who is
/// trusted, and that the importer passes over.
const OPENVPN_IGNORED: [&str; 19] = [
    "block-ipv6",
    "block-outside-dns",
    "config",
    "dhcp-option",
    "dns",
    "peer-fingerprint",
    "pull-filter",
    "redirect-gateway",
    "redirect-private",
    "remote-cert-eku",
    "remote-cert-ku",
    "route-ipv6",
    "route-nopull",
    "tls-cert-profile",
    "tls-ciphersuites",
    "tls-groups",
    "verify-hash",
    "x509-username-field",
    "askpass",
];

/// The lines that would run something, and the options that are ignored.
fn left_out(kind: Kind, text: &str) -> (Vec<String>, Vec<String>) {
    match kind {
        Kind::WireGuard => {
            let runs = |l: &&str| {
                let line = wg_line(l);
                let key = line.split('=').next().unwrap_or_default();
                line.contains('=') && WG_COMMANDS.contains(&key)
            };
            let commands = text.lines().filter(runs).map(shown_line).collect();
            (commands, Vec::new())
        }
        Kind::OpenVpn => {
            let options = openvpn_options(text);
            let commands = options
                .iter()
                .filter(|(name, _)| OPENVPN_COMMANDS.contains(&name.as_str()))
                .map(|(_, line)| shown_line(line))
                .collect();
            let mut ignored: Vec<String> = Vec::new();
            for (name, line) in options {
                // With a file to read the password from.
                let a_password = name == "auth-user-pass" && !words(line).is_empty();
                let out = a_password || OPENVPN_IGNORED.contains(&name.as_str());
                if out && !ignored.contains(&name) {
                    ignored.push(name);
                }
            }
            (commands, ignored)
        }
    }
}

/// `text` without what could draw something else than it is, and no longer
/// than `most`.
pub(super) fn clean(text: &str, most: usize) -> String {
    let fine = |c: &char| {
        !c.is_control()
            && !matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{2028}' | '\u{2029}' | '\u{e0000}'..='\u{e007f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let text: String = text.chars().filter(fine).collect();
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_string();
    }
    let mut short: String = text.chars().take(most - 1).collect();
    short.push('…');
    short
}

/// A line to show. What looks like a key in it is left out: the page may be
/// in the picture of a problem report.
fn shown_line(line: &str) -> String {
    let keyish = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
    let mut says_secret = false;
    let words = line.split_whitespace().map(|word| {
        // A path is long too. 32 bytes in base64 may begin like one.
        let key = word.split(|c| !keyish(c)).any(|part| {
            let bytes = part.len() == 44 && part.ends_with('=');
            bytes || part.len() >= 32 && !part.starts_with('/')
        });
        let lower = word.to_ascii_lowercase();
        let told = ["pass", "secret", "token", "--user"]
            .iter()
            .any(|s| lower.contains(s))
            || word.starts_with("-u");
        let hide = key
            || says_secret
            || told && word.contains(['=', ':'])
            || word.contains("://") && word.contains('@');
        says_secret = told;
        if hide { "…" } else { word }
    });
    clean(&words.collect::<Vec<_>>().join(" "), LONGEST_LINE)
}

/// What the importer has against a file, in our words.
fn why(kind: Kind, failed: Failed) -> Fault {
    let said = match failed {
        Failed::NoImporter => {
            return Fault::say("nmcli is not installed. It comes with NetworkManager");
        }
        Failed::Broken(why) => {
            log::warn!("network: a VPN file: {why}");
            return Fault::say("NetworkManager could not read this file");
        }
        Failed::Said(said) => said,
    };
    if kind == Kind::OpenVpn
        && ["failed to find VPN plugin", "failed to load VPN plugin"]
            .iter()
            .any(|s| said.contains(s))
    {
        return Fault::NoOpenVpn;
    }
    let known = [
        ("(no remote)", "The file does not name a server"),
        ("client configuration", "This is not a file for a client"),
        (
            "(missing --ca)",
            "The file has no certificate authority (ca)",
        ),
        (
            "must use them both",
            "The file has one of cert and key, and needs both",
        ),
        ("proxy auth file", OTHER_PASSWORD),
    ];
    if let Some((_, words)) = known.iter().find(|(s, _)| said.contains(s)) {
        return Fault::say(*words);
    }
    match line_number(&said) {
        Some(n) if said.contains("invalid secret") => {
            Fault::say(format!("The key on line {n} is not a valid one"))
        }
        Some(n) => Fault::say(format!("NetworkManager does not understand line {n}")),
        None => Fault::say("NetworkManager could not read this file"),
    }
}

const OTHER_PASSWORD: &str =
    "The file wants a proxy's password to be read from another file. That is not done here";

/// `… (line 7)` or `…:7.`
fn line_number(said: &str) -> Option<u32> {
    let said = said.trim_end().trim_end_matches(['.', ')']);
    let at = said.rfind([' ', ':'])?;
    said[at + 1..].parse().ok()
}

// ── What the importer made of it ──────────────────────────────────────────────

fn texts(value: &OwnedValue) -> Vec<String> {
    value
        .try_clone()
        .ok()
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
}

fn data(settings: &Settings) -> HashMap<String, String> {
    settings
        .get("vpn")
        .and_then(|vpn| vpn.get("data")?.try_clone().ok())
        .and_then(|v| HashMap::try_from(v).ok())
        .unwrap_or_default()
}

/// The WireGuard servers: `wireguard.peers`.
fn peers(settings: &Settings) -> Vec<HashMap<String, OwnedValue>> {
    settings
        .get("wireguard")
        .and_then(|wg| wg.get("peers")?.try_clone().ok())
        .and_then(|v| Vec::try_from(v).ok())
        .unwrap_or_default()
}

fn understand(
    kind: Kind,
    name: String,
    text: &str,
    path: &Path,
    imported: Imported,
) -> Result<VpnFile, Fault> {
    let Imported {
        mut settings,
        files,
    } = imported;
    let is = settings
        .get("connection")
        .and_then(|c| c.get("type"))
        .and_then(dbus::as_string);
    let expected = match kind {
        Kind::WireGuard => "wireguard",
        Kind::OpenVpn => "vpn",
    };
    // The plugins leave it to NetworkManager.
    if !settings.contains_key(expected) || is.is_some_and(|is| is != expected) {
        return Err(Fault::say("NetworkManager could not read this file"));
    }
    let (commands, mut ignored) = left_out(kind, text);
    match kind {
        Kind::WireGuard => {
            if own_table_out(&mut settings) {
                ignored.push("Table".into());
            }
        }
        Kind::OpenVpn => plain_adapter(&mut settings)?,
    }
    let traffic = match kind {
        Kind::WireGuard => wireguard(&settings)?,
        // NetworkManager's plugin leaves it at that, whatever the file says.
        Kind::OpenVpn => Traffic::AllAsServed,
    };
    let (dns, domains) = name_servers(&settings);
    // NetworkManager asks them for every name when all traffic goes there.
    let dns_for = match traffic {
        Traffic::Only(_) | Traffic::Nothing => domains,
        _ => Vec::new(),
    };
    let all: Vec<String> = stored_servers(&settings);
    let servers = servers(&settings);
    // One that reads as another than it is.
    if all.iter().any(|s| clean(s, LONGEST_SERVER) != *s) {
        return Err(Fault::say("The name of its server is not one"));
    }
    if servers.is_empty() {
        return Err(Fault::say("The file does not name a server"));
    }
    let beside = match kind {
        Kind::WireGuard => Vec::new(),
        Kind::OpenVpn => beside(&settings, &files, path)?,
    };
    Ok(VpnFile {
        name,
        kind,
        servers,
        traffic,
        dns,
        dns_for,
        commands,
        ignored,
        beside,
        settings,
        files,
    })
}

/// An adapter's routes in a table of their own do nothing without the rules
/// that `wg-quick` or a command would make. In the main one they are what
/// the file asks for, and what is shown.
fn own_table_out(settings: &mut Settings) -> bool {
    let mut out = false;
    for family in ["ipv4", "ipv6"] {
        let ip = settings.get_mut(family);
        out |= ip.is_some_and(|ip| ip.remove("route-table").is_some());
    }
    out
}

/// The kind of adapter from the file, and not its name: a firewall may trust
/// that of another one.
fn plain_adapter(settings: &mut Settings) -> Result<(), Fault> {
    let mut data = data(settings);
    let unsafe_cipher = |key: &str| {
        let value = data.get(key).map_or("", String::as_str);
        value.split(':').any(|c| c.eq_ignore_ascii_case("none"))
    };
    if ["cipher", "data-ciphers", "data-ciphers-fallback"]
        .iter()
        .any(|k| unsafe_cipher(k))
    {
        return Err(Fault::say(
            "The file turns encryption off, so others could read what goes through it",
        ));
    }
    let Some(dev) = data.get("dev") else {
        return Ok(());
    };
    let tap = match data.get("dev-type") {
        Some(kind) => kind == "tap",
        None => dev.starts_with("tap"),
    };
    data.insert("dev".into(), if tap { "tap" } else { "tun" }.into());
    let data = owned(Value::from(data))
        .map_err(|_| Fault::say("NetworkManager could not read this file"))?;
    settings
        .entry("vpn".into())
        .or_default()
        .insert("data".into(), data);
    Ok(())
}

/// The name servers, and the domains they are for.
fn name_servers(settings: &Settings) -> (Vec<String>, Vec<String>) {
    let mut dns = Vec::new();
    let mut domains: Vec<String> = Vec::new();
    let mut for_all = false;
    for family in ["ipv4", "ipv6"] {
        let Some(ip) = settings.get(family) else {
            continue;
        };
        let here = ip.get("dns-data").map(texts).unwrap_or_default();
        if !here.is_empty() {
            let search = ip.get("dns-search").map(texts).unwrap_or_default();
            for_all |= search.is_empty() || search.iter().any(|s| s == "~" || s == "~.");
            for domain in search {
                let domain = clean(domain.trim_start_matches('~'), 253);
                if !domain.is_empty() && !domains.contains(&domain) {
                    domains.push(domain);
                }
            }
        }
        dns.extend(here.iter().map(|s| clean(s, 60)));
    }
    if for_all {
        domains.clear();
    }
    (dns, domains)
}

fn wireguard(settings: &Settings) -> Result<Traffic, Fault> {
    let wg = settings.get("wireguard");
    let key = wg.and_then(|w| w.get("private-key"));
    if key.and_then(dbus::as_string).is_none_or(|k| k.is_empty()) {
        return Err(Fault::say("The file has no private key"));
    }
    let peers = peers(settings);
    let routes = wg
        .and_then(|w| w.get("peer-routes"))
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(true);
    let mut to: Vec<String> = Vec::new();
    if routes {
        let all = peers
            .iter()
            .flat_map(|p| p.get("allowed-ips").map(texts).unwrap_or_default());
        // Without an address of its kind, its traffic goes another way.
        to.extend(all.filter(|net| has_family(settings, net.contains(':'))));
    }
    // The kernel sends an address's whole network there too.
    for net in own_networks(settings) {
        if !to.iter().any(|t| covers(t, &net)) {
            to.push(net);
        }
    }
    Ok(if to.is_empty() {
        Traffic::Nothing
    } else {
        traffic_to(to)
    })
}

/// It has addresses for IPv6, or for IPv4.
fn has_family(settings: &Settings, v6: bool) -> bool {
    let ip = settings.get(if v6 { "ipv6" } else { "ipv4" });
    let method = ip.and_then(|ip| ip.get("method")).and_then(dbus::as_string);
    !matches!(method.as_deref(), None | Some("disabled" | "ignore"))
}

/// The networks around its own addresses. One that is alone has none.
fn own_networks(settings: &Settings) -> Vec<String> {
    let mut nets = Vec::new();
    for family in ["ipv4", "ipv6"] {
        let all = settings.get(family).and_then(|ip| ip.get("address-data"));
        let all = all.and_then(|v| v.try_clone().ok());
        let all = all.and_then(|v| Vec::<HashMap<String, OwnedValue>>::try_from(v).ok());
        for one in all.unwrap_or_default() {
            let at = one.get("address").and_then(dbus::as_string);
            let len = one.get("prefix").and_then(|v| v.downcast_ref::<u32>().ok());
            let (Some(at), Some(len)) = (at, len) else {
                continue;
            };
            let net = parse_net(&format!("{at}/{len}"));
            nets.extend(
                net.filter(|n| n.2 < n.1)
                    .map(|(bits, width, len)| match width {
                        32 => format!("{}/{len}", Ipv4Addr::from_bits(bits as u32)),
                        _ => format!("{}/{len}", Ipv6Addr::from_bits(bits)),
                    }),
            );
        }
    }
    nets
}

/// `10.0.0.7/8`: the first address, how many bits one has, and the length.
fn parse_net(net: &str) -> Option<(u128, u32, u32)> {
    let (ip, len) = net.split_once('/').unwrap_or((net, "128"));
    let (bits, width) = match ip.parse().ok()? {
        std::net::IpAddr::V4(ip) => (u128::from(ip.to_bits()), 32),
        std::net::IpAddr::V6(ip) => (ip.to_bits(), 128),
    };
    let len = len.parse::<u32>().unwrap_or(width).min(width);
    Some((bits & !last_bits(width - len), width, len))
}

fn last_bits(n: u32) -> u128 {
    1u128.checked_shl(n).map_or(u128::MAX, |b| b - 1)
}

fn covers(net: &str, other: &str) -> bool {
    match (parse_net(net), parse_net(other)) {
        (Some((a, wa, la)), Some((b, wb, lb))) => {
            wa == wb && la <= lb && b & !last_bits(wa - la) == a
        }
        _ => false,
    }
}

/// The share of a family's addresses that `nets` cover, whatever pieces they
/// come in: everything in halves is still everything.
fn share(mut nets: Vec<(u128, u32)>, bits: u32) -> f64 {
    let last = |(at, len): (u128, u32)| {
        let host = last_bits(bits - len.min(bits));
        (at & !host, at | host)
    };
    nets.sort_by_key(|&net| last(net));
    let (mut covered, mut next) = (0.0, 0u128);
    for net in nets {
        let (from, to) = last(net);
        let from = from.max(next);
        if to >= from {
            covered += (to - from) as f64 + 1.0;
            next = to.saturating_add(1);
        }
    }
    covered / 2f64.powi(bits as i32)
}

fn traffic_to(to: Vec<String>) -> Traffic {
    let (mut v4, mut v6) = (Vec::new(), Vec::new());
    for (at, width, len) in to.iter().filter_map(|net| parse_net(net)) {
        if width == 32 {
            v4.push((at, len));
        } else {
            v6.push((at, len));
        }
    }
    let (v4, v6) = (share(v4, 32), share(v6, 128));
    if v4 >= 1.0 && v6 >= 0.1 {
        Traffic::All
    } else if v4 >= 1.0 {
        Traffic::AllButV6
    } else if v4 >= 0.5 {
        Traffic::Most
    } else {
        Traffic::Only(to.iter().map(|s| clean(s, 60)).collect())
    }
}

/// The servers of a VPN's settings, to show, and what is between.
pub(super) fn servers(settings: &Settings) -> Vec<String> {
    let mut all = stored_servers(settings);
    all.iter_mut().for_each(|s| *s = clean(s, LONGEST_SERVER));
    let data = data(settings);
    if let Some(proxy) = data.get("proxy-server") {
        let port = data.get("proxy-port").map_or("", String::as_str);
        all.push(clean(&format!("all through the proxy {proxy}:{port}"), 300));
    }
    all
}

/// A name has 253 characters, and a port and a protocol follow.
const LONGEST_SERVER: usize = 270;

fn stored_servers(settings: &Settings) -> Vec<String> {
    let peers = peers(settings);
    let endpoints = peers
        .iter()
        .filter_map(|p| p.get("endpoint").and_then(dbus::as_string));
    let data = data(settings);
    let remotes = data.get("remote").map_or("", String::as_str);
    let remotes = remotes.split([',', ' ']).filter(|s| !s.is_empty());
    endpoints.chain(remotes.map(str::to_string)).collect()
}

/// `\ooo` and `\\`, as the plugin writes a path that is not plain text.
fn unescape(text: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let from = text.as_bytes();
    let mut out = Vec::with_capacity(from.len());
    let mut at = 0;
    while at < from.len() {
        let octal = from.get(at + 1..at + 4).filter(|d| {
            from[at] == b'\\' && d[0] <= b'3' && d.iter().all(|c| (b'0'..=b'7').contains(c))
        });
        if let Some(d) = octal {
            out.push((d[0] - b'0') << 6 | (d[1] - b'0') << 3 | (d[2] - b'0'));
            at += 4;
        } else if from[at] == b'\\' && from.get(at + 1) == Some(&b'\\') {
            out.push(b'\\');
            at += 2;
        } else {
            out.push(from[at]);
            at += 1;
        }
    }
    std::ffi::OsString::from_vec(out).into()
}

/// The files that the VPN reads beside its own, all in the folder of the
/// file at `path` or below it.
fn beside(settings: &Settings, files: &[KeyFile], path: &Path) -> Result<Vec<String>, Fault> {
    let data = data(settings);
    if data.contains_key("http-proxy-username") {
        return Err(Fault::say(OTHER_PASSWORD));
    }
    if data.contains_key("crl-verify-dir") {
        return Err(Fault::say(
            "It uses a folder of withdrawn certificates (crl-verify), which NetworkManager cannot",
        ));
    }
    // The plugin reads this one in a way of its own.
    if data
        .get("crl-verify-file")
        .is_some_and(|f| f.contains('\\'))
    {
        return Err(Fault::say("The file cannot be read"));
    }
    let folder = folder_of(path)?;
    let mut names = Vec::new();
    for value in data.values().filter(|v| v.starts_with('/')) {
        let at = unescape(value);
        if files.iter().any(|f| f.at == at) {
            continue;
        }
        let shown = in_folder(&at, &folder)?;
        if !names.contains(&shown) {
            names.push(shown);
        }
    }
    names.sort();
    Ok(names)
}

fn folder_of(path: &Path) -> Result<PathBuf, Fault> {
    let folder = path.parent().and_then(|p| p.canonicalize().ok());
    folder.ok_or_else(|| Fault::say("The file cannot be read"))
}

/// The name of the file at `at`, when it is in `folder`.
fn in_folder(at: &Path, folder: &Path) -> Result<String, Fault> {
    let shown = clean(&at.file_name().unwrap_or_default().to_string_lossy(), 60);
    let real = at
        .canonicalize()
        .map_err(|_| Fault::say(format!("It needs {shown}, which is not in the same folder")))?;
    let inside = real.strip_prefix(folder).is_ok_and(|rest| {
        let hidden = |c: std::path::Component| c.as_os_str().to_string_lossy().starts_with('.');
        !rest.components().any(hidden)
    });
    if !inside {
        return Err(Fault::say(format!(
            "It wants to read {shown} outside of its own folder. Put both in one folder if that is right"
        )));
    }
    Ok(shown)
}

// ── Adding ────────────────────────────────────────────────────────────────────

/// Save it as `name`, for this user alone. It does not connect. Blocking.
pub fn add(file: &VpnFile, name: &str) -> Result<(), Fault> {
    let login = posture_base_core::user::current().unwrap_or_default();
    let keys = posture_base_core::paths::home()
        .map(|home| {
            let set = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
            set.filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".local/share"))
        })
        .map(|data| data.join(KEYS))
        .ok_or_else(|| Fault::say("There is no home folder to keep the keys in"))?;
    let conn = dbus::system().map_err(|_| Fault::say("NetworkManager does not answer"))?;
    add_on(&conn, file, name, &login, &keys)
}

fn add_on(
    conn: &Connection,
    file: &VpnFile,
    name: &str,
    login: &str,
    keys: &Path,
) -> Result<(), Fault> {
    let refused = |_: String| Fault::say("NetworkManager refused the settings");
    if login.is_empty() {
        return Err(Fault::say("This computer does not say who you are"));
    }
    let uuid = uuid().ok_or_else(|| Fault::say("The VPN could not be saved"))?;
    let mut settings = copy_of(&file.settings).map_err(refused)?;
    let mut set = |section: &str, key: &str, value: Value| -> Result<(), Fault> {
        let value = owned(value).map_err(refused)?;
        settings
            .entry(section.into())
            .or_default()
            .insert(key.into(), value);
        Ok(())
    };
    let is = match file.kind {
        Kind::WireGuard => "wireguard",
        Kind::OpenVpn => "vpn",
    };
    set("connection", "type", Value::from(is))?;
    set("connection", "id", Value::from(name))?;
    set("connection", "uuid", Value::from(uuid.as_str()))?;
    set("connection", "autoconnect", Value::from(false))?;
    let me = vec![format!("user:{login}:")];
    set("connection", "permissions", Value::from(me))?;
    if file.kind == Kind::WireGuard {
        let adapter = adapter_name(name, &adapters(conn));
        set("connection", "interface-name", Value::from(adapter))?;
    }

    let mut written = Written(Vec::new());
    if !file.files.is_empty() {
        let mut data = data(&file.settings);
        let failed = |e: std::io::Error| {
            log::warn!("network: a VPN's keys: {}", e.kind());
            Fault::say("The keys could not be saved in your home folder")
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(keys)
            .map_err(failed)?;
        for (n, key) in file.files.iter().enumerate() {
            let at = keys.join(format!("{uuid}-{n}.pem"));
            private_file(&at, &key.contents).map_err(failed)?;
            written.0.push(at.clone());
            for value in data.values_mut() {
                if value.starts_with('/') && unescape(value) == key.at {
                    *value = at.to_string_lossy().replace('\\', "\\\\");
                }
            }
        }
        set("vpn", "data", Value::from(data))?;
    }
    let none: HashMap<&str, Value> = HashMap::new();
    nm::proxy(conn, nm::SETTINGS_PATH, nm::IFACE_SETTINGS)
        .map_err(refused)?
        .call::<_, _, (OwnedObjectPath, HashMap<String, OwnedValue>)>(
            "AddConnection2",
            &(settings, ADD_FLAGS, none),
        )
        .map_err(|e| not_saved(&e))?;
    written.0.clear();
    Ok(())
}

/// Files that go again unless what names them was saved.
struct Written(Vec<PathBuf>);

impl Drop for Written {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// NetworkManager's error begins with the name of the setting that it did not
/// like. What follows may have its value.
fn not_saved(error: &zbus::Error) -> Fault {
    let zbus::Error::MethodError(name, message, _) = error else {
        return Fault::say("NetworkManager does not answer");
    };
    if name.ends_with("PermissionDenied") || name.ends_with("NotAuthorized") {
        return Fault::say("You may not add networks on this computer");
    }
    let message = message.as_deref().unwrap_or_default();
    let setting = message.split(':').next().unwrap_or_default();
    let is_name = message.contains(':')
        && setting.contains('.')
        && setting.len() < 50
        && setting
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'));
    if is_name {
        Fault::say(format!("NetworkManager refused a setting ({setting})"))
    } else {
        Fault::say("NetworkManager refused the settings")
    }
}

fn uuid() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid").ok()?;
    let id = id.trim().to_string();
    is_uuid(&id).then_some(id)
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A new file that only the user can read.
fn private_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents)
}

/// The adapters there are, and those that saved connections make.
fn adapters(conn: &Connection) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let of = |s: &Settings| dbus::as_string(s.get("connection")?.get("interface-name")?);
    names.extend(nm::all_settings(conn).iter().filter_map(|(_, s)| of(s)));
    names
}

/// The adapter of a WireGuard VPN, from its name. Never one that is taken: a
/// file called `wlan0.conf` gets no say in it.
fn adapter_name(vpn: &str, taken: &[String]) -> String {
    /// The kernel takes 15 bytes. Two are for a number.
    const LONGEST: usize = 13;
    let plain = vpn.to_ascii_lowercase();
    let plain: String = plain
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(LONGEST - 3)
        .collect();
    let base = if plain.is_empty() {
        "wg-vpn".to_string()
    } else if plain.starts_with("wg") {
        plain
    } else {
        format!("wg-{plain}")
    };
    let free = |name: &String| !taken.contains(name);
    std::iter::once(base.clone())
        .chain((2..100).map(|n| format!("{base}{n}")))
        .find(free)
        .unwrap_or(base)
}

// ── Removing ──────────────────────────────────────────────────────────────────

/// Remove the keys that [`add`] kept for the connection `uuid`, wherever its
/// settings say they are. Only files with its name on them.
pub(super) fn forget_keys(settings: &Settings, uuid: &str) {
    if !is_uuid(uuid) {
        return;
    }
    for at in data(settings).values().filter(|v| v.starts_with('/')) {
        let at = unescape(at);
        let ours = at.parent().is_some_and(|p| p.ends_with(KEYS))
            && at
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&format!("{uuid}-")));
        if ours && let Err(e) = std::fs::remove_file(&at) {
            log::warn!("network: a VPN's key stays: {}", e.kind());
        }
    }
}

#[cfg(test)]
mod tests;
