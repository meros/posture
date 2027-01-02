//! The apps that are set to open at login: the question whether they may, and
//! their start when the bar's tray is there to take their icons. The rules are
//! in [`posture_system::autostart`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gio::prelude::*;
use gtk4::glib;

use posture_base_core::spawn::{Timeout, spawn_work};
use posture_base_core::watch;
use posture_model::store::{self as settings, Startup};
use posture_notifyd::store::{StoreRef, store_add, store_close, store_offer_again};
use posture_notifyd::{CloseReason, Notification};
use posture_system::autostart::{self, Entry, Look};

/// Finds the question again after a restart.
const TAG: &str = "posture-startup-apps";
const YES: &str = "startup-apps-yes";
const NO: &str = "startup-apps-no";

/// The name the bar's tray takes on the bus.
const TRAY: &str = "org.kde.StatusNotifierWatcher";

/// How many apps the question names.
const NAMED: usize = 4;

/// Call it once the bar is built.
pub(crate) fn install(store: &StoreRef) {
    let store = store.clone();
    if let Some(names) = posture_base_core::demo::var("POSTURE_DEMO_STARTUP_APPS") {
        let names: Vec<&str> = names.split(';').collect();
        store_add(&store, question(&names, true));
        return;
    }
    when_the_tray_is_up(move || {
        let answer = settings::with(|s| s.startup().apps);
        spawn_work(
            move || autostart::first_look(answer),
            move |look| {
                if let Look::MayAsk { asked } = look {
                    Asker::start(store, asked);
                }
            },
        );
    });
}

/// Run `then` when somebody owns the tray's name on the bus: an app that
/// starts earlier finds no tray, and many do not look again. Without a tray
/// they start all the same, a little later.
fn when_the_tray_is_up(then: impl FnOnce() + 'static) {
    const LONG_ENOUGH: Duration = Duration::from_secs(10);
    glib::spawn_future_local(async move {
        let bus = gio::bus_get_future(gio::BusType::Session).await.ok();
        TrayWait::start(bus.as_ref(), LONG_ENOUGH, then);
    });
}

/// What [`when_the_tray_is_up`] waits with. Only the clock holds it, so the
/// wait is over when that is called off.
struct TrayWait {
    late: Timeout,
    /// Follows the owner of the tray's name.
    tray: RefCell<Option<gio::DBusProxy>>,
    then: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl TrayWait {
    /// `gio::bus_watch_name` is no use here: when the bus goes away it calls
    /// back without a connection, and the binding panics.
    fn start(
        bus: Option<&gio::DBusConnection>,
        long_enough: Duration,
        then: impl FnOnce() + 'static,
    ) {
        let wait = Rc::new(Self {
            late: Timeout::new(),
            tray: RefCell::default(),
            then: RefCell::new(Some(Box::new(then))),
        });
        let on_late = wait.clone();
        wait.late.arm(long_enough, move || {
            log::warn!("autostart: no tray after {long_enough:?}");
            on_late.go();
        });
        let Some(bus) = bus else { return };
        // The session is over, and so are the apps it would have opened.
        let weak = Rc::downgrade(&wait);
        bus.connect_local("closed", false, move |_| {
            if let Some(wait) = weak.upgrade() {
                wait.end();
            }
            None
        });
        let weak = Rc::downgrade(&wait);
        let tray = gio::DBusProxy::new_future(
            bus,
            gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES
                | gio::DBusProxyFlags::DO_NOT_CONNECT_SIGNALS
                | gio::DBusProxyFlags::DO_NOT_AUTO_START,
            None,
            Some(TRAY),
            "/StatusNotifierWatcher",
            TRAY,
        );
        glib::spawn_future_local(async move {
            let Ok(tray) = tray.await else { return };
            let Some(wait) = weak.upgrade() else { return };
            if tray.name_owner().is_some() {
                wait.go();
                return;
            }
            tray.connect_local("notify::g-name-owner", false, move |_| {
                if let Some(wait) = weak.upgrade() {
                    wait.go();
                }
                None
            });
            wait.tray.replace(Some(tray));
        });
    }

    /// What follows when the wait is over, the first time.
    fn end(&self) -> Option<Box<dyn FnOnce()>> {
        self.late.cancel();
        self.tray.take();
        self.then.take()
    }

    fn go(&self) {
        if let Some(then) = self.end() {
            then();
        }
    }
}

/// Puts the question once there is something to ask about, and takes the
/// answer. Lives until there is one.
struct Asker {
    store: StoreRef,
    /// The question on screen or in the list.
    card: Cell<Option<u32>>,
    asked: Cell<bool>,
    /// Looks for the first entry.
    folder: RefCell<Option<watch::Folder>>,
}

impl Asker {
    fn start(store: StoreRef, asked: bool) {
        let asker = Rc::new(Asker {
            card: Cell::new(None),
            asked: Cell::new(asked),
            folder: RefCell::default(),
            store,
        });
        {
            let asker = asker.clone();
            let store = asker.store.clone();
            store
                .borrow()
                .connect_action(move |id, key| asker.answered(id, key))
                .forever();
        }
        // Answered somewhere else: in the settings, or on the command line.
        {
            let asker = asker.clone();
            settings::observe_section_forever(
                |s| s.startup().apps,
                move |apps| {
                    if apps.is_some() {
                        asker.done();
                    }
                },
            );
        }
        if asked {
            // It waits in the list, or was put away: then the next login asks.
            asker
                .card
                .set(store_offer_again(&asker.store, TAG, &buttons(true)));
            return;
        }
        if let Some(dir) = autostart::own_folder() {
            let weak = Rc::downgrade(&asker);
            let watch = watch::folder(&dir, move || {
                if let Some(asker) = weak.upgrade() {
                    asker.look();
                }
            });
            asker.folder.replace(Some(watch));
        }
        asker.look();
    }

    fn look(self: &Rc<Self>) {
        let asker = self.clone();
        spawn_work(autostart::to_ask_about, move |entries| asker.ask(&entries));
    }

    fn ask(&self, entries: &[Entry]) {
        let answered = settings::with(|s| s.startup().apps.is_some());
        if entries.is_empty() || answered || self.asked.replace(true) {
            return;
        }
        self.folder.take();
        let background = entries.iter().any(|e| e.background);
        let mut names: Vec<&str> = entries
            .iter()
            .filter(|e| !e.background)
            .map(|e| e.name.as_str())
            .collect();
        // Nothing but background parts, one of them the user's own.
        let background = background && !names.is_empty();
        if names.is_empty() {
            names = entries.iter().map(|e| e.name.as_str()).collect();
        }
        log::info!("autostart: asking about {} apps", names.len());
        autostart::asked();
        self.card
            .set(Some(store_add(&self.store, question(&names, background))));
    }

    fn answered(&self, id: u32, key: &str) {
        if self.card.get() != Some(id) {
            return;
        }
        let apps = match key {
            YES => true,
            NO => false,
            _ => return,
        };
        log::info!("autostart: from the next login: {apps}");
        settings::edit::<Startup>(|s| s.apps = Some(apps));
    }

    fn done(&self) {
        self.asked.set(true);
        self.folder.take();
        if let Some(id) = self.card.take() {
            store_close(&self.store, id, CloseReason::Dismissed);
        }
    }
}

fn buttons(several: bool) -> [(String, String); 2] {
    let yes = if several {
        "Open them at login"
    } else {
        "Open it at login"
    };
    [(YES.into(), yes.into()), (NO.into(), "Not now".into())]
}

/// `background`: parts of the system without a window start with them.
pub(crate) fn question(names: &[&str], background: bool) -> Notification {
    let (summary, mut body) = match names {
        [one] => (
            format!("{one} wants to open when you log in"),
            String::new(),
        ),
        _ => (
            format!("{} apps want to open when you log in", names.len()),
            // The body is markup.
            format!("{}. ", glib::markup_escape_text(&listed(names))),
        ),
    };
    body.push_str("From your next login.");
    if background {
        body.push_str(" Background parts of the system start too.");
    }
    Notification {
        app_name: "Posture".into(),
        summary,
        body,
        actions: buttons(names.len() > 1).to_vec(),
        // It stays.
        expire_timeout: 0,
        sync_tag: Some(TAG.into()),
        timestamp: std::time::SystemTime::now(),
        ..Default::default()
    }
}

/// `Chat, File sync and Notes`, or `Chat, File sync, Music, Notes and 3 more`.
fn listed(names: &[&str]) -> String {
    if names.len() > NAMED {
        let more = names.len() - NAMED;
        return format!("{} and {more} more", names[..NAMED].join(", "));
    }
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_ui::gtk_test;

    #[test]
    fn the_question_names_what_would_open() {
        let q = question(&["Chat", "File sync", "Notes"], false);
        assert_eq!(q.summary, "3 apps want to open when you log in");
        assert_eq!(q.body, "Chat, File sync and Notes. From your next login.");
        assert_eq!(q.actions, buttons(true));
        assert_eq!(q.expire_timeout, 0);

        let one = question(&["Chat"], false);
        assert_eq!(one.summary, "Chat wants to open when you log in");
        assert_eq!(one.body, "From your next login.");
        assert_eq!(one.actions[0].1, "Open it at login");
    }

    #[test]
    fn it_says_that_more_starts_than_it_names() {
        let many = question(&["A", "B", "C", "D", "E", "F", "G"], true);
        assert_eq!(
            many.body,
            "A, B, C, D and 3 more. From your next login. \
             Background parts of the system start too."
        );
    }

    #[test]
    fn a_name_is_not_markup() {
        let q = question(&["R&D <b>", "Notes"], false);
        assert!(
            q.body.starts_with("R&amp;D &lt;b&gt; and Notes."),
            "{}",
            q.body
        );
    }

    /// A session bus of its own, which a test can end.
    struct Bus {
        daemon: std::process::Child,
        folder: std::path::PathBuf,
    }

    impl Bus {
        fn start(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("pstr-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let conf = folder.join("bus.conf");
            let listen = folder.join("bus");
            std::fs::write(
                &conf,
                format!(
                    "<busconfig><type>session</type><listen>unix:path={}</listen>\
                     <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                     <allow eavesdrop=\"true\"/>\
                     <allow own=\"*\"/></policy></busconfig>",
                    listen.display()
                ),
            )
            .unwrap();
            let daemon = std::process::Command::new("dbus-daemon")
                .arg("--nofork")
                .arg("--nopidfile")
                .arg(format!("--config-file={}", conf.display()))
                .spawn()
                .expect("dbus-daemon");
            for _ in 0..500 {
                if listen.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Self { daemon, folder }
        }

        fn connect(&self) -> gio::DBusConnection {
            gio::DBusConnection::for_address_sync(
                &format!("unix:path={}", self.folder.join("bus").display()),
                gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None,
                gio::Cancellable::NONE,
            )
            .unwrap()
        }

        fn end(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            self.end();
            let _ = std::fs::remove_dir_all(&self.folder);
            // What hears of it late fails here, and not in another test.
            gtk_test::settle(100);
        }
    }

    /// Waits for the tray, and counts how often the wait led to something.
    fn wait(bus: Option<&gio::DBusConnection>, long_enough: Duration) -> Rc<Cell<u32>> {
        let went = Rc::new(Cell::new(0));
        let count = went.clone();
        TrayWait::start(bus, long_enough, move || count.set(count.get() + 1));
        went
    }

    const NEVER: Duration = Duration::from_secs(3600);

    /// Turn the main loop until `done`, or for five seconds.
    fn until(done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            gtk_test::settle(10);
        }
        panic!("it never came");
    }

    #[test]
    fn the_end_of_the_session_ends_the_wait_for_the_tray() {
        gtk_test::run("the wait for the tray", || {
            let mut bus = Bus::start("tray-end");
            let conn = bus.connect();
            let went = wait(Some(&conn), Duration::from_millis(600));
            gtk_test::settle(100);
            bus.end();
            until(|| conn.is_closed());
            // Past the time when the apps start without a tray.
            gtk_test::settle(800);
            assert_eq!(went.get(), 0, "nothing starts in a session that has ended");
            assert_eq!(Rc::strong_count(&went), 1, "the wait is over");
        });
    }

    #[test]
    fn the_wait_ends_once_when_the_tray_comes() {
        gtk_test::run("the wait for the tray", || {
            let bus = Bus::start("tray-comes");
            let conn = bus.connect();
            let went = wait(Some(&conn), NEVER);
            gtk_test::settle(100);
            assert_eq!(went.get(), 0);
            let tray = bus.connect();
            // Not `gio::bus_own_name_on_connection`, which panics when its bus
            // ends, as the watch does.
            tray.call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&(TRAY, 0u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .unwrap();
            until(|| went.get() > 0);
            // And where it is there already.
            let second = wait(Some(&conn), NEVER);
            until(|| second.get() > 0);
            assert_eq!((went.get(), second.get()), (1, 1));
        });
    }

    #[test]
    fn without_a_tray_or_a_bus_it_goes_on_a_little_later() {
        gtk_test::run("the wait for the tray", || {
            let bus = Bus::start("tray-never");
            let conn = bus.connect();
            for bus in [Some(&conn), None] {
                let went = wait(bus, Duration::from_millis(50));
                until(|| went.get() > 0);
                assert_eq!(went.get(), 1);
            }
        });
    }
}
