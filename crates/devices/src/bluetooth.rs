//! Bluetooth, followed by BlueZ's own signals, with a pairing agent.
//!
//! The section used to read a snapshot when the panel opened and poll it
//! every 2 s while a scan ran, so headphones that connected on their own
//! showed up only on the next open, and a scan was ten seconds of timers.
//! This holds one system-bus connection on the shared runtime instead: every
//! `PropertiesChanged`, `InterfacesAdded` and `InterfacesRemoved` BlueZ
//! sends marks the picture dirty, a burst settles for [`SETTLE`], and one
//! `GetManagedObjects` re-reads it. Nothing polls; with the panel closed
//! and no device changing, the thread sleeps.
//!
//! Actions run as their own tasks, so a connect that takes ten seconds to
//! time out holds nothing else up. What each device is doing (connecting,
//! pairing, a code to confirm, the reason it failed) is [`Op`], part of the
//! state the panel draws, so a failure stays on its row until dismissed.
//!
//! # Pairing
//!
//! Connecting a device that was never paired needs an agent: BlueZ asks it
//! to confirm a six-digit code both sides show, or to show a code the user
//! types on a keyboard. [`Agent`] is served at [`AGENT_PATH`] for the life
//! of the connection but registered with BlueZ only for the length of a
//! pair the user started, so it never answers for another program's
//! pairing and never auto-accepts anything outside one.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};
use zbus::{Connection, MatchRule, MessageStream, Proxy};

use posture_base_core::service::{Changes, Demand, Observed, Wanted, reconnect_async};

use posture_system::rfkill;

pub mod blocking;
mod made_up;
use blocking::{Device, Managed, Snapshot};
pub use made_up::made_up;

const SERVICE: &str = "org.bluez";
const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
const IFACE_DEVICE: &str = "org.bluez.Device1";
const IFACE_BATTERY: &str = "org.bluez.Battery1";
const IFACE_AGENT_MANAGER: &str = "org.bluez.AgentManager1";
const IFACE_OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const AGENT_PATH: &str = "/dev/posture/bluetooth/agent";

/// How long a burst of BlueZ signals settles before the one re-read.
const SETTLE: Duration = Duration::from_millis(80);

/// What a device is doing, by address.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Connecting,
    Disconnecting,
    Pairing,
    Forgetting,
    /// Both sides show this code; the user says whether they match.
    Confirm(String),
    /// Type this code on the device (a keyboard), then Enter.
    Show(String),
    /// Why the last action failed, in words for a person.
    Failed(String),
}

impl Op {
    pub fn busy(&self) -> bool {
        matches!(
            self,
            Op::Connecting | Op::Disconnecting | Op::Pairing | Op::Forgetting
        )
    }
}

/// Everything the section draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BtState {
    pub snapshot: Snapshot,
    pub ops: BTreeMap<String, Op>,
    /// Why the snapshot has no adapter, when it has none.
    pub missing: Missing,
    /// What holds the radio off, besides its own switch.
    pub block: Option<rfkill::Block>,
}

/// Why there is no adapter to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Missing {
    /// Nobody has been asked yet.
    #[default]
    Unread,
    /// This computer has none.
    Adapter,
    /// It has one, and the system comes without BlueZ.
    Service,
    /// BlueZ is there and does not run, or does not answer.
    Answer,
}

impl Missing {
    /// What is missing when BlueZ named no adapter. `answered` is whether it
    /// said so itself.
    fn when(answered: bool, in_kernel: bool, startable: bool) -> Missing {
        match (answered, in_kernel, startable) {
            (true, ..) | (_, false, _) => Missing::Adapter,
            (false, true, false) => Missing::Service,
            (false, true, true) => Missing::Answer,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Power(bool),
    Connect(String),
    Disconnect(String),
    /// Pair, trust, then connect: what a click on a nearby device means.
    Pair(String),
    Forget(String),
    /// Search for new devices, or stop. Pages do not send it: they say
    /// that they want it ([`BluetoothService::want_search`]).
    Discover(bool),
    /// Whether the device may connect by itself.
    Trust {
        mac: String,
        on: bool,
    },
    /// Start BlueZ, when it does not run.
    TryAgain,
    /// Every radio back on, Wi-Fi too.
    LeaveAirplane,
    /// The user's answer to a code to confirm.
    Answer {
        mac: String,
        accept: bool,
    },
    /// Clear a failure off its row.
    Dismiss(String),
    /// Set BlueZ's `Alias` for the device; empty gives it back its own name.
    Rename {
        mac: String,
        alias: String,
    },
}

/// How long a search goes on when no page wants it: settings open while the
/// launcher closes, and a search that stops in between forgets who it found.
const LINGER: Duration = Duration::from_secs(2);

pub struct BluetoothService {
    state: Rc<Observed<BtState>>,
    commands: async_channel::Sender<Command>,
    search: Demand,
    /// What a fixture was sent.
    sent: Option<async_channel::Receiver<Command>>,
}

impl BluetoothService {
    pub fn start() -> Rc<Self> {
        // The pictures name a state; dev/leak-soak.sh says 1: a scan that
        // never settles, so the section rebuilds its rows as it does beside a
        // busy street.
        if let Some(name) = posture_base_core::demo::var("POSTURE_FAKE_BLUETOOTH") {
            return made_up(&name).map_or_else(Self::churning, Self::fixture);
        }
        let (state_tx, state_rx) = async_channel::unbounded::<BtState>();
        let (cmd_tx, cmd_rx) = async_channel::unbounded::<Command>();
        posture_base_core::spawn::spawn_tokio("bluetooth", run(state_tx, cmd_rx));
        let service = Self::over(BtState::default(), cmd_tx, None);
        service.state.follow(state_rx);
        service
    }

    fn over(
        state: BtState,
        commands: async_channel::Sender<Command>,
        sent: Option<async_channel::Receiver<Command>>,
    ) -> Rc<Self> {
        let search = Demand::lingering(LINGER, {
            let commands = commands.clone();
            move |on| put(&commands, Command::Discover(on))
        });
        Rc::new(BluetoothService {
            state: Rc::new(Observed::new(state)),
            commands,
            search,
            sent,
        })
    }

    /// A service that never touches BlueZ: `state` is what it reports, and
    /// [`Self::sent`] has what it was told.
    pub fn fixture(state: BtState) -> Rc<Self> {
        let (commands, sent) = async_channel::unbounded();
        Self::over(state, commands, Some(sent))
    }

    /// BlueZ's next answer, for a fixture.
    pub fn set_fixture(&self, state: BtState) {
        self.state.set_if_changed(state);
    }

    /// What a fixture was sent since the last time.
    pub fn sent(&self) -> Vec<Command> {
        let next = || self.sent.as_ref()?.try_recv().ok();
        std::iter::from_fn(next).collect()
    }

    /// Search for new devices for as long as the answer is kept. The launcher
    /// and the settings may both want it.
    pub fn want_search(&self) -> Wanted {
        self.search.want()
    }

    /// Search anew, for whoever wants it already.
    pub fn search_again(&self) {
        if self.search.is_on() {
            self.send(Command::Discover(true));
        }
    }

    /// A fixture whose nearby devices come, go and reorder twice a second:
    /// every group the section draws changes, so every row is rebuilt.
    pub fn churning() -> Rc<Self> {
        let service = Self::fixture(churn_state(0));
        let weak = Rc::downgrade(&service);
        let mut tick = 0u32;
        glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            let Some(service) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            tick += 1;
            service.state.set(churn_state(tick));
            glib::ControlFlow::Continue
        });
        service
    }

    /// The observers of this service's state.
    pub fn changes(&self) -> &Changes {
        self.state.changes()
    }

    pub fn state(&self) -> BtState {
        self.state.with(Clone::clone)
    }

    pub fn send(&self, command: Command) {
        put(&self.commands, command);
    }
}

fn put(commands: &async_channel::Sender<Command>, command: Command) {
    if commands.try_send(command).is_err() {
        log::warn!("bluetooth: command dropped, thread is gone");
    }
}

// ── The thread ─────────────────────────────────────────────────────────

async fn run(state_tx: async_channel::Sender<BtState>, commands: async_channel::Receiver<Command>) {
    let wanted = AtomicBool::new(false);
    reconnect_async(
        "bluetooth",
        || session(&state_tx, &commands, &wanted),
        |_| {
            // Unbounded: this only fails once the panel is gone.
            let _ = state_tx.try_send(BtState {
                missing: Missing::Answer,
                ..BtState::default()
            });
            true
        },
    )
    .await;
}

/// BlueZ's search, as this connection has it. An adapter that is off takes no
/// search and forgets the one it had, so a page that is open when Bluetooth is
/// turned on gets its search then.
#[derive(Default)]
struct Search {
    on: bool,
}

impl Search {
    /// What to tell the adapter now, if anything.
    fn step(&mut self, wanted: bool, ready: bool) -> Option<bool> {
        if !ready {
            self.on = false;
            return None;
        }
        (std::mem::replace(&mut self.on, wanted) != wanted).then_some(wanted)
    }
}

/// What the tasks and the agent share with the loop.
#[derive(Clone)]
struct Shared {
    conn: Connection,
    ops: Arc<Mutex<BTreeMap<String, Op>>>,
    answers: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>>,
    /// Ask the loop to send the state again: an op moved.
    push: tokio::sync::mpsc::UnboundedSender<()>,
}

impl Shared {
    fn set(&self, mac: &str, op: Option<Op>) {
        if let Ok(mut ops) = self.ops.lock() {
            match op {
                Some(op) => ops.insert(mac.to_string(), op),
                None => ops.remove(mac),
            };
        }
        let _ = self.push.send(());
    }
}

async fn session(
    state_tx: &async_channel::Sender<BtState>,
    commands: &async_channel::Receiver<Command>,
    wanted: &AtomicBool,
) -> Result<(), String> {
    let conn = Connection::system()
        .await
        .map_err(|e| format!("system bus: {e}"))?;
    let (push, mut pushed) = tokio::sync::mpsc::unbounded_channel::<()>();
    let shared = Shared {
        conn: conn.clone(),
        ops: Arc::default(),
        answers: Arc::default(),
        push,
    };
    conn.object_server()
        .at(
            AGENT_PATH,
            Agent {
                shared: shared.clone(),
            },
        )
        .await
        .map_err(|e| format!("agent object: {e}"))?;

    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SERVICE)
        .map_err(|e| e.to_string())?
        .build();
    let mut signals = MessageStream::for_match_rule(rule, &conn, Some(256))
        .await
        .map_err(|e| format!("signals: {e}"))?;

    // BlueZ that starts or ends: it says nothing itself when it is killed.
    let bus = zbus::fdo::DBusProxy::new(&conn)
        .await
        .map_err(|e| format!("bus: {e}"))?;
    let mut owners = bus
        .receive_name_owner_changed_with_args(&[(0, SERVICE)])
        .await
        .map_err(|e| format!("owner: {e}"))?;

    let mut search = Search::default();
    let mut read = fetch(&conn, &bus).await;
    loop {
        emit(state_tx, &read, &shared).await?;
        // Off the loop, as every action.
        let ready = read.snapshot.powered;
        if let Some(on) = search.step(wanted.load(Ordering::Relaxed), ready) {
            discover(on, &shared, &read.snapshot);
        }
        tokio::select! {
            _ = owners.next() => read = fetch(&conn, &bus).await,
            message = signals.next() => {
                if message.is_none() {
                    return Err("bus closed".into());
                }
                // A connect is a dozen property changes; read once, after.
                let settle = tokio::time::sleep(SETTLE);
                tokio::pin!(settle);
                loop {
                    tokio::select! {
                        _ = &mut settle => break,
                        more = signals.next() => if more.is_none() {
                            return Err("bus closed".into());
                        },
                    }
                }
                read = fetch(&conn, &bus).await;
            }
            command = commands.recv() => {
                let Ok(command) = command else { return Ok(()) };
                if let Command::Discover(on) = command {
                    // Said again, it searches anew.
                    search.on = !on;
                    wanted.store(on, Ordering::Relaxed);
                } else {
                    handle(command, &shared, &read.snapshot);
                }
            }
            _ = pushed.recv() => {}
        }
    }
}

/// One look at BlueZ and at what holds its radio.
struct Read {
    snapshot: Snapshot,
    missing: Missing,
    block: Option<rfkill::Block>,
}

async fn emit(
    tx: &async_channel::Sender<BtState>,
    read: &Read,
    shared: &Shared,
) -> Result<(), String> {
    let ops = shared.ops.lock().map(|o| o.clone()).unwrap_or_default();
    tx.send(BtState {
        snapshot: read.snapshot.clone(),
        ops,
        missing: read.missing,
        block: read.block,
    })
    .await
    .map_err(|_| "the panel hung up".to_string())
}

async fn fetch(conn: &Connection, bus: &zbus::fdo::DBusProxy<'_>) -> Read {
    let objects = objects(conn).await;
    let snapshot = objects.as_ref().map(blocking::parse).unwrap_or_default();
    let missing = if snapshot.available {
        Missing::default()
    } else {
        let startable = bus
            .list_activatable_names()
            .await
            .is_ok_and(|names| names.iter().any(|n| n.as_str() == SERVICE));
        Missing::when(objects.is_some(), rfkill::bluetooth_adapter(), startable)
    };
    let block = rfkill::bluetooth_block(&rfkill::radios(), snapshot.powered);
    Read {
        snapshot,
        missing,
        block,
    }
}

/// How long BlueZ may take to list what it knows.
const PATIENCE: Duration = Duration::from_secs(5);

/// Without starting BlueZ: whoever stopped it meant to, and a page has a
/// button to start it.
async fn objects(conn: &Connection) -> Option<Managed> {
    let proxy = Proxy::new(conn, SERVICE, "/", IFACE_OBJECT_MANAGER)
        .await
        .ok()?;
    let flags = zbus::proxy::MethodFlags::NoAutoStart.into();
    let answer = proxy.call_with_flags::<_, _, Managed>("GetManagedObjects", flags, &());
    match tokio::time::timeout(PATIENCE, answer).await {
        Ok(Ok(objects)) => objects,
        Ok(Err(e)) => {
            log::debug!("bluetooth: GetManagedObjects: {e}");
            None
        }
        Err(_) => {
            log::warn!("bluetooth: BlueZ does not answer");
            None
        }
    }
}

fn discover(on: bool, shared: &Shared, snapshot: &Snapshot) {
    let Some(adapter) = snapshot.adapter.clone() else {
        return;
    };
    let conn = shared.conn.clone();
    tokio::spawn(async move {
        let method = if on {
            "StartDiscovery"
        } else {
            "StopDiscovery"
        };
        if let Err(e) = call(&conn, &adapter, IFACE_ADAPTER, method, &()).await {
            // Already in the state asked for: nothing to tell anyone.
            log::debug!("bluetooth: {method}: {e}");
        }
    });
}

fn handle(command: Command, shared: &Shared, snapshot: &Snapshot) {
    let path_of = |mac: &str| {
        snapshot
            .devices
            .iter()
            .find(|d| d.mac == mac)
            .map(|d| d.path.clone())
    };
    let adapter = snapshot.adapter.clone();
    let shared = shared.clone();
    match command {
        Command::Answer { mac, accept } => {
            let sender = shared.answers.lock().ok().and_then(|mut a| a.remove(&mac));
            if let Some(sender) = sender {
                let _ = sender.send(accept);
            }
        }
        Command::Dismiss(mac) => {
            let failed = shared
                .ops
                .lock()
                .is_ok_and(|ops| matches!(ops.get(&mac), Some(Op::Failed(_))));
            if failed {
                shared.set(&mac, None);
            }
        }
        Command::Power(on) => {
            // The tile's blocking setter, on a plain thread: zbus's blocking
            // calls must not run on this runtime's own thread.
            std::thread::spawn(move || {
                // A radio that is held off has no adapter on some computers:
                // letting go of it brings one, and BlueZ says so.
                if on {
                    rfkill::unblock_bluetooth();
                }
                let done = adapter.map(|a| blocking::set_adapter_powered(&a, on));
                if let Some(Err(e)) = done {
                    log::warn!("bluetooth: power {on}: {e}");
                }
            });
        }
        // The loop's own.
        Command::Discover(_) => {}
        Command::TryAgain => {
            tokio::spawn(async move {
                let Ok(bus) = zbus::fdo::DBusProxy::new(&shared.conn).await else {
                    return;
                };
                let Ok(name) = zbus::names::WellKnownName::try_from(SERVICE) else {
                    return;
                };
                if let Err(e) = bus.start_service_by_name(name, 0).await {
                    log::warn!("bluetooth: BlueZ does not start: {e}");
                }
            });
        }
        Command::LeaveAirplane => {
            // Blocking calls, so on a plain thread as well.
            std::thread::spawn(|| {
                use crate::network::{NmResult, snapshot};
                if let NmResult::Failure(e) = snapshot::set_airplane(false) {
                    log::warn!("bluetooth: airplane mode off: {e}");
                }
            });
        }
        Command::Trust { mac, on } => {
            let Some(path) = path_of(&mac) else { return };
            tokio::spawn(async move {
                if let Err(e) = trust(&shared.conn, &path, on).await {
                    shared.set(&mac, Some(Op::Failed(e)));
                }
            });
        }
        Command::Rename { mac, alias } => {
            let Some(path) = path_of(&mac) else { return };
            tokio::spawn(async move {
                // BlueZ resets the alias to the device's own name when it is
                // set to the empty string.
                let body = (
                    IFACE_DEVICE,
                    "Alias",
                    zbus::zvariant::Value::from(alias.as_str()),
                );
                let result = call(
                    &shared.conn,
                    &path,
                    "org.freedesktop.DBus.Properties",
                    "Set",
                    &body,
                )
                .await;
                if let Err(e) = result {
                    shared.set(&mac, Some(Op::Failed(e)));
                }
            });
        }
        Command::Connect(mac) | Command::Disconnect(mac) | Command::Forget(mac)
            if path_of(&mac).is_none() =>
        {
            shared.set(&mac, Some(Op::Failed("The device is gone.".into())));
        }
        Command::Connect(mac) => {
            let path = path_of(&mac).unwrap_or_default();
            shared.set(&mac, Some(Op::Connecting));
            tokio::spawn(async move {
                let result = call(&shared.conn, &path, IFACE_DEVICE, "Connect", &()).await;
                shared.set(&mac, result.err().map(Op::Failed));
            });
        }
        Command::Disconnect(mac) => {
            let path = path_of(&mac).unwrap_or_default();
            shared.set(&mac, Some(Op::Disconnecting));
            tokio::spawn(async move {
                let result = call(&shared.conn, &path, IFACE_DEVICE, "Disconnect", &()).await;
                shared.set(&mac, result.err().map(Op::Failed));
            });
        }
        Command::Forget(mac) => {
            let (Some(path), Some(adapter)) = (path_of(&mac), adapter) else {
                return;
            };
            shared.set(&mac, Some(Op::Forgetting));
            tokio::spawn(async move {
                let result = match ObjectPath::try_from(path.as_str()) {
                    Ok(p) => {
                        call(&shared.conn, &adapter, IFACE_ADAPTER, "RemoveDevice", &(p,)).await
                    }
                    Err(e) => Err(e.to_string()),
                };
                shared.set(&mac, result.err().map(Op::Failed));
            });
        }
        Command::Pair(mac) => {
            let Some(path) = path_of(&mac) else {
                shared.set(&mac, Some(Op::Failed("The device is gone.".into())));
                return;
            };
            shared.set(&mac, Some(Op::Pairing));
            tokio::spawn(async move {
                let result = pair(&shared, &path).await;
                shared.set(&mac, result.err().map(Op::Failed));
            });
        }
    }
}

/// Register the agent, pair, trust, connect; unregister whatever happened.
async fn pair(shared: &Shared, path: &str) -> Result<(), String> {
    let agent = ObjectPath::try_from(AGENT_PATH).map_err(|e| e.to_string())?;
    call(
        &shared.conn,
        "/org/bluez",
        IFACE_AGENT_MANAGER,
        "RegisterAgent",
        &(&agent, "KeyboardDisplay"),
    )
    .await?;
    let result = async {
        call(&shared.conn, path, IFACE_DEVICE, "Pair", &()).await?;
        // Trusted, so it may reconnect by itself next time, as every
        // desktop's pairing does.
        trust(&shared.conn, path, true).await?;
        call(&shared.conn, path, IFACE_DEVICE, "Connect", &()).await
    }
    .await;
    let _ = call(
        &shared.conn,
        "/org/bluez",
        IFACE_AGENT_MANAGER,
        "UnregisterAgent",
        &(&agent,),
    )
    .await;
    result
}

async fn trust(conn: &Connection, path: &str, on: bool) -> Result<(), String> {
    Proxy::new(conn, SERVICE, path, IFACE_DEVICE)
        .await
        .map_err(|e| e.to_string())?
        .set_property("Trusted", on)
        .await
        .map_err(|e| e.to_string())
}

async fn call<B>(
    conn: &Connection,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Result<(), String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let proxy = Proxy::new(conn, SERVICE, path, iface)
        .await
        .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>(method, body)
        .await
        .map_err(|e| match &e {
            zbus::Error::MethodError(name, detail, _) => {
                reason(name.as_str(), detail.as_deref().unwrap_or_default())
            }
            other => reason("", &other.to_string()),
        })
}

/// The churning fixture at `tick`: two paired devices, one connected, and a
/// nearby crowd whose members and signal order change every tick.
fn churn_state(tick: u32) -> BtState {
    let dev = |n: u32, name: &str, connected: bool, paired: bool, rssi: Option<i16>| Device {
        path: format!("/org/bluez/hci0/dev_00_00_00_00_00_{n:02X}"),
        mac: format!("00:00:00:00:00:{n:02X}"),
        name: name.to_string(),
        icon_hint: None,
        connected,
        paired,
        trusted: paired,
        battery: None,
        rssi,
        named: true,
    };
    let mut devices = vec![
        dev(1, "Keyboard", true, true, None),
        dev(2, "Headphones", false, true, None),
    ];
    for i in 0..6u32 {
        let n = 16 + (tick + i) % 12;
        let rssi = -30 - ((tick * 7 + i * 13) % 60) as i16;
        devices.push(dev(n, &format!("Phone {n}"), false, false, Some(rssi)));
    }
    BtState {
        snapshot: Snapshot {
            available: true,
            powered: true,
            discovering: true,
            devices,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// A BlueZ error in words for a person. BlueZ's names are precise and its
/// messages are for a log (`br-connection-page-timeout`); the row says what
/// happened and, where there is one, what to do.
pub fn reason(name: &str, message: &str) -> String {
    let short = name.rsplit('.').next().unwrap_or_default();
    let m = message.to_ascii_lowercase();
    let text = if m.contains("page-timeout")
        || m.contains("host is down")
        || short == "ConnectionAttemptFailed" && m.contains("timeout")
    {
        "Not responding. Is it on and in range?"
    } else if m.contains("profile-unavailable") || m.contains("protocol not available") {
        "It offers nothing this computer can use."
    } else if short == "AuthenticationCanceled" || m.contains("canceled") || m.contains("cancelled")
    {
        "Pairing was cancelled."
    } else if short == "AuthenticationTimeout" {
        "Pairing timed out. Try again with the device in pairing mode."
    } else if short.starts_with("Authentication") || short == "Rejected" {
        "Pairing was declined."
    } else if short == "AlreadyExists" {
        "Already paired."
    } else if short == "InProgress" {
        "Already in progress."
    } else if short == "NotReady" {
        "Bluetooth is not ready yet."
    } else if short == "DoesNotExist" || short == "UnknownObject" {
        "The device is gone."
    } else if m.contains("abort-by-local") {
        "The connection was cancelled."
    } else if short == "ConnectionAttemptFailed" {
        "Could not connect."
    } else if !message.is_empty() {
        return capitalised(message);
    } else {
        "Something went wrong."
    };
    text.to_string()
}

fn capitalised(s: &str) -> String {
    let mut chars = s.trim().chars();
    match chars.next() {
        Some(first) => {
            let rest: String = chars.collect();
            let mut out: String = first.to_uppercase().collect();
            out.push_str(rest.trim_end_matches('.'));
            out.push('.');
            out
        }
        None => String::new(),
    }
}

/// The address in a device's object path (`…/dev_AA_BB_CC_DD_EE_FF`).
pub fn mac_of(path: &str) -> Option<String> {
    let tail = path.rsplit('/').next()?.strip_prefix("dev_")?;
    (tail.len() == 17).then(|| tail.replace('_', ":"))
}

/// A six-digit passkey as it is shown on both sides.
pub fn passkey(code: u32) -> String {
    let s = format!("{code:06}");
    format!("{} {}", &s[..3], &s[3..])
}

// ── The agent ──────────────────────────────────────────────────────────

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

struct Agent {
    shared: Shared,
}

impl Agent {
    fn mac(device: &OwnedObjectPath) -> Result<String, AgentError> {
        mac_of(device.as_str()).ok_or_else(|| AgentError::Rejected("unknown device".into()))
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    /// Legacy PIN pairing (pre-2.1 devices). Declined: there is no field for
    /// it, and such devices pair with a fixed PIN from their manual.
    fn request_pin_code(&self, _device: OwnedObjectPath) -> Result<String, AgentError> {
        Err(AgentError::Rejected("PIN pairing is not supported".into()))
    }

    fn display_pin_code(&self, device: OwnedObjectPath, pincode: String) -> Result<(), AgentError> {
        self.shared
            .set(&Self::mac(&device)?, Some(Op::Show(pincode)));
        Ok(())
    }

    fn request_passkey(&self, _device: OwnedObjectPath) -> Result<u32, AgentError> {
        Err(AgentError::Rejected(
            "passkey entry is not supported".into(),
        ))
    }

    /// A keyboard: the user types this on it.
    fn display_passkey(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
        _entered: u16,
    ) -> Result<(), AgentError> {
        self.shared
            .set(&Self::mac(&device)?, Some(Op::Show(self::passkey(passkey))));
        Ok(())
    }

    /// Both sides show a code; the row asks the user whether they match.
    async fn request_confirmation(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
    ) -> Result<(), AgentError> {
        let mac = Self::mac(&device)?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Ok(mut answers) = self.shared.answers.lock() {
            answers.insert(mac.clone(), tx);
        }
        self.shared
            .set(&mac, Some(Op::Confirm(self::passkey(passkey))));
        let accepted = rx.await.unwrap_or(false);
        self.shared.set(&mac, Some(Op::Pairing));
        if accepted {
            Ok(())
        } else {
            Err(AgentError::Rejected("the codes did not match".into()))
        }
    }

    /// "Just works" pairing the user started from the row.
    fn request_authorization(&self, _device: OwnedObjectPath) -> Result<(), AgentError> {
        Ok(())
    }

    /// Only registered during a pair the user started, so a service on that
    /// device is the user's choice.
    fn authorize_service(&self, _device: OwnedObjectPath, _uuid: String) -> Result<(), AgentError> {
        Ok(())
    }

    fn cancel(&self) {
        if let Ok(mut answers) = self.shared.answers.lock() {
            answers.clear();
        }
        let confirming: Vec<String> = self
            .shared
            .ops
            .lock()
            .map(|ops| {
                ops.iter()
                    .filter(|(_, op)| matches!(op, Op::Confirm(_) | Op::Show(_)))
                    .map(|(mac, _)| mac.clone())
                    .collect()
            })
            .unwrap_or_default();
        for mac in confirming {
            self.shared.set(&mac, Some(Op::Pairing));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_what_happened() {
        assert_eq!(
            reason("org.bluez.Error.Failed", "br-connection-page-timeout"),
            "Not responding. Is it on and in range?"
        );
        assert_eq!(
            reason(
                "org.bluez.Error.Failed",
                "br-connection-profile-unavailable"
            ),
            "It offers nothing this computer can use."
        );
        assert_eq!(
            reason("org.bluez.Error.AuthenticationFailed", ""),
            "Pairing was declined."
        );
        assert_eq!(
            reason("org.bluez.Error.AuthenticationCanceled", ""),
            "Pairing was cancelled."
        );
        assert_eq!(
            reason("org.bluez.Error.InProgress", "In Progress"),
            "Already in progress."
        );
        assert_eq!(
            reason("org.bluez.Error.NotReady", "Resource Not Ready"),
            "Bluetooth is not ready yet."
        );
        // Anything unknown keeps BlueZ's own words, as a sentence.
        assert_eq!(
            reason("org.bluez.Error.Failed", "input/output error"),
            "Input/output error."
        );
        assert_eq!(reason("", ""), "Something went wrong.");
    }

    #[test]
    fn a_missing_adapter_has_a_reason() {
        assert_eq!(Missing::when(true, true, true), Missing::Adapter);
        assert_eq!(Missing::when(false, false, true), Missing::Adapter);
        assert_eq!(Missing::when(false, true, false), Missing::Service);
        assert_eq!(Missing::when(false, true, true), Missing::Answer);
    }

    /// A page that is open when Bluetooth goes on gets its search then, and
    /// again after it was off for a while.
    #[test]
    fn a_wanted_search_starts_when_the_adapter_can() {
        let mut search = Search::default();
        assert_eq!(search.step(true, false), None);
        assert_eq!(search.step(true, true), Some(true));
        assert_eq!(search.step(true, true), None);
        assert_eq!(search.step(true, false), None);
        assert_eq!(search.step(true, true), Some(true));
        assert_eq!(search.step(false, true), Some(false));
        assert_eq!(search.step(false, true), None);
    }

    #[test]
    fn a_device_path_carries_its_address() {
        assert_eq!(
            mac_of("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").as_deref(),
            Some("AA:BB:CC:DD:EE:FF")
        );
        assert_eq!(mac_of("/org/bluez/hci0"), None);
    }

    #[test]
    fn a_passkey_is_six_digits_in_two_groups() {
        assert_eq!(passkey(42), "000 042");
        assert_eq!(passkey(123456), "123 456");
    }
}
