//! The window as a whole: panes freed, prefixes claimed once, what a host lacks.

use posture_host::Host;

use super::marks::without_system_sections;
use super::table::{Group, Pane, pane_prefixes, prefixes};

use super::*;

/// Services with something to show, all of it made up.
fn services() -> Services {
    Services {
        audio: Some(posture_audio::AudioService::fixture(
            posture_audio::made_up(),
        )),
        ..Default::default()
    }
}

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
        let section = SettingsSection::new(&services());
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
            let section = SettingsSection::new(&services());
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
        let section = SettingsSection::new(&services());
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

/// On a machine without NixOS no pane names it: not in a prefix, not in what
/// a search finds.
#[test]
fn a_bare_host_names_nothing_it_does_not_have() {
    const WORDS: [&str; 1] = ["nixos"];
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
    let system = PANES.iter().find(|p| p.name == "system").unwrap();
    assert_ne!(system.glyph(Host::BARE), system.glyph(Host::FULL));
}

/// The list, from its top: each group once, and in this order. The stack
/// names are in links and scripts, so they stay.
#[test]
fn the_pages_are_in_the_order_people_look_for_them() {
    let list = |host| -> Vec<String> {
        PANES
            .iter()
            .filter(|p| p.is_on(host))
            .map(|p| format!("{} / {} ({})", p.group.title(), p.title, p.name))
            .collect()
    };
    let all = [
        "Connections / Displays (displays)",
        "Connections / Sound (audio)",
        "Connections / Bluetooth (bluetooth)",
        "Connections / Network (network)",
        "Look / Appearance (look)",
        "Look / Glass (glass)",
        "Desktop / Bar (bar)",
        "Desktop / Launcher (launcher)",
        "Desktop / Apps (apps)",
        "Desktop / Notifications (alerts)",
        "Desktop / Keyboard & pointer (input)",
        "This computer / Lock & sleep (idle)",
        "This computer / Battery (battery)",
        "This computer / System (system)",
        "This computer / Troubleshooting (quality)",
    ];
    assert_eq!(list(Host::FULL), all);
    let no_battery = Host {
        battery: false,
        ..Host::FULL
    };
    let rest: Vec<&str> = all
        .into_iter()
        .filter(|p| !p.contains("(battery)"))
        .collect();
    assert_eq!(list(no_battery), rest);
}

/// The prefix list and the launcher's page rows say the page's name.
#[test]
fn the_prefix_list_has_the_names_of_the_pages() {
    let named: Vec<String> = prefixes().map(|(_, title)| title).collect();
    let pages: Vec<String> = PANES
        .iter()
        .filter(|p| p.is_on(Host::here()))
        .map(|p| format!("Settings · {}", p.title))
        .collect();
    assert_eq!(named, pages);
}

/// As many pages as are planned, 4, 3, 5 and 5 in the groups.
fn all_planned() -> Vec<Pane> {
    [
        (Group::Connections, 4),
        (Group::Look, 3),
        (Group::Desktop, 5),
        (Group::Computer, 5),
    ]
    .into_iter()
    .flat_map(|(group, n)| std::iter::repeat_n(Pane { group, ..PANES[0] }, n))
    .collect()
}

#[test]
fn seventeen_pages_fit_and_a_low_screen_scrolls_to_the_open_one() {
    use posture_ui::gtk_test::{run, settle};
    run("the list of pages", || {
        posture_ui::theme::load_css();
        let list = posture_ui::ui::list("Settings pages");
        list.set_selection_mode(gtk4::SelectionMode::Single);
        let rows = fill(&list, all_planned().iter());
        assert_eq!(rows.len(), 17);
        let scroller = sidebar_scroller(&list);
        keep_selected_in_view(&scroller, &list);
        let sidebar = posture_ui::ui::vbox(3);
        sidebar.add_css_class("settings-sidebar");
        sidebar.append(&scroller);
        // As low as the list is on a small screen, however tall the window.
        scroller.set_vexpand(false);
        scroller.set_valign(gtk4::Align::Start);
        scroller.set_height_request(300);
        let window = gtk4::Window::builder()
            .default_width(240)
            .child(&sidebar)
            .build();
        window.present();
        settle(200);
        let needs = list.measure(gtk4::Orientation::Vertical, 240).1;
        assert!((500..=700).contains(&needs), "the list is {needs} px high");

        let in_view = |row: &gtk4::ListBoxRow| {
            let at = row.compute_bounds(&scroller).unwrap();
            at.y() >= -0.5 && at.y() + at.height() <= scroller.height() as f32 + 0.5
        };
        let (first, last) = (&rows[0].1, &rows[16].1);
        assert!(in_view(first) && !in_view(last));
        list.select_row(Some(last));
        settle(200);
        assert!(in_view(last), "the last page, opened");
        list.select_row(Some(first));
        settle(200);
        assert!(in_view(first), "the first page, opened");
        window.destroy();
    });
}

/// Settings are dropped a while after they close, and open on the page they
/// were closed on; on Appearance the first time, or when that page is gone.
#[test]
fn settings_open_on_the_page_that_was_open_last() {
    use posture_ui::gtk_test::{run, settle};
    run("the last page", || {
        let page = |w: &crate::window::SettingsWindow| {
            let name = w.section().stack.visible_child_name();
            name.unwrap().to_string()
        };
        last::keep("no-such-page");
        let settings = window("dev.posture.test.last.one");
        settings.open(Open::Last);
        assert_eq!(page(&settings), "look");
        settings.open(Open::Pane("bar"));
        settle(100);
        settings.hide();
        settle(400);
        drop(settings);
        let settings = window("dev.posture.test.last.two");
        settings.open(Open::Last);
        assert_eq!(page(&settings), "bar");
        settings.hide();
        settle(400);
    });
}

/// What the app hands to settings reaches the pages.
#[test]
fn a_page_is_given_the_services() {
    posture_ui::gtk_test::run("services", || {
        let audio = posture_audio::AudioService::fixture(Default::default());
        let services = Services {
            audio: Some(audio.clone()),
            ..Default::default()
        };
        let section = SettingsSection::new(&services);
        let held = section.services.audio.as_ref().unwrap();
        assert!(Rc::ptr_eq(held, &audio));
    });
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

/// How far `w` stands in from the outer edge of `around`: left, top, right
/// and bottom. A widget's own coordinates begin inside its border and
/// padding, so both are measured in them.
fn insets(w: &gtk4::Widget, around: &gtk4::Widget) -> (f32, f32, f32, f32) {
    let (w, a) = (
        w.compute_bounds(around).unwrap(),
        around.compute_bounds(around).unwrap(),
    );
    (
        w.x() - a.x(),
        w.y() - a.y(),
        a.x() + a.width() - w.x() - w.width(),
        a.y() + a.height() - w.y() - w.height(),
    )
}

/// The search field sits in the card's top corner: its inset is one number
/// at the side and the top, and its radius (half its height, a capsule) is
/// the card's less that inset (docs/internals/design-system.md §3.6). The
/// focus ring, outside the field, is concentric with the card then too.
#[test]
fn the_search_field_is_concentric_with_the_card() {
    posture_ui::gtk_test::run("settings search corner", || {
        posture_ui::theme::load_css();
        let section = SettingsSection::new(&services());
        // The card as `window.rs` builds it.
        let card = posture_ui::ui::vbox(0);
        posture_ui::ui::card::adopt(&card, posture_ui::ui::Card::Floating);
        card.add_css_class("settings-card");
        card.append(section.widget());
        let window = gtk4::Window::builder()
            .default_width(900)
            .default_height(700)
            .child(&card)
            .build();
        window.present();
        posture_ui::gtk_test::wait_until("settings is laid out", || section.search.width() > 0);
        let (left, top, _, _) = insets(section.search.upcast_ref(), card.upcast_ref());
        let field = section.search.compute_bounds(&card).unwrap();
        assert_eq!(left, top, "the side and the top");
        assert_eq!(
            field.height() / 2.0 + left,
            posture_tokens::radius("card") as f32
        );
        window.destroy();
    });
}

/// How round `w` is drawn, for whatever paints a shape of its own. `None`
/// for what has no edge (words, a box, a slider's thin rail). A drawing
/// says its own by its name, since nothing else can tell; a new one that
/// lands in a corner has to be added here.
fn drawn_radius(w: &gtk4::Widget, height: f32) -> Option<f32> {
    use crate::panes::look::swatches::{STRIP_CORNER, STRIP_NAME};
    let tile = posture_tokens::radius("tile") as f32;
    let in_dropdown =
        || w.css_name() == "button" && w.parent().is_some_and(|p| p.has_css_class("ui-dropdown"));
    if ["ui-pick-thumb", "ui-well", "ui-screen-tile", "ui-thumb"]
        .iter()
        .any(|c| w.has_css_class(c))
    {
        Some(tile)
    } else if ["ui-btn", "ui-chip", "ui-entry", "ui-swatch", "ui-switch"]
        .iter()
        .any(|c| w.has_css_class(c))
        || in_dropdown()
    {
        // A capsule.
        Some(height / 2.0)
    } else if w.widget_name() == STRIP_NAME {
        Some(STRIP_CORNER as f32)
    } else if w.is::<gtk4::DrawingArea>() {
        Some(0.0)
    } else {
        None
    }
}

/// How much further in a shape may stand from one side of a corner than from
/// the other: a switch centred in a row of two lines, a chip on the text
/// line.
const LEAN: f32 = posture_tokens::space(2) as f32;

/// What is wrong with a shape of radius `r`, `dx` and `dy` in from a corner
/// of radius `outer`: nothing when it is concentric (§3.6), or stands far
/// enough in that the gap at the corner is no narrower than at the sides.
fn corner_fault(outer: f32, r: f32, dx: f32, dy: f32) -> Option<String> {
    if (dx - dy).abs() <= 1.0 && dx < outer {
        let want = outer - dx.min(dy);
        return ((r - want).abs() > 1.0).then(|| format!("{dx}, {dy} in: {r} round, not {want}"));
    }
    if dx < outer && dy < outer && (dx - dy).abs() > LEAN {
        return Some(format!(
            "{dx} in from the side, {dy} from the top or the foot"
        ));
    }
    let (cx, cy) = (outer - dx - r, outer - dy - r);
    if cx <= 0.0 || cy <= 0.0 {
        return None;
    }
    let gap = outer - cx.hypot(cy) - r;
    (gap < dx.min(dy) - 1.0).then(|| format!("{dx}, {dy} in: {r} round leaves {gap} at the corner"))
}

#[test]
fn a_corner_fault_is_a_shape_too_square_or_too_round_for_its_place() {
    // The colour strip as it was, and as it is.
    assert!(corner_fault(20.0, 6.0, 4.0, 4.0).is_some());
    assert_eq!(corner_fault(20.0, 16.0, 4.0, 4.0), None);
    // A dropdown and a switch at a row's end; the switch in a two-line row.
    assert_eq!(corner_fault(20.0, 12.0, 8.0, 8.0), None);
    assert_eq!(corner_fault(20.0, 12.0, 8.0, 12.0), None);
    // A tile where a nested fill belongs, and a square just off the corner.
    assert!(corner_fault(20.0, 20.0, 4.0, 4.0).is_some());
    assert!(corner_fault(20.0, 0.0, 4.0, 6.0).is_some());
    // A button on the text line, close to the foot.
    assert!(corner_fault(20.0, 16.0, 12.0, 4.0).is_some());
}

/// Whatever ends a group is concentric with the group's corner, on every
/// pane: a control, a grid's tile, a picture or a drawing.
#[test]
fn what_stands_in_a_groups_corner_is_concentric_with_it() {
    posture_ui::gtk_test::run("settings group corners", || {
        posture_ui::theme::load_css();
        let section = SettingsSection::new(&services());
        let window = gtk4::Window::builder()
            .default_width(980)
            .default_height(900)
            .child(section.widget())
            .build();
        window.present();
        let outer = posture_tokens::radius("tile") as f32;
        let (mut faults, mut met) = (Vec::new(), 0);
        for pane in PANES.iter().filter(|p| p.is_on(Host::here())) {
            section.show(pane.name);
            let page = section.stack.child_by_name(pane.name).unwrap();
            posture_ui::gtk_test::wait_drawn(&window);
            let shown = |w: &gtk4::Widget| w.is_mapped() && w.width() > 0;
            for group in reveal::descendants(&page)
                .into_iter()
                .filter(|w| w.has_css_class("settings-group") && shown(w))
            {
                for w in reveal::descendants(&group).into_iter().filter(&shown) {
                    let Some(b) = w.compute_bounds(&group) else {
                        continue;
                    };
                    let Some(r) = drawn_radius(&w, b.height()) else {
                        continue;
                    };
                    let (left, top, right, bottom) = insets(&w, &group);
                    for (dx, dy, at) in [
                        (left, top, "top left"),
                        (right, top, "top right"),
                        (right, bottom, "bottom right"),
                        (left, bottom, "bottom left"),
                    ] {
                        if dx >= outer || dy >= outer {
                            continue;
                        }
                        met += 1;
                        if let Some(fault) = corner_fault(outer, r, dx, dy) {
                            let what = w.css_classes().join(".");
                            faults.push(format!(
                                "{}: {} {what}, {at}: {fault}",
                                pane.title,
                                w.css_name()
                            ));
                        }
                    }
                }
            }
        }
        window.destroy();
        assert!(met > 10, "only {met} things stood in a corner");
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    });
}

/// The mark on a changed row moves nothing: with every row marked, each
/// name, control and row is where it is with none.
#[test]
fn a_marked_row_stands_as_an_unmarked_one() {
    posture_ui::gtk_test::run("settings marks move nothing", || {
        posture_ui::theme::load_css();
        let section = SettingsSection::new(&services());
        // A size of its own: the compositor resizes the window whenever
        // another test's comes or goes, between the two measurements too.
        section.widget().set_size_request(980, 900);
        section.widget().set_halign(gtk4::Align::Start);
        section.widget().set_valign(gtk4::Align::Start);
        let window = gtk4::Window::builder()
            .default_width(980)
            .default_height(900)
            .child(section.widget())
            .build();
        window.present();
        let mut marked = 0;
        for pane in PANES.iter().filter(|p| p.is_on(Host::here())) {
            section.show(pane.name);
            let page = section.stack.child_by_name(pane.name).unwrap();
            // What is seen in a row but the mark itself, which comes and
            // goes. Not the boxes between: one that takes a row's slack may
            // share it otherwise and move nothing.
            let places = |changed: bool| {
                section.show_marks(|_| changed);
                posture_ui::gtk_test::wait_drawn(&window);
                let marks = section.marks.borrow();
                reveal::descendants(&page)
                    .into_iter()
                    .filter(|w| w.has_css_class("settings-row") && w.is_mapped())
                    .flat_map(|row| {
                        let mut parts = reveal::descendants(&row);
                        parts.retain(|w| {
                            w.is_mapped()
                                && (*w == row || !w.is::<gtk4::Box>())
                                && !marks.iter().any(|m| w == &m.back || w.is_ancestor(&m.back))
                        });
                        parts
                    })
                    .map(|w| {
                        let b = w.compute_bounds(&page).unwrap();
                        let what = w.css_classes().join(".");
                        (what, b.x(), b.y(), b.width(), b.height())
                    })
                    .collect::<Vec<_>>()
            };
            let moved: Vec<_> = places(false)
                .into_iter()
                .zip(places(true))
                .filter(|(before, after)| before != after)
                .collect();
            assert!(moved.is_empty(), "{}: {moved:?}", pane.title);
            marked += section
                .marks
                .borrow()
                .iter()
                .filter(|m| m.back.is_mapped())
                .count();
        }
        window.destroy();
        assert!(marked > 10, "only {marked} marks were on screen");
    });
}

/// A press puts the system's value back, and the mark, its line at the foot
/// and the keyboard follow.
#[test]
fn a_marks_press_puts_the_systems_value_back() {
    posture_ui::gtk_test::run("settings mark press", || {
        const KEY: &str = "idle.lock_after_s";
        let system = posture_model::store::Settings::default();
        let section = SettingsSection::new(&services());
        section.show("idle");
        let shown = || {
            let marks = section.marks.borrow();
            let mark = marks.iter().find(|m| m.keys.contains(&KEY)).unwrap();
            let legends = section.legends.borrow();
            let legend = legends.iter().find(|(tab, _)| *tab == "idle").unwrap();
            (mark.back.clone(), legend.1.get_visible())
        };
        assert!(!shown().0.get_visible() && !shown().1);
        posture_model::store::update(|s| s.set(KEY, serde_json::json!(4242)).unwrap());
        posture_ui::gtk_test::wait_until("the mark shows", || shown().0.get_visible());
        assert!(shown().1, "the line at the foot");
        shown().0.emit_clicked();
        posture_ui::gtk_test::wait_until("the mark goes", || !shown().0.get_visible());
        assert!(!shown().1);
        assert_eq!(posture_model::store::current().get(KEY), system.get(KEY));
    });
}

/// Whatever can have the focus in settings has a name for a screen reader:
/// the search, the list of pages and each page. A new row built by hand gets
/// one from `posture_ui::ui::a11y`.
#[test]
fn everything_in_settings_has_a_name() {
    use posture_ui::ui::a11y;
    posture_ui::gtk_test::run("names in settings", || {
        let section = SettingsSection::new(&services());
        let window = gtk4::Window::builder().child(section.widget()).build();
        window.present();
        let mut faults = std::collections::BTreeSet::new();
        // A page may have none: Glass, on a compositor without it.
        let mut met = 0;
        for pane in PANES.iter().filter(|p| p.is_on(Host::here())) {
            section.show(pane.name);
            // The displays and the devices are listed off the thread.
            posture_ui::gtk_test::settle_work(400);
            let page = section.stack.child_by_name(pane.name).unwrap();
            met += a11y::controls(&page).len();
            for fault in a11y::nameless(&page) {
                faults.insert(format!("{}: {fault}", pane.title));
            }
        }
        section.search_for("scroll");
        for fault in a11y::nameless(section.widget()) {
            faults.insert(fault);
        }
        window.destroy();
        assert!(met > 30, "only {met} controls were met");
        let faults: Vec<String> = faults.into_iter().collect();
        assert!(faults.is_empty(), "no name:\n{}", faults.join("\n"));
    });
}

/// The list of pages says which one is open.
#[test]
fn the_open_page_is_the_selected_one() {
    posture_ui::gtk_test::run("the open page", || {
        let section = SettingsSection::new(&services());
        section.show("bar");
        for (name, row) in &section.rows {
            assert!(gtk4::test_accessible_has_state(
                row,
                gtk4::AccessibleState::Selected
            ));
            assert_eq!(row.is_selected(), *name == "bar", "{name}");
        }
    });
}

fn window(id: &str) -> Rc<crate::window::SettingsWindow> {
    let app = gtk4::Application::builder()
        .application_id(id)
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let _ = app.register(gtk4::gio::Cancellable::NONE);
    crate::window::SettingsWindow::new(&app, &Services::default())
}

/// The button that says `words`, in `root`.
fn button(root: &impl IsA<gtk4::Widget>, words: &str) -> gtk4::Button {
    posture_ui::ui::a11y::controls(root)
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Button>().ok())
        .find(|b| b.label().as_deref() == Some(words))
        .unwrap_or_else(|| panic!("no button {words:?}"))
}

fn focus(window: &gtk4::Window) -> Option<gtk4::Widget> {
    gtk4::prelude::GtkWindowExt::focus(window)
}

/// The form, the search, and settings themselves.
/// (`posture_ui::ui::escape` tests a menu.)
#[test]
fn escape_closes_the_innermost_thing_first() {
    use posture_ui::gtk_test::{run, settle};
    run("escape in settings", || {
        let settings = window("dev.posture.test.escape");
        settings.open(Open::Pane("input"));
        settle(400);
        let page = settings.section().stack.child_by_name("input").unwrap();
        let add = button(&page, "Add layout");
        add.emit_clicked();
        settle(50);
        assert_eq!(add.label().as_deref(), Some("Done"));
        assert_ne!(focus(settings.window()), Some(add.clone().upcast()));
        settings.section().search_text("scroll");

        settings.escape();
        assert_eq!(add.label().as_deref(), Some("Add layout"), "the form");
        assert_eq!(focus(settings.window()), Some(add.upcast()));
        assert_eq!(settings.section().search.text(), "scroll");
        settings.escape();
        assert_eq!(settings.section().search.text(), "", "the search");
        assert!(settings.is_shown());

        settings.escape();
        assert!(!settings.is_shown());
    });
}

/// The arrows pass a page without opening it; Enter, a click and Tab do not
/// wait.
#[test]
fn a_page_opens_when_the_arrows_rest_on_it() {
    use posture_ui::gtk_test::{run, settle};
    run("pages at rest", || {
        let section = SettingsSection::new(&services());
        section.show("look");
        let row = |name: &str| {
            let (_, row) = section.rows.iter().find(|(n, _)| *n == name).unwrap();
            row.clone()
        };
        let open = || section.stack.visible_child_name().unwrap().to_string();
        section.nav.select_row(Some(&row("glass")));
        section.nav.select_row(Some(&row("idle")));
        assert_eq!(open(), "look");
        settle(300);
        assert_eq!(open(), "idle");
        assert!(section.stack.child_by_name("glass").is_none(), "passed by");
        section.nav.select_row(Some(&row("bar")));
        section
            .nav
            .emit_by_name::<()>("row-activated", &[&row("bar")]);
        assert_eq!(open(), "bar");
    });
}

/// Settings go away for a dialog and come back on its button, however it
/// ended; not when somebody opened them in the meantime.
#[test]
fn settings_step_aside_and_come_back() {
    use posture_settings_kit::away::{Back, run as run_program, step_aside};
    use posture_ui::gtk_test::{run, settle, wait_until};
    use std::cell::{Cell, RefCell};
    run("settings step aside", || {
        let settings = window("dev.posture.test.away");
        settings.open(Open::Pane("input"));
        settle(400);
        let page = settings.section().stack.child_by_name("input").unwrap();
        let from = button(&page, "Add layout");
        let held: Rc<RefCell<Option<Back>>> = Rc::default();
        let aside = || {
            let h = held.clone();
            step_aside(&from, move |back| {
                h.replace(Some(back));
            });
            wait_until("settings are gone", || held.borrow().is_some());
            assert!(!settings.window().is_visible(), "off the screen first");
            assert!(settings.is_away());
        };
        aside();
        held.take();
        wait_until("settings are back", || settings.is_shown());
        assert_eq!(focus(settings.window()), Some(from.clone().upcast()));
        assert!(!settings.is_away());

        aside();
        settings.open(Open::Pane("bar"));
        settle(50);
        settings.hide();
        settle(300);
        held.take();
        settle(100);
        assert!(!settings.is_shown(), "they were opened and closed by hand");

        settings.open(Open::Pane("input"));
        settle(300);
        for (program, ends_well) in [("true", true), ("false", false), ("/nonexistent", false)] {
            let ended = Rc::new(Cell::new(None));
            let e = ended.clone();
            run_program(&from, &[program.as_ref()], move |ok| e.set(Some(ok)));
            wait_until("the program ended", || ended.get().is_some());
            assert_eq!(ended.get(), Some(ends_well), "{program}");
            wait_until("settings are back", || settings.is_shown());
        }
    });
}
