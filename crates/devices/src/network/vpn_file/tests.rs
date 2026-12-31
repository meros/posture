//! The keys here are made up: 32 times the same byte.

use std::sync::{Arc, Mutex};

use super::importer::import_with;
use super::*;

const PRIVATE: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
const PUBLIC: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";
const SHARED: &str = "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=";

/// A folder of one test, gone when it ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("posture-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Dir(path.canonicalize().unwrap())
    }

    fn put(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn office() -> String {
    format!(
        "[Interface]\nPrivateKey = {PRIVATE}\nAddress = 10.8.0.2/24\nDNS = 10.8.0.1\n\
         PostUp = iptables -I OUTPUT ! -o %i -j REJECT\n\
         PreDown = wg set %i peer {PUBLIC} remove\n\n\
         [Peer]\nPublicKey = {PUBLIC}\nPresharedKey = {SHARED}\n\
         Endpoint = vpn.example.org:51820\nAllowedIPs = 10.0.0.0/8, 192.0.2.0/24\n"
    )
}

/// NetworkManager's importer, when this computer has it. The virtual machine
/// of nix/vpn-test.nix always does.
fn has_nmcli() -> bool {
    let there = Command::new("nmcli")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !there {
        eprintln!("no nmcli here: left to nix/vpn-test.nix");
    }
    there
}

use std::process::Command;

fn fault(read: Result<VpnFile, Fault>) -> Fault {
    read.err().expect("a fault")
}

fn no_secret(text: &str) {
    for secret in [PRIVATE, SHARED] {
        assert!(!text.contains(secret), "a key in {text:?}");
    }
}

/// It has no `Debug` for `expect`.
fn read_well(file: Result<VpnFile, Fault>) -> VpnFile {
    file.unwrap_or_else(|fault| panic!("{fault:?}"))
}

#[test]
fn a_wireguard_file_says_what_is_in_it() {
    if !has_nmcli() {
        return;
    }
    let dir = Dir::new("wg-look");
    // No name that the importer itself would take.
    let path = dir.put("Example Office (2).conf", &office());
    let file = read_well(look(&path));
    assert_eq!(file.name, "Example Office (2)");
    assert_eq!(file.kind, Kind::WireGuard);
    assert_eq!(file.servers, ["vpn.example.org:51820"]);
    let only = ["10.0.0.0/8", "192.0.2.0/24"].map(String::from);
    assert_eq!(file.traffic, Traffic::Only(only.into()));
    assert_eq!(file.dns, ["10.8.0.1"]);
    assert_eq!(file.dns_words(), "10.8.0.1, for every name");
    assert_eq!(
        file.commands,
        [
            "PostUp = iptables -I OUTPUT ! -o %i -j REJECT",
            "PreDown = wg set %i peer … remove"
        ]
    );
    let settings = format!("{:?}", file.settings);
    assert!(settings.contains(PRIVATE), "NetworkManager gets the key");
    assert!(!settings.contains("iptables"), "and no command");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn a_broken_wireguard_file_says_what_is_wrong() {
    if !has_nmcli() {
        return;
    }
    let dir = Dir::new("wg-broken");
    let of = |text: &str| fault(look(&dir.put("a.conf", text))).words().to_string();
    let office = office();
    for (text, words) in [
        (
            office.replace(PRIVATE, "hunter22"),
            "The key on line 2 is not a valid one",
        ),
        (
            office.replace("Endpoint", "Entpoint"),
            "NetworkManager does not understand line 11",
        ),
        (
            office.replace("10.8.0.2/24", "10.8.0.299"),
            "NetworkManager does not understand line 3",
        ),
        (
            office.replace("PrivateKey", "#"),
            "The file has no private key",
        ),
        (
            office[..office.find("[Peer]").unwrap()].to_string(),
            "The file does not name a server",
        ),
    ] {
        let said = of(&text);
        assert_eq!(said, words);
        no_secret(&said);
    }
}

#[test]
fn what_is_no_vpn_file_is_refused_unread() {
    fn never(_: Kind, _: &Path, _: &Folder) -> Result<Imported, Failed> {
        panic!("the importer is not asked")
    }
    let dir = Dir::new("no-vpn");
    let of = |path: &Path| fault(look_with(path, never)).words().to_string();
    assert_eq!(
        of(&dir.put("a.conf", "[Desktop Entry]\nExec = x\n")),
        "This is neither a WireGuard nor an OpenVPN file"
    );
    assert_eq!(of(&dir.put("b.conf", "")), "The file is empty");
    assert_eq!(of(&dir.0), "The file cannot be read");
    assert_eq!(of(&dir.0.join("none")), "The file cannot be read");
    let long = "#".repeat(LARGEST as usize + 1);
    assert_eq!(
        of(&dir.put("c.conf", &long)),
        "The file is too large for a VPN file"
    );
}

const OPENVPN: &str = "client\ndev tun\nremote vpn.example.org 1194 udp\n\
    remote 203.0.113.7 443 tcp\nauth-user-pass\nredirect-gateway def1\n\
    script-security 2\nup \"/tmp/x.sh a b\"\n--down /tmp/y.sh\n\
    <ca>\n-----BEGIN CERTIFICATE-----\nup in-here\n-----END CERTIFICATE-----\n</ca>\n\
    dhcp-option DNS 10.8.0.1\n";

#[test]
fn openvpn_commands_are_found_and_a_certificate_is_not_one() {
    assert_eq!(kind_of(OPENVPN), Some(Kind::OpenVpn));
    let (commands, ignored) = left_out(Kind::OpenVpn, OPENVPN);
    assert_eq!(commands, ["up \"/tmp/x.sh a b\"", "--down /tmp/y.sh"]);
    assert_eq!(ignored, ["redirect-gateway", "dhcp-option"]);
}

#[test]
fn a_line_to_show_hides_keys_and_what_turns_text_around() {
    let line = format!("PostUp = echo {PRIVATE}\u{202e} \u{7}| tee x");
    assert_eq!(shown_line(&line), "PostUp = echo … | tee x");
    let long = shown_line(&"up ".repeat(100));
    assert_eq!(long.chars().count(), LONGEST_LINE);
    let slash = format!("up x /{}", &PRIVATE[1..]);
    assert_eq!(shown_line(&slash), "up x …");
    for line in [
        "up curl -u user:hunter22",
        "up x --password hunter22",
        "up x TOKEN=hunter22",
        "up x https://a:hunter22@example.org",
    ] {
        assert!(!shown_line(line).contains("hunter22"), "{line}");
    }
    // A path is long too, and is what one wants to see.
    let path = "up /home/example/a/very/long/folder/name/script.sh";
    assert_eq!(shown_line(path), path);
}

/// The plugin's settings for `data`.
fn openvpn(data: &[(&str, &str)]) -> Settings {
    let data: HashMap<String, String> = data
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let section = |entries: Vec<(&str, Value)>| {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), owned(v).unwrap()))
            .collect::<HashMap<_, _>>()
    };
    HashMap::from([
        (
            "connection".to_string(),
            section(vec![
                ("type", "vpn".into()),
                ("id", "x".into()),
                ("uuid", "of-the-file".into()),
            ]),
        ),
        (
            "vpn".to_string(),
            section(vec![
                (
                    "service-type",
                    "org.freedesktop.NetworkManager.openvpn".into(),
                ),
                ("data", Value::from(data)),
            ]),
        ),
    ])
}

fn understood(path: &Path, data: &[(&str, &str)]) -> Result<VpnFile, Fault> {
    let imported = Imported {
        settings: openvpn(data),
        files: Vec::new(),
    };
    understand(Kind::OpenVpn, "Office".into(), OPENVPN, path, imported)
}

#[test]
fn a_file_may_name_files_in_its_own_folder_only() {
    let dir = Dir::new("beside");
    let path = dir.put("in/office.ovpn", OPENVPN);
    let ca = dir.put("in/keys/ca.crt", "x");
    let hidden = dir.put("in/.ssh/id_example", "x");
    let outside = dir.put("secret.key", "x");
    let link = dir.0.join("in/link.key");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let with = |at: &Path| {
        let at = at.to_str().unwrap();
        understood(&path, &[("remote", "vpn.example.org:1194"), ("ca", at)])
    };
    assert_eq!(read_well(with(&ca)).beside, ["ca.crt"]);
    for at in [
        &outside,
        &link,
        &hidden,
        &dir.0.join("in/../secret.key"),
        Path::new("/dev/zero"),
    ] {
        let said = fault(with(at));
        assert!(said.words().contains("outside of its own folder"), "{at:?}");
    }
    let missing = fault(with(&dir.0.join("in/gone.crt")));
    assert_eq!(
        missing.words(),
        "It needs gone.crt, which is not in the same folder"
    );
}

#[test]
fn a_file_is_refused_before_the_importer_opens_what_it_names() {
    fn never(_: Kind, _: &Path, _: &Folder) -> Result<Imported, Failed> {
        panic!("the importer is not asked")
    }
    let dir = Dir::new("before");
    dir.put("secret.key", "x");
    let of = |line: &str| {
        let path = dir.put("in/a.ovpn", &format!("client\nremote x\n{line}\n"));
        fault(look_with(&path, never)).words().to_string()
    };
    for line in [
        "ca ../secret.key",
        "--key '../secret.key'",
        "crl-verify \"/dev/zero\"",
    ] {
        assert!(of(line).contains("outside of its own folder"), "{line}");
    }
    assert_eq!(
        of("http-proxy proxy.example 80 /etc/hostname"),
        OTHER_PASSWORD
    );
}

#[test]
fn what_openvpn_would_do_beside_the_server_is_said_or_refused() {
    let dir = Dir::new("ovpn-more");
    let path = dir.put("office.ovpn", OPENVPN);
    let remote = ("remote", "vpn.example.org:1194");
    let of = |more: &[(&str, &str)]| understood(&path, &[&[remote], more].concat());
    let file = read_well(of(&[
        ("proxy-server", "203.0.113.66"),
        ("proxy-port", "8080"),
        ("dev", "tailscale0"),
        ("dev-type", "tun"),
    ]));
    let servers = [
        "vpn.example.org:1194",
        "all through the proxy 203.0.113.66:8080",
    ];
    assert_eq!(file.servers, servers);
    assert_eq!(data(&file.settings)["dev"], "tun");
    assert_eq!(file.traffic, Traffic::AllAsServed);
    let tap = read_well(of(&[("dev", "tapoffice")]));
    assert_eq!(data(&tap.settings)["dev"], "tap");
    for bad in [
        ("data-ciphers", "AES-256-GCM:none"),
        ("crl-verify-dir", "/x"),
        ("crl-verify-file", r"/x/\.\./y"),
        ("remote", "vpn.example.org\u{202e}"),
    ] {
        fault(of(&[bad]));
    }
}

/// A WireGuard VPN with these addresses, as the importer gives it.
fn wireguard_with(
    addresses: &[(&str, u32)],
    allowed: &[&str],
    more: &[(&str, &str, Value)],
) -> Settings {
    let mut settings = Settings::new();
    let mut set = |section: &str, key: &str, value: Value| {
        let value = owned(value).unwrap();
        settings
            .entry(section.into())
            .or_default()
            .insert(key.into(), value);
    };
    for (family, v6) in [("ipv4", false), ("ipv6", true)] {
        let mine = addresses.iter().filter(|(a, _)| a.contains(':') == v6);
        let mine: Vec<_> = mine
            .map(|(a, len)| {
                HashMap::from([("address", Value::from(*a)), ("prefix", Value::from(*len))])
            })
            .collect();
        set(
            family,
            "method",
            if mine.is_empty() {
                "disabled"
            } else {
                "manual"
            }
            .into(),
        );
        set(family, "address-data", mine.into());
    }
    let peer = HashMap::from([
        ("allowed-ips", Value::from(allowed.to_vec())),
        ("endpoint", "vpn.example.org:51820".into()),
    ]);
    set("wireguard", "private-key", PRIVATE.into());
    set("wireguard", "peers", vec![peer].into());
    for (section, key, value) in more {
        set(section, key, value.try_clone().unwrap());
    }
    settings
}

#[test]
fn the_traffic_is_what_the_routes_will_be() {
    let of = |addresses: &[(&str, u32)], allowed: &[&str], more: &[(&str, &str, Value)]| {
        wireguard(&wireguard_with(addresses, allowed, more))
            .ok()
            .unwrap()
    };
    let all = ["0.0.0.0/0", "::/0"];
    let (v4, v6) = (("10.9.0.2", 24), ("2001:db8::2", 64));
    assert_eq!(of(&[v4, v6], &all, &[]), Traffic::All);
    assert_eq!(
        of(&[v4], &all, &[]),
        Traffic::AllButV6,
        "it has no IPv6 address"
    );
    // `Table = off`, and an address that takes most of the world.
    let off = [("wireguard", "peer-routes", Value::from(false))];
    assert_eq!(of(&[("10.9.0.2", 32)], &all, &off), Traffic::Nothing);
    let wide = [("130.0.0.1", 1), ("64.0.0.1", 2)];
    assert_eq!(of(&wide, &all, &off), Traffic::Most);
    let only = |to: &[&str]| Traffic::Only(to.iter().map(|s| s.to_string()).collect());
    assert_eq!(of(&[v4], &["10.0.0.0/8"], &[]), only(&["10.0.0.0/8"]));
    let more = only(&["192.0.2.0/24", "10.9.0.0/24"]);
    assert_eq!(of(&[v4], &["192.0.2.0/24"], &[]), more);
}

#[test]
fn a_table_of_its_own_is_left_out_and_domains_are_shown() {
    let more = [
        ("ipv4", "route-table", Value::from(1234u32)),
        ("ipv4", "dns-data", Value::from(vec!["192.0.2.53"])),
        (
            "ipv4",
            "dns-search",
            Value::from(vec!["~example.com", "bank.example"]),
        ),
    ];
    let of = |allowed: &str| {
        let imported = Imported {
            settings: wireguard_with(&[("10.9.0.2", 24)], &[allowed], &more),
            files: Vec::new(),
        };
        let path = Path::new("/x");
        read_well(understand(
            Kind::WireGuard,
            "x".into(),
            &office(),
            path,
            imported,
        ))
    };
    let file = of("10.0.0.0/8");
    assert_eq!(file.ignored, ["Table"]);
    assert!(!file.settings["ipv4"].contains_key("route-table"));
    assert_eq!(
        file.dns_words(),
        "192.0.2.53, for example.com, bank.example"
    );
    let every = "192.0.2.53, for every name";
    assert_eq!(
        of("0.0.0.0/0").dns_words(),
        every,
        "as NetworkManager does then"
    );
}

#[test]
fn a_password_from_another_file_is_never_kept() {
    let dir = Dir::new("proxy");
    let path = dir.put("office.ovpn", OPENVPN);
    let data = [
        ("remote", "vpn.example.org"),
        ("http-proxy-username", "first line of somebody's file"),
    ];
    let said = fault(understood(&path, &data));
    assert_eq!(said.words(), OTHER_PASSWORD);
}

#[test]
fn the_importers_words_are_not_repeated() {
    let said = |s: &str| why(Kind::OpenVpn, Failed::Said(s.into()));
    for (theirs, ours) in [
        (
            "Error: failed to import '/home/x/a.ovpn': configuration error: invalid 1th argument to “hunter22” (line 7).",
            "NetworkManager does not understand line 7",
        ),
        (
            "Error: failed to import 'a': The file to import wasn’t a valid OpenVPN configuration (no remote).",
            "The file does not name a server",
        ),
        ("hunter22", "NetworkManager could not read this file"),
    ] {
        assert_eq!(said(theirs).words(), ours);
    }
    let missing = "Error: failed to find VPN plugin for openvpn.";
    assert_eq!(said(missing), Fault::NoOpenVpn);
}

#[test]
fn a_range_in_pieces_is_still_everything() {
    let of = |nets: &[&str]| traffic_to(nets.iter().map(|s| s.to_string()).collect());
    assert_eq!(of(&["0.0.0.0/0", "::/0"]), Traffic::All);
    assert_eq!(of(&["0.0.0.0/0"]), Traffic::AllButV6);
    assert_eq!(of(&["128.0.0.0/1", "0.0.0.0/1", "::/0"]), Traffic::All);
    let quarters = ["0.0.0.0/2", "64.0.0.0/2", "128.0.0.0/2", "192.0.0.0/2"];
    assert_eq!(of(&quarters), Traffic::AllButV6);
    assert_eq!(of(&["128.0.0.0/1", "0.0.0.0/2", "::/0"]), Traffic::Most);
    // Twice the same is not twice as much.
    let net = "10.0.0.0/8";
    assert_eq!(
        of(&[net, net, "10.1.0.0/16"]).words(),
        "Only for: 10.0.0.0/8, 10.0.0.0/8, 10.1.0.0/16"
    );
    assert_eq!(of(&["2001:db8::/32"]).words(), "Only for: 2001:db8::/32");
}

#[test]
fn a_file_does_not_choose_its_adapter() {
    let taken = ["wlan0", "wg-office"].map(String::from);
    let of = |name: &str| adapter_name(name, &taken);
    assert_eq!(of("wlan0"), "wg-wlan0");
    assert_eq!(of("Office"), "wg-office2");
    assert_eq!(of("wg0"), "wg0");
    assert_eq!(of("../../etc"), "wg-etc");
    assert_eq!(of("Ögon"), "wg-gon");
    assert_eq!(of("東京"), "wg-vpn");
    assert!(of("a very long name for a network").len() <= 15);
}

#[test]
fn a_path_that_is_not_plain_text_is_read_back() {
    assert_eq!(unescape(r"/a\\b/\303\245"), Path::new(r"/a\b/å"));
    assert_eq!(unescape(r"/a\9\1"), Path::new(r"/a\9\1"));
}

// ── The importer's place ─────────────────────────────────────────────────────

/// A program in the importer's place.
fn script(dir: &Dir, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.put("nmcli", &format!("#!/bin/sh\n{body}\n"));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn an_importer_that_fails_is_heard_and_leaves_nothing() {
    let dir = Dir::new("importer");
    let nmcli = script(
        &dir,
        "echo \"$DBUS_SYSTEM_BUS_ADDRESS $HOME $(ulimit -c) $*\" >&2; exit 1",
    );
    let folder = Folder::new().unwrap();
    let at = folder.path().to_path_buf();
    let failed = import_with(
        nmcli.to_str().unwrap(),
        Kind::OpenVpn,
        Path::new("/x/a b.ovpn"),
        &folder,
    );
    let Err(Failed::Said(said)) = failed else {
        panic!("it says why")
    };
    let folder_name = at.to_str().unwrap();
    // Not the system's bus, and not the user's home.
    assert!(said.starts_with(&format!("unix:path={folder_name}/bus {folder_name}/home ")));
    assert!(said.contains("connection import type openvpn file /x/a b.ovpn"));
    drop(folder);
    assert!(!at.exists());

    let folder = Folder::new().unwrap();
    let none = import_with("/none/nmcli", Kind::OpenVpn, Path::new("/x"), &folder);
    assert!(matches!(none, Err(Failed::NoImporter)));
}

#[test]
fn the_real_importer_is_told_nothing_but_the_kind_and_the_file() {
    if !has_nmcli() {
        return;
    }
    // Its own error, through the whole way.
    let dir = Dir::new("ovpn-real");
    let path = dir.put("office.ovpn", "client\nremote vpn.example.org 99999\n");
    let words = fault(look(&path));
    assert!(
        words == Fault::NoOpenVpn || words.words() == "NetworkManager does not understand line 2",
        "{words:?}"
    );
}

// ── Adding, to a NetworkManager made up here ─────────────────────────────────

#[derive(Default)]
struct Asked {
    added: Option<(Settings, u32)>,
    refuses: Option<&'static str>,
}

struct Saved(Arc<Mutex<Asked>>);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl Saved {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        Vec::new()
    }
    fn add_connection2(
        &self,
        settings: Settings,
        flags: u32,
        _args: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(OwnedObjectPath, HashMap<String, OwnedValue>)> {
        let mut asked = self.0.lock().unwrap();
        if let Some(why) = asked.refuses {
            return Err(zbus::fdo::Error::Failed(why.into()));
        }
        asked.added = Some((settings, flags));
        let path = OwnedObjectPath::try_from("/org/freedesktop/NetworkManager/Settings/1");
        Ok((path.unwrap(), HashMap::new()))
    }
}

fn network_manager() -> (Arc<Mutex<Asked>>, Connection, Connection) {
    let shared: Arc<Mutex<Asked>> = Arc::default();
    let saved = Saved(shared.clone());
    let (server, client) = zbus::block_on(async move {
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let server = zbus::connection::Builder::unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(nm::SETTINGS_PATH, saved)
            .unwrap()
            .build();
        let client = zbus::connection::Builder::unix_stream(b).p2p().build();
        let (server, client) = tokio::join!(server, client);
        (server.unwrap(), client.unwrap())
    });
    (shared, server.into(), client.into())
}

fn text(s: &Settings, section: &str, key: &str) -> String {
    dbus::as_string(&s[section][key]).unwrap()
}

/// An OpenVPN file with a key in it.
fn with_key(dir: &Dir) -> VpnFile {
    let at = "/run/gone/home/data/office-key.pem";
    let mut file = understood(
        &dir.put("office.ovpn", OPENVPN),
        &[("remote", "vpn.example.org")],
    )
    .ok()
    .unwrap();
    file.settings = openvpn(&[("remote", "vpn.example.org"), ("key", at)]);
    file.files = vec![KeyFile {
        at: at.into(),
        contents: b"made up".to_vec(),
    }];
    file
}

#[test]
fn it_is_added_for_one_user_and_does_not_connect() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("add");
    let keys = dir.0.join("data").join(KEYS);
    let (asked, _server, conn) = network_manager();
    add_on(&conn, &with_key(&dir), "My office", "ada", &keys).unwrap();
    let (s, flags) = asked.lock().unwrap().added.take().unwrap();
    assert_eq!(flags, 0x21, "on disk, and not connected");
    assert_eq!(text(&s, "connection", "id"), "My office");
    assert_eq!(
        s["connection"]["autoconnect"].downcast_ref::<bool>(),
        Ok(false)
    );
    assert_eq!(texts(&s["connection"]["permissions"]), ["user:ada:"]);
    let uuid = text(&s, "connection", "uuid");
    assert!(is_uuid(&uuid), "{uuid}");

    let key = PathBuf::from(&data(&s)["key"]);
    assert_eq!(key, keys.join(format!("{uuid}-0.pem")));
    assert_eq!(std::fs::read(&key).unwrap(), b"made up");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&key), mode(&keys)), (0o600, 0o700));

    // Removed with it, and nothing else is.
    let other = keys.join("mine.pem");
    std::fs::write(&other, "x").unwrap();
    forget_keys(&openvpn(&[("ca", other.to_str().unwrap())]), &uuid);
    forget_keys(&s, "../..");
    assert!(key.exists() && other.exists());
    forget_keys(&s, &uuid);
    assert!(!key.exists() && other.exists());
}

#[test]
fn a_vpn_that_is_refused_leaves_no_key_and_no_value_in_the_error() {
    let dir = Dir::new("refused");
    let keys = dir.0.join("keys");
    let (asked, _server, conn) = network_manager();
    for (theirs, ours) in [
        (
            "wireguard.private-key: 'hunter22' is not valid",
            "NetworkManager refused a setting (wireguard.private-key)",
        ),
        (
            "hunter22 is not valid",
            "NetworkManager refused the settings",
        ),
        ("hunter22: no", "NetworkManager refused the settings"),
    ] {
        asked.lock().unwrap().refuses = Some(theirs);
        let e = add_on(&conn, &with_key(&dir), "x", "ada", &keys).unwrap_err();
        assert_eq!(e.words(), ours);
        assert_eq!(std::fs::read_dir(&keys).unwrap().count(), 0);
    }
    assert!(add_on(&conn, &with_key(&dir), "x", "", &keys).is_err());
}

#[test]
fn a_wireguard_vpn_gets_an_adapter_and_keeps_its_key() {
    if !has_nmcli() {
        return;
    }
    let dir = Dir::new("wg-add");
    let file = look(&dir.put("wlan0.conf", &office())).ok().unwrap();
    let (asked, _server, conn) = network_manager();
    add_on(&conn, &file, "wlan0", "ada", &dir.0.join("keys")).unwrap();
    let (s, _) = asked.lock().unwrap().added.take().unwrap();
    assert_eq!(text(&s, "connection", "interface-name"), "wg-wlan0");
    assert_eq!(text(&s, "wireguard", "private-key"), PRIVATE);
    assert_eq!(servers(&s), ["vpn.example.org:51820"]);
    assert!(!dir.0.join("keys").exists(), "it has no files");
}
