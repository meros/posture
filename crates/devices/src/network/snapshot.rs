//! The section's whole state, read from NetworkManager in one pass, and the
//! actions that change it.
//!
//! Blocking, on a worker, like the rest of this module. The read asks for
//! nothing to be done: no scan, no connectivity probe. It is what
//! NetworkManager already knows, which is also why it is fast enough to run
//! on every change signal (`watch.rs`) instead of on a timer.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::company::{Company, is_unchecked};
use super::model::{Activation, Details, Metered, Missing, SavedNetwork, Snapshot, stage_text};
use super::nm;
use super::{ActiveConnection, NmResult, WifiNetwork, merge_and_rank};
use posture_base_core::dbus;

pub(super) type Settings = HashMap<String, HashMap<String, OwnedValue>>;

const IFACE_IP6: &str = "org.freedesktop.NetworkManager.IP6Config";
/// `NM_DEVICE_TYPE_MODEM`.
const DEVICE_TYPE_MODEM: u32 = 8;

/// A stored Wi-Fi connection with its object path and settings.
pub(super) struct Stored {
    pub path: String,
    pub saved: SavedNetwork,
    pub settings: Settings,
}

fn settings_of(conn: &Connection, path: &str) -> Option<Settings> {
    nm::proxy(conn, path, nm::IFACE_CONNECTION)
        .ok()?
        .call("GetSettings", &())
        .ok()
}

pub(super) fn stored_wifi(conn: &Connection) -> Vec<Stored> {
    let list: Vec<OwnedObjectPath> = nm::proxy(conn, nm::SETTINGS_PATH, nm::IFACE_SETTINGS)
        .and_then(|p| p.call("ListConnections", &()).map_err(|e| e.to_string()))
        .unwrap_or_default();
    list.into_iter()
        .filter_map(|p| {
            let path = p.as_str().to_string();
            let settings = settings_of(conn, &path)?;
            let c = settings.get("connection")?;
            if c.get("type").and_then(dbus::as_string).as_deref() != Some("802-11-wireless") {
                return None;
            }
            let id = c.get("id").and_then(dbus::as_string)?;
            let ssid = settings
                .get("802-11-wireless")
                .and_then(|w| w.get("ssid"))
                .and_then(|v| v.downcast_ref::<zbus::zvariant::Array>().ok())
                .map(|a| {
                    a.iter()
                        .filter_map(|b| b.downcast_ref::<u8>().ok())
                        .collect::<Vec<u8>>()
                })
                .map(|b| super::model::ssid_from_bytes(&b))
                .unwrap_or_else(|| id.clone());
            let autoconnect = c
                .get("autoconnect")
                .and_then(|v| v.downcast_ref::<bool>().ok())
                .unwrap_or(true);
            let last_used = c
                .get("timestamp")
                .and_then(|v| v.downcast_ref::<u64>().ok())
                .unwrap_or(0);
            let company = Company::of(&ssid, &settings);
            Some(Stored {
                saved: SavedNetwork {
                    path: path.clone(),
                    id,
                    ssid,
                    autoconnect,
                    last_used,
                    unchecked: is_unchecked(&settings),
                    company,
                },
                path,
                settings,
            })
        })
        .collect()
}

/// Why NetworkManager does not answer. It is not one the bus can start, so
/// the system has it when systemd has its unit.
fn missing(root: &Path) -> Missing {
    const UNITS: [&str; 4] = [
        "etc/systemd/system",
        "run/systemd/system",
        "usr/lib/systemd/system",
        "lib/systemd/system",
    ];
    let there = |dir: &&str| root.join(dir).join("NetworkManager.service").exists();
    if UNITS.iter().any(|dir| there(&dir)) {
        Missing::Answer
    } else {
        Missing::Service
    }
}

/// Everything, as NetworkManager has it now.
pub fn read() -> Snapshot {
    let Ok(conn) = dbus::system() else {
        return Snapshot {
            missing: Missing::Answer,
            ..Default::default()
        };
    };
    let Some(_) = nm::prop::<u32>(&conn, nm::MANAGER_PATH, nm::IFACE_MANAGER, "State") else {
        return Snapshot {
            missing: missing(Path::new("/")),
            ..Default::default()
        };
    };
    let manager = |name: &str| nm::prop::<bool>(&conn, nm::MANAGER_PATH, nm::IFACE_MANAGER, name);

    let devices = nm::devices(&conn);
    let wifi = devices
        .iter()
        .find(|d| d.device_type == nm::DEVICE_TYPE_WIFI);
    let has_modem = devices.iter().any(|d| d.device_type == DEVICE_TYPE_MODEM);

    let stored = stored_wifi(&conn);
    let saved_ssids: HashSet<&str> = stored.iter().map(|s| s.saved.ssid.as_str()).collect();

    let mut s = Snapshot {
        available: true,
        has_wifi: wifi.is_some(),
        wifi_enabled: manager("WirelessEnabled").unwrap_or(false),
        wifi_blocked: manager("WirelessHardwareEnabled") == Some(false),
        wwan_enabled: has_modem.then(|| manager("WwanEnabled").unwrap_or(false)),
        bluetooth_powered: {
            let b = crate::bluetooth::blocking::snapshot();
            (b.available && b.adapter.is_some()).then_some(b.powered)
        },
        active: super::get_active_connection(),
        connectivity: super::check_connectivity(),
        portal_uri: nm::prop::<String>(
            &conn,
            nm::MANAGER_PATH,
            nm::IFACE_MANAGER,
            "ConnectivityCheckUri",
        )
        .filter(|u| !u.is_empty()),
        iwd: has_owner(&conn, "net.connman.iwd") && !has_owner(&conn, "fi.w1.wpa_supplicant1"),
        vpns: super::get_vpn_connections(),
        interfaces: super::get_network_interfaces(),
        ..Default::default()
    };

    if let Some(dev) = wifi {
        let (state, reason) =
            nm::prop::<(u32, u32)>(&conn, &dev.path, nm::IFACE_DEVICE, "StateReason")
                .unwrap_or((dev.state, 0));
        s.wifi_state = state;
        s.wifi_reason = reason;
        s.last_scan =
            nm::prop::<i64>(&conn, &dev.path, nm::IFACE_WIRELESS, "LastScan").unwrap_or(-1);

        let active_ap = nm::path_prop(&conn, &dev.path, nm::IFACE_WIRELESS, "ActiveAccessPoint");
        let mut found = Vec::new();
        for ap in nm::paths(&conn, &dev.path, nm::IFACE_WIRELESS, "AccessPoints") {
            let Some(ssid) = nm::ssid_of(&conn, &ap) else {
                continue;
            };
            let flags = nm::prop::<u32>(&conn, &ap, nm::IFACE_AP, "Flags").unwrap_or(0);
            let wpa = nm::prop::<u32>(&conn, &ap, nm::IFACE_AP, "WpaFlags").unwrap_or(0);
            let rsn = nm::prop::<u32>(&conn, &ap, nm::IFACE_AP, "RsnFlags").unwrap_or(0);
            found.push(WifiNetwork {
                is_known: saved_ssids.contains(ssid.as_str()),
                in_use: active_ap.as_deref() == Some(ap.as_str())
                    && state == nm::DEVICE_STATE_ACTIVATED,
                signal: nm::prop::<u8>(&conn, &ap, nm::IFACE_AP, "Strength").unwrap_or(0),
                security: nm::security_label(flags, wpa, rsn),
                freq_mhz: nm::prop::<u32>(&conn, &ap, nm::IFACE_AP, "Frequency"),
                ssid,
            });
        }
        s.networks = merge_and_rank(found);

        let active_conn = nm::path_prop(&conn, &dev.path, nm::IFACE_DEVICE, "ActiveConnection");
        let active_id = active_conn
            .as_deref()
            .and_then(|p| nm::prop::<String>(&conn, p, nm::IFACE_ACTIVE, "Id"));
        if let (Some(stage), Some(id)) = (stage_text(state), active_id.clone()) {
            s.activating = Some(Activation {
                ssid: stored
                    .iter()
                    .find(|st| st.saved.id == id)
                    .map_or(id, |st| st.saved.ssid.clone()),
                stage,
            });
        }
    }

    s.details = match &s.active {
        ActiveConnection::Wifi { device, .. } | ActiveConnection::Ethernet { device } => devices
            .iter()
            .find(|d| d.interface == *device)
            .map(|d| details(&conn, d)),
        ActiveConnection::Disconnected => None,
    };
    s.saved = {
        let mut v: Vec<SavedNetwork> = stored.into_iter().map(|st| st.saved).collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.last_used));
        v
    };
    s
}

fn has_owner(conn: &Connection, name: &'static str) -> bool {
    zbus::blocking::fdo::DBusProxy::new(conn)
        .ok()
        .and_then(|bus| bus.name_has_owner(name.try_into().ok()?).ok())
        .unwrap_or(false)
}

/// The connection that is up on `dev`.
pub(super) fn details(conn: &Connection, dev: &nm::DeviceInfo) -> Details {
    type Entries = Vec<HashMap<String, OwnedValue>>;
    let ip4 = nm::path_prop(conn, &dev.path, nm::IFACE_DEVICE, "Ip4Config");
    let ip6 = nm::path_prop(conn, &dev.path, nm::IFACE_DEVICE, "Ip6Config");
    let entries = |cfg: &Option<String>, iface: &str, name: &str| -> Vec<String> {
        cfg.as_deref()
            .and_then(|cfg| nm::prop::<Entries>(conn, cfg, iface, name))
            .unwrap_or_default()
            .iter()
            .filter_map(|e| e.get("address").and_then(dbus::as_string))
            .collect()
    };
    // A link-local IPv6 address says nothing a person needs.
    let first_address = |cfg: &Option<String>, iface: &str| {
        let mut all = entries(cfg, iface, "AddressData").into_iter();
        all.find(|a| !a.starts_with("fe80"))
    };
    let gateway = |cfg: &Option<String>, iface: &str| {
        nm::prop::<String>(conn, cfg.as_deref()?, iface, "Gateway").filter(|g| !g.is_empty())
    };
    let mut dns = entries(&ip4, nm::IFACE_IP4, "NameserverData");
    dns.extend(
        ip6.as_deref()
            .and_then(|c| nm::prop::<Vec<Vec<u8>>>(conn, c, IFACE_IP6, "Nameservers"))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|b| <[u8; 16]>::try_from(b).ok())
            .map(|b| std::net::Ipv6Addr::from(b).to_string()),
    );

    let path = nm::path_prop(conn, &dev.path, nm::IFACE_DEVICE, "ActiveConnection")
        .and_then(|p| nm::path_prop(conn, &p, nm::IFACE_ACTIVE, "Connection"));
    let settings = path.as_deref().and_then(|p| settings_of(conn, p));
    let setting = |section: &str, name: &str| settings.as_ref()?.get(section)?.get(name).cloned();
    let connection = path.and_then(|path| {
        let uuid = dbus::as_string(&setting("connection", "uuid")?)?;
        Some(super::model::Connection { path, uuid })
    });

    let wifi = dev.device_type == nm::DEVICE_TYPE_WIFI;
    let ap = wifi
        .then(|| nm::path_prop(conn, &dev.path, nm::IFACE_WIRELESS, "ActiveAccessPoint"))
        .flatten();
    let ap = ap.as_deref();
    let of_ap = |name: &str| nm::prop::<u32>(conn, ap?, nm::IFACE_AP, name);
    let flags = |name: &str| of_ap(name).unwrap_or(0);
    Details {
        device: dev.interface.clone(),
        hw_address: nm::prop::<String>(conn, &dev.path, nm::IFACE_DEVICE, "HwAddress"),
        ip4: first_address(&ip4, nm::IFACE_IP4),
        ip6: first_address(&ip6, IFACE_IP6),
        fixed: setting("ipv4", "method")
            .as_ref()
            .and_then(dbus::as_string)
            .as_deref()
            == Some("manual"),
        gateway: gateway(&ip4, nm::IFACE_IP4).or_else(|| gateway(&ip6, IFACE_IP6)),
        dns,
        bitrate_mbps: if wifi {
            nm::prop::<u32>(conn, &dev.path, nm::IFACE_WIRELESS, "Bitrate").map(|kbps| kbps / 1000)
        } else {
            nm::prop::<u32>(conn, &dev.path, nm::IFACE_WIRED, "Speed")
        },
        freq_mhz: of_ap("Frequency"),
        security: if ap.is_some() {
            nm::security_label(flags("Flags"), flags("WpaFlags"), flags("RsnFlags"))
        } else {
            String::new()
        },
        metered: Metered::from_nm(
            nm::prop::<u32>(conn, &dev.path, nm::IFACE_DEVICE, "Metered").unwrap_or(0),
        ),
        autoconnect: connection.is_some()
            && setting("connection", "autoconnect")
                .and_then(|v| v.downcast_ref::<bool>().ok())
                .unwrap_or(true),
        connection,
        power_saving: setting("802-11-wireless", "powersave")
            .as_ref()
            .and_then(nm::as_u32)
            == Some(3),
    }
}

/// Ask the Wi-Fi device to scan. Returns at once; the results arrive as
/// change signals. Harmless: it changes no configuration.
pub fn request_scan() {
    let Ok(conn) = dbus::system() else { return };
    for d in nm::devices(&conn) {
        if d.device_type != nm::DEVICE_TYPE_WIFI {
            continue;
        }
        if let Ok(p) = nm::proxy(&conn, &d.path, nm::IFACE_WIRELESS) {
            let options: HashMap<&str, Value> = HashMap::new();
            let _ = p.call::<_, _, ()>("RequestScan", &(options,));
        }
    }
}

// ── Actions ─────────────────────────────────────────────────────────────

fn acting(f: impl FnOnce(&Connection) -> Result<(), String>) -> NmResult {
    match dbus::system() {
        Ok(conn) => f(&conn).into(),
        Err(e) => NmResult::Failure(e),
    }
}

fn find_stored(conn: &Connection, pred: impl Fn(&SavedNetwork) -> bool) -> Option<Stored> {
    stored_wifi(conn).into_iter().find(|s| pred(&s.saved))
}

/// Replace a stored connection's settings (`Update` takes the whole set).
pub(super) fn update(conn: &Connection, path: &str, settings: &Settings) -> Result<(), String> {
    nm::proxy(conn, path, nm::IFACE_CONNECTION)?
        .call::<_, _, ()>("Update", &(settings,))
        .map_err(|e| nm::dbus_message(&e))
}

pub(super) fn owned(v: Value<'_>) -> Result<OwnedValue, String> {
    v.try_into().map_err(|e| format!("{e}"))
}

/// Bring up the saved network at `path`, until `stop` is set.
pub fn connect_saved(path: &str, stop: &AtomicBool) -> NmResult {
    acting(|conn| {
        let saved = stored_wifi(conn)
            .into_iter()
            .find(|s| s.path == path)
            .ok_or("This network is not saved any more")?;
        let since = super::join::now();
        nm::activate(conn, &saved.path, stop).map_err(|e| match saved.saved.company {
            Some(company) => company.why(e, since),
            None => e,
        })
    })
}

pub fn forget(path: &str) -> NmResult {
    acting(|conn| {
        nm::proxy(conn, path, nm::IFACE_CONNECTION)?
            .call::<_, _, ()>("Delete", &())
            .map_err(|e| nm::dbus_message(&e))
    })
}

/// Edit one section of the stored connection at `path`.
fn edit(path: &str, section: &str, key: &str, value: Value<'_>) -> NmResult {
    acting(|conn| {
        let mut settings = settings_of(conn, path).ok_or("The connection is gone")?;
        settings
            .entry(section.into())
            .or_default()
            .insert(key.into(), owned(value)?);
        update(conn, path, &settings)
    })
}

pub fn set_autoconnect(path: &str, on: bool) -> NmResult {
    edit(path, "connection", "autoconnect", Value::from(on))
}

/// Mark the connection metered or not, and reapply it on its device so the
/// flag counts now, not from the next join.
pub fn set_metered(path: &str, device: &str, metered: bool) -> NmResult {
    let value = if metered { 1i32 } else { 2i32 };
    let edited = edit(path, "connection", "metered", Value::from(value));
    if matches!(edited, NmResult::Failure(_)) {
        return edited;
    }
    acting(move |conn| {
        let path = nm::devices(conn)
            .into_iter()
            .find(|d| d.interface == device)
            .map(|d| d.path)
            .ok_or("device gone")?;
        let empty: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        nm::proxy(conn, &path, nm::IFACE_DEVICE)?
            .call::<_, _, ()>("Reapply", &(empty, 0u64, 0u32))
            .map_err(|e| nm::dbus_message(&e))
    })
}

/// NetworkManager's `powersave`: 3 is on, 2 is off. It counts from the next
/// join.
pub fn set_power_saving(path: &str, on: bool) -> NmResult {
    let value = if on { 3u32 } else { 2u32 };
    edit(path, "802-11-wireless", "powersave", Value::from(value))
}

/// Airplane mode: every radio off, or every radio back on.
pub fn set_airplane(on: bool) -> NmResult {
    let radios = acting(move |conn| {
        let p = nm::proxy(conn, nm::MANAGER_PATH, nm::IFACE_MANAGER)?;
        p.set_property("WirelessEnabled", !on)
            .map_err(|e| e.to_string())?;
        // No modem is not an error; the property is still there.
        let _ = p.set_property("WwanEnabled", !on);
        Ok(())
    });
    if !on {
        posture_system::rfkill::unblock_bluetooth();
    }
    if crate::bluetooth::blocking::snapshot().adapter.is_some() {
        let _ = crate::bluetooth::blocking::set_powered(!on);
    }
    radios
}

pub fn disconnect_wifi() -> NmResult {
    acting(nm::deactivate_active_wifi)
}

pub fn vpn(name: &str, up: bool) -> NmResult {
    if up {
        super::vpn_up(name)
    } else {
        super::vpn_down(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_service_is_not_a_missing_one() {
        let root = std::env::temp_dir().join(format!("posture-nm-{}", std::process::id()));
        let units = root.join("etc/systemd/system");
        std::fs::create_dir_all(&units).expect("a folder");
        assert_eq!(missing(&root), Missing::Service);
        std::fs::write(units.join("NetworkManager.service"), "").expect("a unit");
        assert_eq!(missing(&root), Missing::Answer);
        let _ = std::fs::remove_dir_all(&root);
    }
}
