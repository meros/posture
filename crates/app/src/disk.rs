//! The card that says that a disk is nearly full. The rules are in
//! [`posture_system::disk`].
//!
//! A look every ten minutes while a screen is on. The clock it runs on stands
//! still while the computer sleeps, so it wakes nothing.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::glib;

use posture_base_core::spawn::{Timeout, spawn_work};
use posture_model::store as settings;
use posture_notifyd::store::{StoreRef, store_add, store_close, store_offer_again};
use posture_notifyd::{CloseReason, Notification, Urgency};
use posture_system::disk::{self, Level};

const EVERY_S: u32 = 600;

/// What the card's button does.
const SHOW: &str = "disk-show";

/// The row it opens, as the settings' search names it.
pub(crate) const ROW: &str = "system\tStorage\tWarn when it is nearly full";

/// One look at one disk.
struct Seen {
    folder: String,
    free: u64,
    total: u64,
}

struct Watch {
    store: StoreRef,
    /// Where the levels are kept: a shell that restarts has already warned.
    file: PathBuf,
    /// By folder, without the disks that are fine.
    told: RefCell<BTreeMap<String, Level>>,
    cards: RefCell<BTreeMap<String, u32>>,
    /// Disks that have not answered yet. They are not asked again.
    asked: RefCell<HashSet<String>>,
    clock: Timeout,
}

/// Call it once the notifications are there. `show` opens the settings.
pub(crate) fn install(store: &StoreRef, show: impl Fn() + 'static) {
    let watch = Watch::new(store, posture_base_core::paths::app_state_dir("disks-told"));
    {
        let weak = Rc::downgrade(&watch);
        store
            .borrow()
            .connect_action(move |id, key| {
                let ours = weak
                    .upgrade()
                    .is_some_and(|w| w.cards.borrow().values().any(|card| *card == id));
                if ours && key == SHOW {
                    show();
                }
            })
            .forever();
    }
    // A picture of the card: `9` GiB left.
    if let Some(gib) = posture_base_core::demo::var("POSTURE_DEMO_DISK_LEFT") {
        let free = (gib.parse::<f64>().unwrap_or(9.0) * (1u64 << 30) as f64) as u64;
        watch.seen(Seen {
            folder: "/".into(),
            free,
            total: 476 << 30,
        });
        return;
    }
    // It lives as long as the process, with this observer.
    settings::observe_section_forever(
        |s| s.storage().warn,
        move |on| {
            if on {
                let weak = Rc::downgrade(&watch);
                watch.clock.every_seconds(EVERY_S, move || {
                    if let Some(watch) = weak.upgrade() {
                        watch.look();
                    }
                    glib::ControlFlow::Continue
                });
                watch.look();
            } else {
                watch.stop();
            }
        },
    );
}

impl Watch {
    fn new(store: &StoreRef, file: PathBuf) -> Rc<Self> {
        let told: BTreeMap<String, Level> = std::fs::read_to_string(&file)
            .map(|text| text.lines().filter_map(from_line).collect())
            .unwrap_or_default();
        // The cards from before a restart are in the list, without buttons.
        let cards = told
            .keys()
            .filter_map(|folder| {
                let id = store_offer_again(store, &tag(folder), &buttons())?;
                Some((folder.clone(), id))
            })
            .collect();
        Rc::new(Self {
            store: store.clone(),
            file,
            told: RefCell::new(told),
            cards: RefCell::new(cards),
            asked: RefCell::default(),
            clock: Timeout::new(),
        })
    }

    fn look(self: &Rc<Self>) {
        let watch = self.clone();
        spawn_work(
            || {
                if posture_base_core::sway::power::all_off() {
                    return Vec::new();
                }
                disk::ours()
            },
            move |disks| {
                for disk in disks {
                    watch.ask(disk.folder);
                }
            },
        );
    }

    /// Each on a worker of its own: one that never answers holds up no other.
    fn ask(self: &Rc<Self>, folder: String) {
        if !self.asked.borrow_mut().insert(folder.clone()) {
            return;
        }
        let watch = self.clone();
        let asked = folder.clone();
        spawn_work(
            move || disk::space(&asked),
            move |space| {
                watch.asked.borrow_mut().remove(&folder);
                // Switched off meanwhile.
                if let Some((free, total)) = space
                    && watch.clock.is_armed()
                {
                    watch.seen(Seen {
                        folder,
                        free,
                        total,
                    });
                }
            },
        );
    }

    fn seen(&self, seen: Seen) {
        let before = self
            .told
            .borrow()
            .get(&seen.folder)
            .copied()
            .unwrap_or_default();
        let level = before.next(seen.free, seen.total);
        if level == before {
            return;
        }
        log::info!(
            "disk: {} has {} left: {level:?}",
            seen.folder,
            disk::left(seen.free)
        );
        if level == Level::Fine {
            self.told.borrow_mut().remove(&seen.folder);
            self.put_away(&seen.folder);
        } else {
            self.told.borrow_mut().insert(seen.folder.clone(), level);
            let id = store_add(&self.store, card(&seen, level));
            self.cards.borrow_mut().insert(seen.folder, id);
        }
        self.save();
    }

    fn put_away(&self, folder: &str) {
        let card = self.cards.borrow_mut().remove(folder);
        if let Some(id) = card {
            store_close(&self.store, id, CloseReason::Dismissed);
        }
    }

    /// Switched off. Switched on again it may say the same again.
    fn stop(&self) {
        self.clock.cancel();
        let told = std::mem::take(&mut *self.told.borrow_mut());
        for folder in told.keys() {
            self.put_away(folder);
        }
        if !told.is_empty() {
            self.save();
        }
    }

    fn save(&self) {
        let lines: String = self
            .told
            .borrow()
            .iter()
            .map(|(folder, level)| to_line(folder, *level))
            .collect();
        // A full disk may have no room for it: then a restart warns again.
        if let Err(e) = posture_base_core::fs::write_atomic(&self.file, lines) {
            log::warn!("disk: {}: {e}", self.file.display());
        }
    }
}

fn to_line(folder: &str, level: Level) -> String {
    let word = if level == Level::Urgent {
        "urgent"
    } else {
        "low"
    };
    format!("{word} {folder}\n")
}

fn from_line(line: &str) -> Option<(String, Level)> {
    let (word, folder) = line.split_once(' ')?;
    let level = match word {
        "low" => Level::Low,
        "urgent" => Level::Urgent,
        _ => return None,
    };
    Some((folder.to_string(), level))
}

/// A later warning about a disk takes the place of its first one.
fn tag(folder: &str) -> String {
    format!("posture-disk-{folder}")
}

fn buttons() -> [(String, String); 1] {
    [(SHOW.into(), "Show".into())]
}

fn card(seen: &Seen, level: Level) -> Notification {
    let mut body = format!("{} left", disk::left(seen.free));
    if seen.folder != "/" {
        // The body is markup.
        body.push_str(&format!(" on {}", glib::markup_escape_text(&seen.folder)));
    }
    Notification {
        app_name: "Posture".into(),
        summary: "The disk is nearly full".into(),
        body,
        urgency: if level == Level::Urgent {
            Urgency::Critical
        } else {
            Urgency::Normal
        },
        actions: buttons().to_vec(),
        // It stays.
        expire_timeout: 0,
        sync_tag: Some(tag(&seen.folder)),
        timestamp: std::time::SystemTime::now(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_notifyd::store::NotificationStore;

    const GIB: u64 = 1 << 30;

    struct Shell {
        store: StoreRef,
        watch: Rc<Watch>,
        file: PathBuf,
    }

    impl Shell {
        fn start(name: &str) -> Self {
            let file = std::env::temp_dir().join(format!("pstr-{name}-{}", std::process::id()));
            let _ = std::fs::remove_file(&file);
            let store: StoreRef = Rc::new(RefCell::new(NotificationStore::new()));
            Self {
                watch: Watch::new(&store, file.clone()),
                store,
                file,
            }
        }

        fn has(&self, folder: &str, gib: u64) {
            self.watch.seen(Seen {
                folder: folder.into(),
                free: gib * GIB,
                total: 200 * GIB,
            });
        }

        fn cards(&self) -> Vec<(String, Urgency)> {
            self.store
                .borrow()
                .all()
                .iter()
                .map(|n| (n.body.clone(), n.urgency))
                .collect()
        }

        fn dismiss(&self) {
            let ids: Vec<u32> = self.store.borrow().all().iter().map(|n| n.id).collect();
            for id in ids {
                store_close(&self.store, id, CloseReason::Dismissed);
            }
        }
    }

    impl Drop for Shell {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    fn says(text: &str, urgency: Urgency) -> Vec<(String, Urgency)> {
        vec![(text.to_string(), urgency)]
    }

    #[test]
    fn it_warns_once_and_again_when_it_is_urgent() {
        let shell = Shell::start("disk-once");
        shell.has("/", 50);
        assert!(shell.cards().is_empty());
        shell.has("/", 9);
        assert_eq!(shell.cards(), says("9 GiB left", Urgency::Normal));
        // Put away, and not said again while it is as full, or fuller.
        shell.dismiss();
        for gib in [9, 11, 3] {
            shell.has("/", gib);
            assert!(shell.cards().is_empty(), "{gib} GiB");
        }
        shell.has("/", 0);
        assert_eq!(shell.cards(), says("0 MiB left", Urgency::Critical));
    }

    #[test]
    fn the_urgent_card_takes_the_place_of_the_first_and_goes_when_there_is_room() {
        let shell = Shell::start("disk-over");
        shell.has("/home", 9);
        shell.has("/home", 0);
        assert_eq!(
            shell.cards(),
            says("0 MiB left on /home", Urgency::Critical)
        );
        shell.has("/home", 13);
        assert_eq!(shell.cards().len(), 1);
        shell.has("/home", 14);
        assert!(shell.cards().is_empty());
        // The next time is a new time.
        shell.has("/home", 9);
        assert_eq!(shell.cards().len(), 1);
    }

    #[test]
    fn a_shell_that_restarts_has_warned_already() {
        let shell = Shell::start("disk-restart");
        shell.has("/", 9);
        shell.has("/home", 0);
        shell.dismiss();
        let store: StoreRef = Rc::new(RefCell::new(NotificationStore::new()));
        let again = Watch::new(&store, shell.file.clone());
        assert_eq!(*again.told.borrow(), *shell.watch.told.borrow());
        again.seen(Seen {
            folder: "/".into(),
            free: 8 * GIB,
            total: 200 * GIB,
        });
        assert!(store.borrow().all().is_empty());
    }

    #[test]
    fn switched_off_it_takes_its_cards_back() {
        let shell = Shell::start("disk-off");
        shell.has("/", 9);
        shell.watch.stop();
        assert!(shell.cards().is_empty());
        shell.has("/", 9);
        assert_eq!(shell.cards().len(), 1);
    }

    #[test]
    fn the_button_opens_a_row_that_is_there() {
        assert!(posture_settings::has_row(ROW));
    }
}
