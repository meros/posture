//! The window as a whole: panes freed, prefixes claimed once, what a host lacks.

use posture_host::Host;

use super::marks::without_system_sections;
use super::table::{Group, pane_prefixes, prefixes};

use super::*;

/// The gutter's handler sits on the scroller's adjustment, which the
/// scrollbar holds: it must not hold the scrollbar back.
#[test]
fn a_kept_gutter_lets_its_scroller_go() {
    posture_ui::gtk_test::run("gutter freed", || {
        let scroller = {
            let stack = gtk4::Stack::new();
            let scroller = gtk4::ScrolledWindow::builder().child(&stack).build();
            keep_gutter(&scroller, &stack);
            scroller
        };
        posture_ui::gtk_test::assert_freed("kept gutter", scroller);
    });
}

/// The search hits are built again on every keystroke: the rows a new
/// query replaces go.
#[test]
fn replaced_search_hits_are_freed() {
    posture_ui::gtk_test::run("search hits freed", || {
        let section = SettingsSection::new();
        section.search_for("scroll");
        let hits = posture_ui::gtk_test::watch_children(&section.results);
        assert!(!hits.is_empty());
        section.search_for("wallpaper");
        hits.assert_gone("replaced search hits");
        let hits = posture_ui::gtk_test::watch_children(&section.results);
        section.search_for("");
        hits.assert_gone("search hits after the query is cleared");
    });
}

/// Settings is dropped once it stays closed and built again on the
/// next open (the app's `surfaces.rs`): each pane, built, goes with it,
/// and so do the subscriptions it took.
#[test]
fn every_pane_is_freed_with_settings() {
    posture_ui::gtk_test::run("settings panes freed", || {
        let slots = posture_model::store::slot_count();
        let mut failures = Vec::new();
        for pane in PANES.iter().filter(|p| p.is_on(Host::here())) {
            let section = SettingsSection::new();
            section.show(pane.name);
            assert!(
                section.stack.child_by_name(pane.name).is_some(),
                "{} was not built",
                pane.name
            );
            // The panes' file scans finish off the thread.
            posture_ui::gtk_test::settle_work(300);
            let root = section.widget().clone();
            let watched = posture_ui::gtk_test::watch(&root);
            // What the window's teardown does to the tree
            // (`Surface::teardown`).
            posture_ui::teardown::cut(root.upcast_ref());
            drop(section);
            drop(root);
            if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                watched.assert_gone_within(pane.name, 10_000)
            })) {
                failures.push(
                    e.downcast_ref::<String>()
                        .cloned()
                        .unwrap_or_else(|| pane.name.to_string()),
                );
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n\n"));
        assert_eq!(
            posture_model::store::slot_count(),
            slots,
            "the settings store's subscriptions"
        );
    });
}

/// A pane is built the first time it is shown, not before.
#[test]
fn panes_are_built_when_shown() {
    posture_ui::gtk_test::run("panes built on show", || {
        let section = SettingsSection::new();
        let built = |s: &SettingsSection| {
            PANES
                .iter()
                .filter(|p| s.stack.child_by_name(p.name).is_some())
                .count()
        };
        assert_eq!(built(&section), 1, "only the first pane, on open");
        section.show("quality");
        assert_eq!(built(&section), 2);
    });
}

#[test]
fn every_prefix_is_claimed_by_one_pane() {
    let mut seen = std::collections::HashSet::new();
    for pane in &PANES {
        for prefix in pane.prefixes {
            assert!(seen.insert(*prefix), "{prefix} is claimed twice");
        }
    }
    let here = || PANES.iter().filter(|p| p.is_on(Host::here()));
    assert_eq!(prefixes().count(), here().count());
    let names: Vec<&str> = pane_prefixes().iter().map(|(_, name)| *name).collect();
    let panes: Vec<&str> = here().map(|p| p.name).collect();
    assert_eq!(names, panes);
}

/// On a machine without nx, NixOS or Fyr no pane says any of them: not
/// in a prefix, not in what a search finds.
#[test]
fn a_bare_host_names_nothing_it_does_not_have() {
    const WORDS: [&str; 5] = ["nx", "nixos", "nixos-config", "fyr", "fyrd"];
    let named = |host| {
        let mut found = Vec::new();
        for pane in &PANES {
            let entries = pane.search(host).iter();
            let texts = entries
                .flat_map(|e| [&[e.group, e.title, e.subtitle][..], e.keywords].concat())
                .chain(pane.prefixes(host).iter().copied());
            for text in texts {
                if text
                    .to_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| WORDS.contains(&w))
                {
                    found.push(format!("{}: {text}", pane.title));
                }
            }
        }
        found
    };
    assert_eq!(named(Host::BARE), Vec::<String>::new());
    assert!(!named(Host::FULL).is_empty());
    let system = PANES.iter().find(|p| p.name == "system").unwrap();
    assert_ne!(system.glyph(Host::BARE), system.glyph(Host::FULL));
}

#[test]
fn machine_panes_come_last() {
    // Machine panes after settings panes, so the sidebar's groups are
    // each one run.
    let groups: Vec<Group> = PANES.iter().map(|p| p.group).collect();
    assert!(
        groups
            .windows(2)
            .all(|w| !(w[0] == Group::Machine && w[1] == Group::Settings))
    );
}

#[test]
fn a_section_the_system_holds_again_leaves_the_file() {
    let system = posture_model::store::Settings::default();
    let mut user = posture_model::store::Settings::default();
    user.set("idle.lock_after_s", serde_json::json!(4242))
        .unwrap();
    user.set("bar.clock_24h", system.get("bar.clock_24h").unwrap())
        .unwrap();
    // Put back to the system's: the idle section leaves, bar was never
    // different and leaves too; one still different stays.
    let mut back = user.clone();
    back.set(
        "idle.lock_after_s",
        system.get("idle.lock_after_s").unwrap(),
    )
    .unwrap();
    let cleaned = without_system_sections(&back, &system, &["idle.lock_after_s", "bar.clock_24h"]);
    assert!(cleaned.is_default(), "{cleaned:?}");
    let kept = without_system_sections(&user, &system, &["idle.lock_after_s"]);
    assert_eq!(kept.get("idle.lock_after_s"), Some(serde_json::json!(4242)));
}
