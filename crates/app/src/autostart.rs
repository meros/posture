//! The apps that are set to open at login: the question whether they may, and
//! their start when the bar's tray is there to take their icons. The rules are
//! in [`posture_system::autostart`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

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
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const LONG_ENOUGH: Duration = Duration::from_secs(10);
    let late = Rc::new(Timeout::new());
    let go = {
        let late = late.clone();
        let then = Cell::new(Some(then));
        Rc::new(move || {
            if let Some(then) = then.take() {
                late.cancel();
                then();
            }
        })
    };
    let on_late = go.clone();
    late.arm(LONG_ENOUGH, move || {
        log::warn!("autostart: no tray after {LONG_ENOUGH:?}");
        on_late();
    });
    // Stays for the life of the process: gio does not export the type of its
    // handle. After the first time it does nothing.
    gio::bus_watch_name(
        gio::BusType::Session,
        WATCHER,
        gio::BusNameWatcherFlags::NONE,
        move |_, _, _| go(),
        |_, _| {},
    );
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
}
