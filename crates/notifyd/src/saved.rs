//! The history across a restart of the shell: a crash or an update must not
//! empty it.
//!
//! It is a file in `$XDG_RUNTIME_DIR` that only the user may read. That
//! directory is in memory and goes away at logout, so a message or a code in
//! a notification never reaches the disk. Without the directory nothing is
//! kept: the usual stand-in, `/tmp`, promises neither.
//!
//! What comes back is history. No popup shows again, so a card that was on
//! screen when the shell stopped waits in the list until it is dismissed,
//! rather than leaving when its time is up. Pictures are not kept
//! ([`Notification::image`]): the list draws none.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::Notification;
use super::store::StoreRef;

/// What the file holds.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved<'a> {
    /// The id the next notification gets. Senders keep the ids they were
    /// given, so one from before the restart must not come to mean another
    /// notification after it.
    pub next_id: u32,
    /// Oldest first, as the store has them. Borrowed for a save, which
    /// would otherwise copy the pictures that it leaves out.
    pub notifications: Cow<'a, [Notification]>,
}

/// Bring back what the last shell on this display saved, then save every
/// change. Call it before the D-Bus server starts, so that no new
/// notification takes an old one's id.
pub fn keep(store: &StoreRef) {
    if posture_base_core::paths::runtime_dir().is_none() {
        log::warn!("notifications: no XDG_RUNTIME_DIR, so a restart empties the history");
        return;
    }
    let path =
        posture_base_core::paths::per_display_file("posture/notifications", "json", "default");
    keep_in(store, path);
}

fn keep_in(store: &StoreRef, path: PathBuf) {
    if let Some(saved) = read(&path) {
        log::info!("notifications: {} brought back", saved.notifications.len());
        store.borrow_mut().restore(saved);
    }
    // Weak: the callback lives in the store.
    let weak = Rc::downgrade(store);
    store
        .borrow()
        .connect_change(move || {
            if let Some(store) = weak.upgrade()
                && let Err(e) = write(&path, &store.borrow().to_save())
            {
                log::warn!("notifications: {} not saved: {e}", path.display());
            }
        })
        .forever();
}

fn read(path: &Path) -> Option<Saved<'static>> {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("notifications: {} not read: {e}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&text)
        .inspect_err(|e| log::warn!("notifications: {} not understood: {e}", path.display()))
        .ok()
}

fn write(path: &Path, saved: &Saved<'_>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        posture_base_core::fs::create_private_dir(dir)?;
    }
    posture_base_core::fs::write_atomic_private(path, serde_json::to_vec(saved)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{self, NotificationStore};
    use crate::{CloseReason, ImageData, ImageSource, Urgency, group};
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt as _;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("posture-saved-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("posture/notifications.json")
    }

    /// A shell that starts with the file at `path`.
    fn shell(path: &Path) -> StoreRef {
        let store = Rc::new(RefCell::new(NotificationStore::new()));
        keep_in(&store, path.to_path_buf());
        store
    }

    fn n(app: &str, summary: &str) -> Notification {
        Notification {
            app_name: app.into(),
            summary: summary.into(),
            timestamp: std::time::SystemTime::now(),
            ..Default::default()
        }
    }

    fn done(path: &Path) {
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_restart_keeps_order_groups_and_content() {
        let path = scratch("order");
        let before = shell(&path);
        store::store_add(&before, n("Mail", "one"));
        store::store_add(
            &before,
            Notification {
                urgency: Urgency::Critical,
                progress: Some(40),
                desktop_entry: Some("chat".into()),
                icon: Some(ImageSource::Named("chat".into())),
                ..n("Chat", "två")
            },
        );
        store::store_add(&before, n("Mail", "three"));

        let after = shell(&path);
        let (before, after) = (before.borrow(), after.borrow());
        assert_eq!(format!("{:?}", after.all()), format!("{:?}", before.all()));
        let ids = |s: &NotificationStore| -> Vec<Vec<u32>> {
            group::groups(s.all()).iter().map(|g| g.ids()).collect()
        };
        assert_eq!(ids(&after), [vec![3, 1], vec![2]]);
        assert_eq!(ids(&after), ids(&before));
        done(&path);
    }

    /// Fields a notification no longer has, in a file from before.
    #[test]
    fn a_file_with_fields_that_are_gone_still_loads() {
        let path = scratch("gone");
        store::store_add(&shell(&path), n("Mail", "one"));
        let mut file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let entry = &mut file["notifications"][0];
        assert_eq!(entry["summary"], "one");
        entry["task"] = 2.into();
        entry["suppressed"] = true.into();
        std::fs::write(&path, file.to_string()).unwrap();

        let after = shell(&path);
        assert_eq!(after.borrow().all()[0].summary, "one");
        done(&path);
    }

    #[test]
    fn what_comes_back_does_not_pop_up_again() {
        let path = scratch("popup");
        store::store_add(&shell(&path), n("Mail", "one"));

        let after = Rc::new(RefCell::new(NotificationStore::new()));
        let popped = Rc::new(Cell::new(0));
        let count = popped.clone();
        after
            .borrow()
            .connect_notify(move |_| count.set(count.get() + 1))
            .forever();
        keep_in(&after, path.clone());
        assert_eq!((after.borrow().all().len(), popped.get()), (1, 0));
        done(&path);
    }

    #[test]
    fn an_old_id_still_names_its_notification_and_no_other() {
        let path = scratch("ids");
        let before = shell(&path);
        let kept = store::store_add(&before, n("Mail", "one"));
        // Leaves no entry, but its sender has its id.
        let gone = store::store_add(
            &before,
            Notification {
                transient: true,
                ..n("Mail", "passing")
            },
        );

        let after = shell(&path);
        let new = store::store_add(&after, n("Mail", "two"));
        assert!(new > gone);
        let replaced = store::store_add(
            &after,
            Notification {
                replaces_id: kept,
                ..n("Mail", "one, again")
            },
        );
        assert_eq!(replaced, kept);
        assert_eq!(after.borrow().all().len(), 2);
        store::store_close(&after, kept, CloseReason::CloseCall);
        assert_eq!(after.borrow().all().len(), 1);
        done(&path);
    }

    #[test]
    fn clear_and_dismiss_clear_what_was_saved() {
        let path = scratch("clear");
        let store = shell(&path);
        let id = store::store_add(&store, n("Bank", "code 1234"));
        store::store_add(&store, n("Mail", "secret"));
        let text = || std::fs::read_to_string(&path).unwrap();
        assert!(text().contains("1234"));
        store::store_close(&store, id, CloseReason::Dismissed);
        assert!(!text().contains("1234") && text().contains("secret"));
        store::store_clear_all(&store);
        assert!(!text().contains("secret"));
        assert!(shell(&path).borrow().all().is_empty());
        done(&path);
    }

    #[test]
    fn only_actions_that_somebody_still_answers_come_back() {
        let path = scratch("actions");
        let before = shell(&path);
        let with = |sender: Option<&str>| Notification {
            actions: vec![("default".into(), "Open".into())],
            bus_name: sender.map(Into::into),
            ..n("App", "x")
        };
        let own = store::store_add(&before, with(None));
        let gone = store::store_add(&before, with(Some(":1.5")));
        let here = store::store_add(&before, with(Some(":1.6")));

        let after = shell(&path);
        let offers = |id| {
            let store = after.borrow();
            let n = store.all().iter().find(|n| n.id == id).unwrap();
            !n.actions.is_empty()
        };
        assert!(!offers(own), "the shell that answered this one is gone");
        assert_eq!(after.borrow().action_senders(), [":1.5", ":1.6"]);
        store::store_senders_gone(&after, &[":1.5".into()]);
        assert!(!offers(gone) && offers(here));
        done(&path);
    }

    #[test]
    fn the_new_shell_can_answer_for_a_question_of_the_old_one() {
        let path = scratch("again");
        let yes = [("yes".to_string(), "Yes".to_string())];
        let question = |sender: Option<&str>| Notification {
            actions: yes.to_vec(),
            sync_tag: Some("question".into()),
            bus_name: sender.map(Into::into),
            ..n("Posture", "?")
        };
        let before = shell(&path);
        let own = store::store_add(&before, question(None));

        let after = shell(&path);
        // Somebody else's with the same tag is not ours.
        store::store_add(
            &after,
            Notification {
                app_name: "Other".into(),
                ..question(Some(":1.5"))
            },
        );
        let popped = Rc::new(Cell::new(0));
        let count = popped.clone();
        after
            .borrow()
            .connect_notify(move |_| count.set(count.get() + 1))
            .forever();
        assert_eq!(
            store::store_offer_again(&after, "question", &yes),
            Some(own)
        );
        assert_eq!(popped.get(), 0);
        assert_eq!(after.borrow().all()[0].actions, yes);
        store::store_close(&after, own, CloseReason::Dismissed);
        assert_eq!(store::store_offer_again(&after, "question", &yes), None);
        done(&path);
    }

    #[test]
    fn only_the_user_may_read_it_and_pictures_stay_out() {
        let path = scratch("private");
        store::store_add(
            &shell(&path),
            Notification {
                image: Some(ImageSource::Data(ImageData {
                    width: 1,
                    height: 1,
                    rowstride: 4,
                    has_alpha: true,
                    bits_per_sample: 8,
                    data: vec![7; 4],
                })),
                ..n("Chat", "x")
            },
        );
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(path.parent().unwrap()), mode(&path)), (0o700, 0o600));
        assert!(shell(&path).borrow().all()[0].image.is_none());
        done(&path);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_an_empty_history() {
        let path = scratch("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{\"notifications\": [").unwrap();
        let store = shell(&path);
        assert!(store.borrow().all().is_empty());
        assert_eq!(store::store_add(&store, n("Mail", "one")), 1);
        // One written by another version: what it lacks has its default.
        std::fs::write(
            &path,
            r#"{"notifications":[{"id":9,"summary":"x","new":1}]}"#,
        )
        .unwrap();
        let store = shell(&path);
        assert_eq!(store.borrow().all()[0].summary, "x");
        assert_eq!(store::store_add(&store, n("Mail", "two")), 10);
        done(&path);
    }
}
