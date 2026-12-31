//! Joining a Wi-Fi network: what NetworkManager is given for it, and
//! following the join until it is up or has failed.
//!
//! A new network is NetworkManager's `volatile` until it is up: in memory
//! only, and gone when the join ends. So one that failed leaves nothing
//! saved, also when Posture ended in the middle of it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::{FutureExt, StreamExt};
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use super::agent::{self, OwnJoin};
use super::company::{Company, is_company};
use super::snapshot::{Settings, owned, stored_wifi, update};
use super::{NmResult, model, nm};
use posture_base_core::dbus;

/// How long a join may take. NetworkManager gives up on a network that is
/// not there, or a password that is not taken, within half a minute; an
/// address takes up to 45 seconds more.
const PATIENCE: Duration = Duration::from_secs(80);
/// What a join that was given up ends with; whoever gave it up is not told.
const GIVEN_UP: &str = "Given up";
const LOOK_EVERY: Duration = Duration::from_millis(200);

const WIRELESS: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";
/// `NM_SETTINGS_UPDATE2_FLAG_TO_DISK`.
const TO_DISK: u32 = 0x1;
/// `NM_DEVICE_STATE_NEED_AUTH`: somebody is asked for a password.
const DEVICE_ASKS: u32 = 60;
/// `NM_DEVICE_STATE_FAILED`.
const DEVICE_FAILED: u32 = 120;
/// `NM_DEVICE_STATE_REASON_NO_SECRETS` and `..._SUPPLICANT_DISCONNECT`.
const REASON_NO_SECRETS: u32 = 7;
const REASON_REFUSED: u32 = 8;

/// The security block for a join, from the access point's label (the
/// hidden network's form says "WPA2" for a password). `None` for a network
/// that has none.
fn security_block(
    security: &str,
    password: &str,
) -> Result<Option<HashMap<String, OwnedValue>>, String> {
    let mut sec = HashMap::new();
    if password.is_empty() {
        if !security.contains("OWE") {
            return Ok(None);
        }
        sec.insert("key-mgmt".to_string(), owned(Value::from("owe"))?);
    } else if security.contains("WEP") {
        sec.insert("key-mgmt".to_string(), owned(Value::from("none"))?);
        sec.insert("wep-key0".to_string(), owned(Value::from(password))?);
        sec.insert("wep-key-type".to_string(), owned(Value::from(1u32))?);
    } else {
        // `sae` is WPA3 alone. `wpa-psk` is any of them: NetworkManager
        // offers SAE beside it. The password goes in `psk` for both.
        let sae = security.contains("WPA3") && !security.contains("WPA2");
        if !sae && password.len() < 8 {
            return Err("The password has at least 8 characters".into());
        }
        let mgmt = if sae { "sae" } else { "wpa-psk" };
        sec.insert("key-mgmt".to_string(), owned(Value::from(mgmt))?);
        sec.insert("psk".to_string(), owned(Value::from(password))?);
    }
    Ok(Some(sec))
}

/// Put the security of a join into `settings`.
fn secure(settings: &mut Settings, security: &str, password: &str) -> Result<(), String> {
    if let Some(sec) = security_block(security, password)? {
        settings.insert(SECURITY.into(), sec);
        settings
            .entry(WIRELESS.into())
            .or_default()
            .insert("security".into(), owned(Value::from(SECURITY))?);
    }
    Ok(())
}

/// The least that NetworkManager needs to make a connection of. A network
/// that does not broadcast its name is asked for by name (`hidden`).
fn new_connection(
    ssid: &str,
    password: &str,
    security: &str,
    hidden: bool,
) -> Result<Settings, String> {
    let mut wireless = HashMap::new();
    wireless.insert(
        "ssid".to_string(),
        owned(Value::from(ssid.as_bytes().to_vec()))?,
    );
    if hidden {
        wireless.insert("hidden".to_string(), owned(Value::from(true))?);
    }
    let mut connection = HashMap::new();
    connection.insert("id".to_string(), owned(Value::from(ssid))?);
    connection.insert("type".to_string(), owned(Value::from(WIRELESS))?);

    let mut settings: Settings = HashMap::new();
    settings.insert("connection".into(), connection);
    settings.insert(WIRELESS.into(), wireless);
    secure(&mut settings, security, password)?;
    Ok(settings)
}

/// A saved connection to make another of: all its choices, without what tells
/// the two apart.
pub(super) fn copy_of(settings: &Settings) -> Result<Settings, String> {
    let mut copy: Settings = HashMap::new();
    for (name, section) in settings {
        let to = copy.entry(name.clone()).or_default();
        for (key, v) in section {
            to.insert(key.clone(), v.try_clone().map_err(|e| e.to_string())?);
        }
    }
    let connection = copy.entry("connection".into()).or_default();
    connection.remove("uuid");
    connection.remove("timestamp");
    Ok(copy)
}

/// Join `ssid` with `password`, and save it once it is up. A new password for
/// a saved network is tried on a copy of it, which takes its place only once
/// it is up: a mistyped one costs nobody the right one. It ends when `stop`
/// is set.
pub fn join(
    ssid: &str,
    password: &str,
    security: &str,
    hidden: bool,
    stop: &AtomicBool,
) -> NmResult {
    match dbus::system() {
        Ok(conn) => join_on(&conn, ssid, password, security, hidden, stop).into(),
        Err(e) => NmResult::Failure(e),
    }
}

fn join_on(
    conn: &Connection,
    ssid: &str,
    password: &str,
    security: &str,
    hidden: bool,
    stop: &AtomicBool,
) -> Result<(), String> {
    let (companies, others): (Vec<_>, Vec<_>) = stored_wifi(conn)
        .into_iter()
        .filter(|s| s.saved.ssid == ssid)
        .partition(|s| s.saved.company.is_some());
    // One password for everybody is not how such a network works. What is
    // typed there would be saved as one, and tried on any access point with
    // the same name.
    let company = is_company(security) || !companies.is_empty();
    let nothing_saved = companies.is_empty() && others.is_empty();
    if company && (nothing_saved || !password.is_empty()) {
        return Err("A company network needs a user name".into());
    }
    if let Some(mut st) = companies.into_iter().chain(others).next() {
        let hide = hidden && !is_hidden(&st.settings);
        if hide {
            st.settings
                .entry(WIRELESS.into())
                .or_default()
                .insert("hidden".into(), owned(Value::from(true))?);
        }
        if password.is_empty() {
            secure(&mut st.settings, security, password)?;
            if hide {
                update(conn, &st.path, &st.settings)?;
            }
            let _own = answers_for(conn, &st.settings);
            return nm::activate(conn, &st.path, stop);
        }
        let mut settings = copy_of(&st.settings)?;
        secure(&mut settings, security, password)?;
        add(conn, &settings, stop).map_err(|e| said_to_a_typed_password(e, password))?;
        return delete(conn, &st.path)
            .map_err(|e| format!("Connected, but the old password is still saved: {e}"));
    }

    add(
        conn,
        &new_connection(ssid, password, security, hidden)?,
        stop,
    )
    .map_err(|e| said_to_a_typed_password(e, password))
}

/// The form that joins a saved network says itself that the password is wrong.
/// A password that is asked for each time has the card (`posture polkit-agent`).
pub(super) fn answers_for<'a>(conn: &'a Connection, settings: &Settings) -> Option<OwnJoin<'a>> {
    (!agent::asked_each_time(settings)).then(|| OwnJoin::of(conn, settings))
}

/// Join a network that is not saved, and save it once it is up.
fn add(conn: &Connection, settings: &Settings, stop: &AtomicBool) -> Result<(), String> {
    let device = nm::devices(conn)
        .into_iter()
        .find(|d| d.device_type == nm::DEVICE_TYPE_WIFI)
        .map(|d| d.path)
        .ok_or("No Wi-Fi adapter")?;
    let device_path = ObjectPath::try_from(device.as_str()).map_err(|e| e.to_string())?;
    let root = ObjectPath::try_from("/").map_err(|e| e.to_string())?;
    let options = HashMap::from([("persist", Value::from("volatile"))]);

    let _own = OwnJoin::of(conn, settings);
    let states = DeviceStates::of(conn, &device)?;
    if stop.load(Ordering::Relaxed) {
        return Err(GIVEN_UP.into());
    }
    let (stored, active, _): (
        OwnedObjectPath,
        OwnedObjectPath,
        HashMap<String, OwnedValue>,
    ) = nm::proxy(conn, nm::MANAGER_PATH, nm::IFACE_MANAGER)?
        .call(
            "AddAndActivateConnection2",
            &(settings, &device_path, &root, options),
        )
        .map_err(|e| nm::dbus_message(&e))?;

    let up = until_up(conn, active.as_str(), states, stop);
    let connection = nm::proxy(conn, stored.as_str(), nm::IFACE_CONNECTION)?;
    if up.is_err() {
        // One that is still trying. Any other is already gone, and then
        // this says so to nobody.
        let _ = connection.call::<_, _, ()>("Delete", &());
        return up;
    }
    let unchanged: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
    let options: HashMap<&str, Value> = HashMap::new();
    connection
        .call::<_, _, HashMap<String, OwnedValue>>("Update2", &(unchanged, TO_DISK, options))
        .map(|_| ())
        .map_err(|e| format!("Connected, but it is not saved: {}", nm::dbus_message(&e)))
}

fn delete(conn: &Connection, path: &str) -> Result<(), String> {
    nm::proxy(conn, path, nm::IFACE_CONNECTION)?
        .call("Delete", &())
        .map_err(|e| nm::dbus_message(&e))
}

/// Sign in to a company network. What it replaces ([`Company::replaces`]) goes
/// only once the new one is up: a wrong password costs nobody the right one.
/// It ends when `stop` is set.
pub fn sign_in(company: &Company, stop: &AtomicBool) -> NmResult {
    let login = posture_base_core::user::current().unwrap_or_default();
    match dbus::system() {
        Ok(conn) => sign_in_on(&conn, company, &login, stop).into(),
        Err(e) => NmResult::Failure(e),
    }
}

fn sign_in_on(
    conn: &Connection,
    company: &Company,
    login: &str,
    stop: &AtomicBool,
) -> Result<(), String> {
    let before: Vec<_> = stored_wifi(conn)
        .into_iter()
        .filter(|s| s.saved.ssid == company.ssid && company.replaces(&s.settings, login))
        .collect();
    let settings = company.connection(login, before.first().map(|b| &b.settings))?;
    let since = now();
    add(conn, &settings, stop).map_err(|e| company.why(e, since))?;
    for before in before {
        delete(conn, &before.path).map_err(|e| {
            let why = company.without_secrets(e);
            format!("Connected, but the old sign-in is still saved: {why}")
        })?;
    }
    Ok(())
}

/// Seconds since the epoch.
pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn is_hidden(settings: &Settings) -> bool {
    settings
        .get(WIRELESS)
        .and_then(|w| w.get("hidden"))
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

/// NetworkManager asks for a password after one that was not taken, and
/// then ends with "none was given". One was.
fn said_to_a_typed_password(error: String, password: &str) -> String {
    if !password.is_empty() && error == model::failure_text(REASON_NO_SECRETS) {
        model::failure_text(REASON_REFUSED)
    } else {
        error
    }
}

/// The states a device goes through, from the moment this is made. A failed
/// device is back at rest at once, with its reason gone, so the reason has
/// to come from the signal.
pub(super) struct DeviceStates(Option<zbus::MessageStream>, String);

/// A stream ends its subscription as it goes, for which it needs zbus's
/// runtime around it.
impl Drop for DeviceStates {
    fn drop(&mut self) {
        let stream = self.0.take();
        zbus::block_on(async move { drop(stream) });
    }
}

impl DeviceStates {
    pub(super) fn of(conn: &Connection, device: &str) -> Result<Self, String> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(nm::IFACE_DEVICE)
            .and_then(|b| b.member("StateChanged"))
            .and_then(|b| b.path(device.to_string()))
            .map_err(|e| e.to_string())?
            .build();
        zbus::block_on(zbus::MessageStream::for_match_rule(
            rule,
            conn.inner(),
            Some(64),
        ))
        .map(|s| DeviceStates(Some(s), device.to_string()))
        .map_err(|e| e.to_string())
    }

    /// Why the device failed since the last look, if it did.
    fn failure(&mut self) -> Option<u32> {
        let mut why = None;
        let stream = self.0.as_mut()?;
        while let Some(Some(message)) = stream.next().now_or_never() {
            let Ok(message) = message else { continue };
            if let Ok((DEVICE_FAILED, _, reason)) = message.body().deserialize::<(u32, u32, u32)>()
                && reason != 0
            {
                why = Some(reason);
            }
        }
        why
    }
}

/// Wait for an active connection to be up, or say in the row's own words why
/// it is not.
pub(super) fn until_up(
    conn: &Connection,
    active: &str,
    mut states: DeviceStates,
    stop: &AtomicBool,
) -> Result<(), String> {
    let mut deadline = Instant::now() + PATIENCE;
    let mut why = None;
    while Instant::now() < deadline {
        let state = nm::prop::<u32>(conn, active, nm::IFACE_ACTIVE, "State");
        why = states.failure().or(why);
        match state {
            // Activated.
            Some(2) => return Ok(()),
            // Deactivating, deactivated, or gone.
            Some(3 | 4) | None => {
                return Err(why.map_or("Could not connect".into(), model::failure_text));
            }
            _ => {}
        }
        if stop.load(Ordering::Relaxed) {
            // It may have come up or ended by itself since.
            let _ = nm::deactivate(conn, active);
            return Err(GIVEN_UP.into());
        }
        // NetworkManager waits two minutes for an answer, and then ends it.
        if nm::prop::<u32>(conn, &states.1, nm::IFACE_DEVICE, "State") == Some(DEVICE_ASKS) {
            deadline = Instant::now() + PATIENCE;
        }
        std::thread::sleep(LOOK_EVERY);
    }
    Err("The network did not answer".into())
}

#[cfg(test)]
mod tests;
