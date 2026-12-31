//! The VPNs that NetworkManager has: what each is made of, up, down, and
//! removed. A VPN goes by its path, since two may have one name.

use std::time::{Duration, Instant};

use futures_util::{FutureExt, StreamExt};
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};

use super::model::{Details, Kind};
use super::snapshot::{self, Settings};
use super::{NM_TYPE_VPN, NM_TYPE_WIREGUARD, NmResult, VpnConnection, acting, model, nm, vpn_file};
use posture_base_core::dbus;

/// `NMActiveConnectionState`.
const ACTIVATING: u32 = 1;
const ACTIVATED: u32 = 2;
/// `NM_ACTIVE_CONNECTION_STATE_REASON_USER_DISCONNECTED`.
const REASON_USER: u32 = 2;

/// NetworkManager ends a VPN that does not come up by itself. Somebody may
/// be typing a password for it.
const PATIENCE: Duration = Duration::from_secs(300);
const LOOK_EVERY: Duration = Duration::from_millis(200);

pub(super) fn text(settings: &Settings, section: &str, key: &str) -> Option<String> {
    dbus::as_string(settings.get(section)?.get(key)?)
}

/// "WireGuard", "OpenVPN" and so on; `None` for what is no VPN.
pub(super) fn kind_of(settings: &Settings) -> Option<&'static str> {
    match text(settings, "connection", "type")?.as_str() {
        NM_TYPE_WIREGUARD => Some("WireGuard"),
        NM_TYPE_VPN => {
            let service = text(settings, "vpn", "service-type").unwrap_or_default();
            Some(match service.as_str() {
                s if s.contains("openvpn") => "OpenVPN",
                s if s.contains("openconnect") => "OpenConnect",
                s if s.contains("vpnc") => "Cisco",
                _ => "VPN",
            })
        }
        _ => None,
    }
}

/// The active connections: the stored one behind each, its own path and its
/// state.
fn active(conn: &Connection) -> Vec<(String, String, u32)> {
    nm::paths(
        conn,
        nm::MANAGER_PATH,
        nm::IFACE_MANAGER,
        "ActiveConnections",
    )
    .into_iter()
    .filter_map(|path| {
        let stored = nm::path_prop(conn, &path, nm::IFACE_ACTIVE, "Connection")?;
        let state = nm::prop::<u32>(conn, &path, nm::IFACE_ACTIVE, "State")?;
        Some((stored, path, state))
    })
    .collect()
}

pub(super) fn all(conn: &Connection) -> Vec<VpnConnection> {
    let up = active(conn);
    nm::all_settings(conn)
        .into_iter()
        .filter_map(|(path, settings)| {
            let vpn_type = kind_of(&settings)?;
            let now = up.iter().find(|(stored, _, _)| *stored == path);
            let state = now.map(|(_, _, state)| *state);
            // Where a program or the system puts one. NixOS builds
            // NetworkManager with the second name for the first folder.
            let temporary = nm::prop::<String>(conn, &path, nm::IFACE_CONNECTION, "Filename")
                .is_some_and(|f| f.starts_with("/run/") || f.starts_with("/var/run/"));
            Some(VpnConnection {
                name: text(&settings, "connection", "id")?,
                active: state == Some(ACTIVATED),
                coming: state == Some(ACTIVATING),
                vpn_type: vpn_type.to_string(),
                temporary,
                details: details(conn, path, &settings, now.map(|(_, at, _)| at.as_str()))?,
            })
        })
        .collect()
}

fn details(
    conn: &Connection,
    path: String,
    settings: &Settings,
    active: Option<&str>,
) -> Option<Details> {
    let wireguard = text(settings, "connection", "type")? == NM_TYPE_WIREGUARD;
    let object = |name: &str| nm::path_prop(conn, active?, nm::IFACE_ACTIVE, name);
    let addresses = snapshot::addresses(conn, object("Ip4Config"), object("Ip6Config"));
    Some(Details {
        kind: if wireguard { Kind::Tunnel } else { Kind::Vpn },
        server: vpn_file::servers(settings).join("\n"),
        device: text(settings, "connection", "interface-name").unwrap_or_default(),
        autoconnect: settings["connection"]
            .get("autoconnect")
            .and_then(|v| v.downcast_ref::<bool>().ok())
            .unwrap_or(true),
        connection: Some(model::Connection {
            uuid: text(settings, "connection", "uuid")?,
            path,
        }),
        ..addresses
    })
}

/// Bring the VPN at `path` up, and wait until it is.
pub fn up(path: &str) -> NmResult {
    acting(|conn| up_on(conn, path))
}

pub(super) fn up_on(conn: &Connection, path: &str) -> Result<(), String> {
    let mut ends = Ends::follow(conn)?;
    let target = ObjectPath::try_from(path).map_err(|e| e.to_string())?;
    // No device: NetworkManager makes one, or knows what it runs over.
    let none = ObjectPath::from_static_str_unchecked("/");
    let active: OwnedObjectPath = nm::proxy(conn, nm::MANAGER_PATH, nm::IFACE_MANAGER)?
        .call("ActivateConnection", &(&target, &none, &none))
        .map_err(|e| nm::dbus_message(&e))?;
    let deadline = Instant::now() + PATIENCE;
    let mut why = None;
    while Instant::now() < deadline {
        let state = nm::prop::<u32>(conn, active.as_str(), nm::IFACE_ACTIVE, "State");
        why = ends.reason(active.as_str()).or(why);
        match state {
            Some(ACTIVATED) => return Ok(()),
            Some(ACTIVATING | 0) => {}
            // Switched off again meanwhile, which is no fault.
            _ if why == Some(REASON_USER) => return Ok(()),
            _ => return Err(why.map_or("Could not connect", failure_text).into()),
        }
        std::thread::sleep(LOOK_EVERY);
    }
    Err("The server did not answer".into())
}

/// `NMActiveConnectionStateReason`, in words.
fn failure_text(reason: u32) -> &'static str {
    match reason {
        3 | 12 | 14 => "The network it ran over is gone",
        4 => "The VPN's service stopped",
        5 => "The server gave no address that works",
        6 => "The server did not answer",
        7 | 8 => "The VPN's service did not start",
        9 => "Password needed",
        10 => "The server did not take the sign-in",
        11 => "It was removed",
        13 => "Its adapter could not be made",
        _ => "Could not connect",
    }
}

/// Why active connections end, which only a signal says.
struct Ends(Option<zbus::MessageStream>);

/// A stream ends its subscription as it goes, for which it needs zbus's
/// runtime around it.
impl Drop for Ends {
    fn drop(&mut self) {
        let stream = self.0.take();
        zbus::block_on(async move { drop(stream) });
    }
}

impl Ends {
    fn follow(conn: &Connection) -> Result<Ends, String> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(nm::IFACE_ACTIVE)
            .and_then(|b| b.member("StateChanged"))
            .map_err(|e| e.to_string())?
            .build();
        zbus::block_on(zbus::MessageStream::for_match_rule(
            rule,
            conn.inner(),
            Some(64),
        ))
        .map(|s| Ends(Some(s)))
        .map_err(|e| e.to_string())
    }

    /// The reason that came with the last state after "up" of `active`.
    fn reason(&mut self, active: &str) -> Option<u32> {
        let mut why = None;
        let stream = self.0.as_mut()?;
        while let Some(Some(message)) = stream.next().now_or_never() {
            let Ok(message) = message else { continue };
            let header = message.header();
            if header.path().is_none_or(|p| p.as_str() != active) {
                continue;
            }
            if let Ok((state, reason)) = message.body().deserialize::<(u32, u32)>()
                && state > ACTIVATED
                // The first of the two ends says why.
                && why.is_none()
            {
                why = Some(reason);
            }
        }
        why
    }
}

/// Take the VPN at `path` down, or stop it on its way up.
pub fn down(path: &str) -> NmResult {
    acting(|conn| {
        let up = active(conn)
            .into_iter()
            .find(|(stored, _, _)| stored == path);
        let (_, at, _) = up.ok_or("It is not connected")?;
        nm::deactivate(conn, &at)
    })
}

/// Remove the VPN at `path`, and the keys that came with it from a file.
pub fn remove(path: &str) -> NmResult {
    acting(|conn| remove_on(conn, path))
}

pub(super) fn remove_on(conn: &Connection, path: &str) -> Result<(), String> {
    let settings = snapshot::settings_of(conn, path).ok_or("It is not saved any more")?;
    kind_of(&settings).ok_or("It is not a VPN")?;
    nm::proxy(conn, path, nm::IFACE_CONNECTION)?
        .call::<_, _, ()>("Delete", &())
        .map_err(|e| nm::dbus_message(&e))?;
    if let Some(uuid) = text(&settings, "connection", "uuid") {
        vpn_file::forget_keys(&settings, &uuid);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
