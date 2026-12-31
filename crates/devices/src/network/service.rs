//! The network as every page draws it: one state, and one watch.
//!
//! The launcher's page and the settings' are two views of the same things, so
//! what goes on (a join, a scan, why one failed) is kept here and not in a
//! page. Each view says what it wants for as long as it is on screen, and
//! counts itself out when it goes ([`Demand`]):
//!
//! - [`NetworkService::want_state`]: NetworkManager's change signals are
//!   followed and the state is read again after each burst.
//! - [`NetworkService::want_networks`]: that, and networks in range are looked
//!   for, now and every [`RESCAN`].
//!
//! With nobody left there is no subscription, no scan and no timer. A
//! fixture ([`NetworkService::fixture`]) never touches the bus: it keeps what
//! it was told ([`NetworkService::sent`]).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use posture_base_core::logring::unnamed;
use posture_base_core::service::{Changes, Demand, Observed, Wanted};
use posture_base_core::spawn::{Timeout, spawn_work};
use posture_system::apps::defaults;

use super::company::Company;
use super::model::{Failure, Missing, Snapshot};
use super::vpn_file::{Fault, VpnFile};
use super::{NmResult, fixture, join, snapshot, tailscale, vpn, vpn_file, watch};

/// How long after the last change signal the state is read again: a scan or a
/// join is a burst of signals, and one read covers the burst.
const SETTLE: Duration = Duration::from_millis(120);

/// How long a scan may take before nobody waits for it any more.
const SCAN_PATIENCE: Duration = Duration::from_secs(8);

/// How often networks in range are looked for while a page shows them.
pub const RESCAN: Duration = Duration::from_secs(30);

/// How long everything goes on when nobody wants it: settings open while the
/// launcher closes.
const LINGER: Duration = Duration::from_secs(2);

/// What there is to draw.
#[derive(Clone, Default, PartialEq)]
pub struct NetState {
    pub snap: Snapshot,
    pub tailscale: Option<tailscale::Status>,
    /// The network a join was asked for, until it is up or has failed.
    pub joining: Option<String>,
    /// Why the last join failed.
    pub failure: Option<Failure>,
    /// How the last join ended, for a screen reader, and which one it was.
    pub ended: Option<(u64, String)>,
    /// Somebody waits for a scan.
    pub scanning: bool,
    /// Why a VPN did not come up, by its path.
    pub vpn_errors: BTreeMap<String, String>,
    /// A VPN's file on its way in.
    pub vpn_file: Option<Adding>,
}

/// How far a VPN from a file is.
#[derive(Clone)]
pub enum Adding {
    Reading,
    /// It was read, and waits for Add.
    Ready(Arc<VpnFile>),
    Saving(Arc<VpnFile>),
    /// It could not be read.
    Bad(Fault),
    /// NetworkManager did not take it.
    Refused(Arc<VpnFile>, Fault),
}

impl PartialEq for Adding {
    fn eq(&self, other: &Self) -> bool {
        use Adding::{Bad, Reading, Ready, Refused, Saving};
        match (self, other) {
            (Reading, Reading) => true,
            (Ready(a), Ready(b)) | (Saving(a), Saving(b)) => Arc::ptr_eq(a, b),
            (Bad(a), Bad(b)) => a == b,
            (Refused(a, x), Refused(b, y)) => Arc::ptr_eq(a, b) && x == y,
            _ => false,
        }
    }
}

/// What a network's row and the forms ask for. Without `Debug`: it holds a
/// password.
#[derive(Clone, PartialEq)]
pub enum Ask {
    /// Bring up the saved connection at this path.
    Saved(String),
    /// Join a network.
    Join {
        ssid: String,
        /// Empty for an open one.
        password: String,
        /// The access point's label.
        security: String,
        /// It does not broadcast its name.
        hidden: bool,
    },
    /// Sign in to a company network.
    Company(Box<Company>),
    /// Leave the network in use, or give up the one coming up.
    Stop,
}

/// What a page changes. Without `Debug`, as [`Ask`]. A connection goes by its
/// path, an adapter by its kernel name.
#[derive(Clone, PartialEq)]
pub enum Command {
    Wifi(bool),
    Airplane(bool),
    Scan,
    Network(Ask),
    Forget(String),
    Autoconnect {
        connection: String,
        on: bool,
    },
    Metered {
        connection: String,
        device: String,
        on: bool,
    },
    PowerSaving {
        connection: String,
        on: bool,
    },
    /// Bring the VPN at this path up or down.
    Vpn {
        connection: String,
        on: bool,
    },
    RemoveVpn(String),
    /// Read a VPN's file. Nothing is saved.
    ReadVpn(PathBuf),
    /// Save what was read, under this name.
    AddVpn(String),
    /// Forget what was read.
    DropVpn,
    Tailscale(bool),
    /// All traffic through this peer, or through none.
    ExitNode(Option<String>),
    /// Bring an adapter up or down.
    Adapter {
        device: String,
        on: bool,
    },
    /// Leave an adapter alone until it is unplugged.
    Block {
        device: String,
        on: bool,
    },
    /// Open the page where a café wants one to sign in.
    SignIn,
    /// `nm-connection-editor`, on the connection with this UUID if any.
    Editor(Option<String>),
}

pub struct NetworkService {
    me: Weak<NetworkService>,
    state: Observed<NetState>,
    refresh: Demand,
    scan: Demand,
    watch: RefCell<Option<watch::Watch>>,
    reading: Cell<bool>,
    reread: Cell<bool>,
    settle: Timeout,
    rescan: Timeout,
    patience: Timeout,
    /// The scan before the one that is waited for.
    scan_from: Cell<i64>,
    /// Counts the joins asked for and given up: the answer to an earlier one
    /// says nothing about the one now.
    attempt: Cell<u64>,
    /// The same, for a VPN's file.
    vpn_attempt: Cell<u64>,
    /// Set to end the join that runs.
    stop: RefCell<Option<Arc<AtomicBool>>>,
    /// What a fixture was told; `None` on a real network.
    sent: Option<RefCell<Vec<Command>>>,
}

impl NetworkService {
    /// The network of this computer, or the state that
    /// `POSTURE_NET_FIXTURE` names. It is read once, so that no page is empty
    /// on its first frame.
    pub fn start() -> Rc<Self> {
        if let Some(name) = fixture::requested() {
            return Self::fixture(fixture::state(&name));
        }
        let service = Self::over(NetState::default(), None);
        service.refresh();
        service
    }

    /// A service that never touches a network: `state` is what it reports.
    pub fn fixture(state: NetState) -> Rc<Self> {
        Self::over(state, Some(RefCell::default()))
    }

    fn over(state: NetState, sent: Option<RefCell<Vec<Command>>>) -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let demand = |turn: fn(&Self, bool)| {
                let me = me.clone();
                Demand::lingering(LINGER, move |on| {
                    if let Some(service) = me.upgrade() {
                        turn(&service, on);
                    }
                })
            };
            NetworkService {
                me: me.clone(),
                state: Observed::new(state),
                refresh: demand(Self::follow),
                scan: demand(Self::look),
                watch: RefCell::default(),
                reading: Cell::default(),
                reread: Cell::default(),
                settle: Timeout::new(),
                rescan: Timeout::new(),
                patience: Timeout::new(),
                scan_from: Cell::new(-1),
                attempt: Cell::default(),
                vpn_attempt: Cell::default(),
                stop: RefCell::default(),
                sent,
            }
        })
    }

    /// The next answer, for a fixture.
    pub fn set_fixture(&self, state: NetState) {
        self.state.set_if_changed(state);
    }

    /// What a fixture was told since the last time.
    pub fn sent(&self) -> Vec<Command> {
        self.sent.as_ref().map(RefCell::take).unwrap_or_default()
    }

    pub fn changes(&self) -> &Changes {
        self.state.changes()
    }

    pub fn state(&self) -> NetState {
        self.state.with(Clone::clone)
    }

    /// Follow the network for as long as the answer is kept.
    pub fn want_state(&self) -> Wanted {
        self.refresh.want()
    }

    /// Look for networks in range too, for as long as the answer is kept.
    pub fn want_networks(&self) -> [Wanted; 2] {
        [self.refresh.want(), self.scan.want()]
    }

    /// Whether the network is followed, and whether networks are looked for.
    pub fn runs(&self) -> (bool, bool) {
        (self.refresh.is_on(), self.scan.is_on())
    }

    fn update(&self, change: impl FnOnce(&mut NetState)) {
        let mut state = self.state();
        change(&mut state);
        self.state.set_if_changed(state);
    }

    fn is_fixture(&self) -> bool {
        self.sent.is_some()
    }

    // ── Reading ────────────────────────────────────────────────────────

    fn follow(&self, on: bool) {
        self.watch.take();
        if !on {
            self.settle.cancel();
            return;
        }
        if self.is_fixture() {
            return;
        }
        let (tx, rx) = async_channel::bounded::<()>(1);
        *self.watch.borrow_mut() = Some(watch::start(tx));
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            while rx.recv().await.is_ok() {
                let Some(service) = me.upgrade() else { break };
                service.changed();
            }
        });
        self.refresh();
    }

    /// A change signal: read again once the burst is over.
    fn changed(&self) {
        if self.settle.is_armed() || !self.refresh.is_on() {
            return;
        }
        let me = self.me.clone();
        self.settle.arm(SETTLE, move || {
            if let Some(service) = me.upgrade() {
                service.refresh();
            }
        });
    }

    /// Read the whole state. One read at a time; a request during a read runs
    /// once after it.
    pub fn refresh(&self) {
        if self.is_fixture() {
            return;
        }
        if self.reading.replace(true) {
            self.reread.set(true);
            return;
        }
        let me = self.me.clone();
        spawn_work(snapshot::read, move |snap| {
            let Some(service) = me.upgrade() else { return };
            service.reading.set(false);
            service.apply(snap);
            if service.reread.replace(false) {
                service.refresh();
            }
        });
    }

    fn apply(&self, snap: Snapshot) {
        let on = self.state.with(|s| s.snap.wifi_enabled);
        let came_on = snap.wifi_enabled && !on;
        let fresh = snap.last_scan > self.scan_from.get();
        self.update(|s| {
            s.snap = snap;
            let paths = s
                .snap
                .vpns
                .iter()
                .filter_map(|v| v.details.connection.as_ref());
            let paths: Vec<_> = paths.map(|c| c.path.as_str()).collect();
            s.vpn_errors.retain(|at, _| paths.contains(&at.as_str()));
            s.scanning &= !fresh;
        });
        if !self.state.with(|s| s.scanning) {
            self.patience.cancel();
        }
        // A page that was open before there was a radio to look with.
        if came_on && self.scan.is_on() {
            self.scan(true);
        }
    }

    fn read_tailscale(&self) {
        if self.is_fixture() {
            return;
        }
        let me = self.me.clone();
        spawn_work(tailscale::status, move |status| {
            if let Some(service) = me.upgrade() {
                service.update(|s| s.tailscale = status);
            }
        });
    }

    // ── Looking for networks ───────────────────────────────────────────

    fn look(&self, on: bool) {
        if on {
            self.read_tailscale();
            self.scan(true);
            self.look_again_later();
        } else {
            self.rescan.cancel();
            // The next one to open a page did not see that join.
            self.update(|s| s.failure = None);
        }
    }

    fn look_again_later(&self) {
        let me = self.me.clone();
        self.rescan.arm(RESCAN, move || {
            if let Some(service) = me.upgrade().filter(|s| s.scan.is_on()) {
                service.scan(false);
                service.look_again_later();
            }
        });
    }

    /// Ask for a scan. What it finds comes as change signals. When somebody
    /// is `waiting`, the state says so until `LastScan` moves or
    /// [`SCAN_PATIENCE`] is over.
    fn scan(&self, waiting: bool) {
        let (on, from) = self.state.with(|s| (s.snap.wifi_enabled, s.snap.last_scan));
        if let Some(sent) = &self.sent {
            sent.borrow_mut().push(Command::Scan);
            return;
        }
        if !on {
            return;
        }
        spawn_work(snapshot::request_scan, |_| {});
        if !waiting || self.state.with(|s| s.scanning) {
            return;
        }
        self.scan_from.set(from);
        self.update(|s| s.scanning = true);
        let me = self.me.clone();
        self.patience.arm(SCAN_PATIENCE, move || {
            if let Some(service) = me.upgrade() {
                service.update(|s| s.scanning = false);
            }
        });
    }

    // ── Acting ─────────────────────────────────────────────────────────

    pub fn send(&self, command: Command) {
        if matches!(command, Command::Scan) {
            return self.scan(true);
        }
        if let Some(sent) = &self.sent {
            sent.borrow_mut().push(command);
            return;
        }
        match command {
            Command::Scan => {}
            Command::Wifi(on) => self.act(move || super::set_wifi_radio(on), |_, _| {}),
            Command::Airplane(on) => self.act(move || snapshot::set_airplane(on), |_, _| {}),
            Command::Network(Ask::Stop) => self.stop(),
            Command::Network(ask) => self.join(ask),
            Command::Forget(path) => self.act(move || snapshot::forget(&path), |_, _| {}),
            Command::Autoconnect { connection, on } => self.act(
                move || snapshot::set_autoconnect(&connection, on),
                |_, _| {},
            ),
            Command::Metered {
                connection,
                device,
                on,
            } => self.act(
                move || snapshot::set_metered(&connection, &device, on),
                |_, _| {},
            ),
            Command::PowerSaving { connection, on } => self.act(
                move || snapshot::set_power_saving(&connection, on),
                |_, _| {},
            ),
            Command::Vpn { connection, on } => {
                let vpn = connection.clone();
                self.act(
                    move || if on { vpn::up(&vpn) } else { vpn::down(&vpn) },
                    move |service, result| {
                        service.update(|s| {
                            match result {
                                NmResult::Failure(why) => {
                                    s.vpn_errors.insert(connection, why.clone())
                                }
                                NmResult::Success => s.vpn_errors.remove(&connection),
                            };
                        });
                    },
                );
            }
            Command::RemoveVpn(path) => {
                let vpn = path.clone();
                self.act(
                    move || vpn::remove(&vpn),
                    move |service, result| {
                        if let NmResult::Failure(why) = result {
                            service.update(|s| {
                                s.vpn_errors.insert(path, why.clone());
                            });
                        }
                    },
                );
            }
            Command::ReadVpn(path) => self.read_vpn(path),
            Command::AddVpn(name) => self.add_vpn(name),
            Command::DropVpn => {
                self.vpn_attempt.set(self.vpn_attempt.get() + 1);
                self.update(|s| s.vpn_file = None);
            }
            Command::Tailscale(up) => self.tailscale(move || tailscale::set_up(up)),
            Command::ExitNode(ip) => {
                self.tailscale(move || tailscale::set_exit_node(ip.as_deref()));
            }
            Command::Adapter { device, on: true } => {
                self.act(move || super::device_connect(&device), |_, _| {});
            }
            Command::Adapter { device, on: false } => {
                self.act(move || super::device_disconnect(&device), |_, _| {});
            }
            Command::Block { device, on } => {
                self.act(move || super::set_banned(&device, on), |_, _| {});
            }
            Command::SignIn => {
                let page = self.state.with(|s| s.snap.portal_uri.clone());
                let page = page.unwrap_or_else(|| "http://nmcheck.gnome.org/".into());
                defaults::open(defaults::Kind::Web, &page, |_| {});
            }
            Command::Editor(uuid) => open(
                EDITOR,
                &uuid.map_or_else(Vec::new, |u| vec![format!("--edit={u}")]),
            ),
        }
    }

    /// Run `work` on a worker, then `on_done`, then read again; neither once
    /// the service is gone.
    fn act(
        &self,
        work: impl FnOnce() -> NmResult + Send + 'static,
        on_done: impl FnOnce(&Self, &NmResult) + 'static,
    ) {
        let me = self.me.clone();
        spawn_work(work, move |result| {
            if let NmResult::Failure(why) = &result {
                log::info!("network: {}", unnamed(why));
            }
            let Some(service) = me.upgrade() else { return };
            on_done(&service, &result);
            service.refresh();
        });
    }

    fn tailscale(&self, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let me = self.me.clone();
        spawn_work(work, move |result| {
            if let Err(why) = result {
                log::info!("network: tailscale: {}", unnamed(&why));
            }
            if let Some(service) = me.upgrade() {
                service.read_tailscale();
            }
        });
    }

    fn read_vpn(&self, path: PathBuf) {
        let attempt = self.vpn_attempt.get() + 1;
        self.vpn_attempt.set(attempt);
        self.update(|s| s.vpn_file = Some(Adding::Reading));
        let me = self.me.clone();
        spawn_work(
            move || vpn_file::look(&path),
            move |read| {
                let Some(service) = me.upgrade() else { return };
                if service.vpn_attempt.get() != attempt {
                    return;
                }
                service.update(|s| {
                    s.vpn_file = Some(match read {
                        Ok(file) => Adding::Ready(Arc::new(file)),
                        Err(fault) => Adding::Bad(fault),
                    });
                });
            },
        );
    }

    fn add_vpn(&self, name: String) {
        let file = self.state.with(|s| match &s.vpn_file {
            Some(Adding::Ready(file) | Adding::Refused(file, _)) => Some(file.clone()),
            _ => None,
        });
        let Some(file) = file else { return };
        let attempt = self.vpn_attempt.get();
        self.update(|s| s.vpn_file = Some(Adding::Saving(file.clone())));
        let me = self.me.clone();
        let of = file.clone();
        spawn_work(
            move || vpn_file::add(&of, &name),
            move |added| {
                let Some(service) = me.upgrade() else { return };
                if service.vpn_attempt.get() == attempt {
                    service.update(|s| {
                        s.vpn_file = added.err().map(|fault| Adding::Refused(file, fault));
                    });
                }
                service.refresh();
            },
        );
    }

    fn join(&self, ask: Ask) {
        let ssid = match &ask {
            Ask::Saved(path) => self.state.with(|s| {
                let saved = s.snap.saved.iter().find(|n| n.path == *path);
                saved.map_or_else(String::new, |n| n.ssid.clone())
            }),
            Ask::Join { ssid, .. } => ssid.clone(),
            Ask::Company(c) => c.ssid.clone(),
            Ask::Stop => return,
        };
        self.update(|s| {
            s.failure = None;
            s.joining = Some(ssid.clone());
        });
        let attempt = self.attempt.get() + 1;
        self.attempt.set(attempt);
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(earlier) = self.stop.replace(Some(stop.clone())) {
            earlier.store(true, Ordering::Relaxed);
        }
        let ended = move |service: &Self, result: &NmResult| {
            if service.attempt.get() != attempt {
                return;
            }
            service.stop.take();
            service.update(|s| s.end(attempt, &ssid, result));
        };
        match ask {
            Ask::Saved(path) => self.act(move || snapshot::connect_saved(&path, &stop), ended),
            Ask::Join {
                ssid,
                password,
                security,
                hidden,
            } => self.act(
                move || join::join(&ssid, &password, &security, hidden, &stop),
                ended,
            ),
            Ask::Company(c) => self.act(move || join::sign_in(&c, &stop), ended),
            Ask::Stop => {}
        }
    }

    fn stop(&self) {
        self.update(|s| s.joining = None);
        self.attempt.set(self.attempt.get() + 1);
        if let Some(stop) = self.stop.take() {
            // The join ends itself. The network in use may still be the one
            // from before it.
            stop.store(true, Ordering::Relaxed);
            return;
        }
        self.act(snapshot::disconnect_wifi, |_, _| {});
    }
}

impl NetState {
    /// The join of `ssid` ended.
    fn end(&mut self, attempt: u64, ssid: &str, result: &NmResult) {
        self.joining = None;
        let words = match result {
            NmResult::Failure(why) => format!("{ssid} not joined: {why}"),
            NmResult::Success => format!("{ssid} joined"),
        };
        self.ended = Some((attempt, words));
        if let NmResult::Failure(why) = result {
            let lower = why.to_lowercase();
            self.failure = Some(Failure {
                ssid: ssid.to_string(),
                text: why.clone(),
                needs_password: lower.contains("password") || lower.contains("secret"),
            });
        }
    }

    /// NetworkManager was asked and does not answer, and why.
    pub fn missing(&self) -> Option<Missing> {
        (!self.snap.available && self.snap.missing != Missing::Unread).then_some(self.snap.missing)
    }
}

/// What changes the things these pages only show, where it is installed.
const EDITOR: &str = "nm-connection-editor";

pub fn has_editor() -> bool {
    glib::find_program_in_path(EDITOR).is_some()
}

fn open(program: &str, args: &[String]) {
    if let Err(e) = std::process::Command::new(program).args(args).spawn() {
        log::info!("network: {program}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(until: impl Fn() -> bool) -> bool {
        let context = glib::MainContext::default();
        let end = std::time::Instant::now() + LINGER + Duration::from_secs(3);
        while !until() && std::time::Instant::now() < end {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        until()
    }

    /// Timers belong to one main context, and one thread at a time has it.
    fn main_thread() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn scans(service: &NetworkService) -> usize {
        service
            .sent()
            .iter()
            .filter(|c| **c == Command::Scan)
            .count()
    }

    #[test]
    fn two_pages_share_one_look_and_the_last_one_ends_it() {
        let _one = main_thread();
        let context = glib::MainContext::default();
        let _owned = context.acquire().expect("this thread's context");
        let service = NetworkService::fixture(fixture::state(""));
        let launcher = service.want_networks();
        let settings = service.want_networks();
        assert_eq!(scans(&service), 1);
        drop(launcher);
        assert_eq!(service.runs(), (true, true));
        drop(settings);
        assert!(wait(|| service.runs() == (false, false)));
        assert!(!service.rescan.is_armed());
    }

    #[test]
    fn a_tile_follows_the_network_and_looks_for_none() {
        let _one = main_thread();
        let service = NetworkService::fixture(NetState::default());
        let _tile = service.want_state();
        assert_eq!(service.runs(), (true, false));
        assert_eq!(scans(&service), 0);
    }

    #[test]
    fn a_page_open_before_the_radio_looks_when_it_comes_on() {
        let _one = main_thread();
        let service = NetworkService::fixture(NetState::default());
        let _page = service.want_networks();
        service.sent();
        service.apply(fixture::snapshot(""));
        assert_eq!(scans(&service), 1);
        service.apply(fixture::snapshot(""));
        assert_eq!(scans(&service), 0, "it was on already");
    }

    #[test]
    fn a_failed_join_says_so_and_what_mends_it() {
        let mut state = NetState {
            joining: Some("Example".into()),
            ..Default::default()
        };
        state.end(1, "Example", &NmResult::Failure("Wrong password".into()));
        assert_eq!(state.joining, None);
        assert!(state.failure.as_ref().is_some_and(|f| f.needs_password));
        let (_, words) = state.ended.clone().expect("it ended");
        assert_eq!(words, "Example not joined: Wrong password");
        state.end(2, "Example", &NmResult::Success);
        assert_eq!(state.ended.map(|e| e.1).as_deref(), Some("Example joined"));
    }

    #[test]
    fn nobody_is_told_of_a_missing_service_before_it_was_asked() {
        assert_eq!(NetState::default().missing(), None);
        let down = fixture::state("service-down");
        assert_eq!(down.missing(), Some(Missing::Answer));
        let none = fixture::state("no-service");
        assert_eq!(none.missing(), Some(Missing::Service));
    }
}
