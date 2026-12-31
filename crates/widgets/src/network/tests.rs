use posture_devices::network::fixture::{self, snapshot};
use posture_devices::network::service::Ask;
use posture_devices::network::{ActiveConnection, Link};
use posture_ui::gtk_test::{assert_freed, run, settle, wait_until};
use posture_ui::ui::a11y;

use super::*;

#[test]
fn the_tile_says_why_wifi_is_in_its_state() {
    let st = |name: &str| wifi_tile_status(&snapshot(name));
    assert_eq!(st(""), "Example 5G");
    assert_eq!(st("connecting"), "Joining Example 5G…");
    assert_eq!(st("airplane"), "Airplane mode");
    assert_eq!(st("service-down"), "");
    let mut off = snapshot("");
    off.wifi_enabled = false;
    off.active = ActiveConnection::Ethernet {
        device: "enp0s31f6".into(),
    };
    assert_eq!(wifi_tile_status(&off), "Off · on Ethernet");
    off.active = ActiveConnection::Disconnected;
    assert_eq!(wifi_tile_status(&off), "Off");
}

#[test]
fn the_page_says_why_it_shows_no_networks() {
    assert_eq!(wifi_note(&snapshot("")), None);
    let title = |name: &str| wifi_note(&snapshot(name)).map(|n| n.title);
    assert_eq!(title("no-wifi"), Some("No Wi-Fi hardware"));
    assert_eq!(title("blocked"), Some("Wi-Fi is off at a hardware switch"));
    assert_eq!(title("airplane"), Some("Wi-Fi is off"));
    assert_eq!(title("service-down"), None, "that is said once");
}

#[test]
fn a_missing_service_and_a_stopped_one_have_their_own_words() {
    let note = |name: &str, nixos| service_note(&fixture::state(name), nixos);
    assert_eq!(note("", true), None);
    let stopped = note("service-down", true).expect("a note");
    assert_eq!(stopped.title, "The network service is not answering");
    assert!(!stopped.nix);
    assert!(note("no-service", true).expect("a note").nix);
    assert!(!note("no-service", false).expect("a note").nix);
}

/// One page in a window, and what it stands on.
struct Page {
    window: gtk4::Window,
    root: gtk4::Box,
    controls: NetworkControls,
}

fn page(service: &Rc<NetworkService>, place: Place) -> Page {
    let root = ui::vbox(0);
    let controls = NetworkControls::new(service.clone(), place, &root);
    for part in [
        &controls.trouble,
        &controls.wifi,
        &controls.networks,
        &controls.vpn,
    ] {
        root.append(part);
    }
    if let Some(rest) = &controls.rest {
        for part in [&rest.wired, &rest.others, &rest.saved] {
            root.append(part);
        }
    }
    let scroll = gtk4::ScrolledWindow::builder().child(&root).build();
    let window = gtk4::Window::builder()
        .child(&scroll)
        .default_width(600)
        .default_height(700)
        .build();
    window.present();
    wait_until("the page is up", || root.is_mapped());
    Page {
        window,
        root,
        controls,
    }
}

fn button(root: &gtk4::Box, label: &str) -> Button {
    let named = |w: &gtk4::Widget| {
        let button = w.downcast_ref::<Button>()?;
        (button.label().as_deref() == Some(label)).then(|| button.clone())
    };
    let all = a11y::controls(root);
    all.iter()
        .find_map(named)
        .unwrap_or_else(|| panic!("no button {label:?}"))
}

#[test]
fn networks_are_looked_for_while_a_page_shows_them_and_not_after() {
    run("two pages, one look", || {
        let service = NetworkService::fixture(fixture::state(""));
        assert_eq!(service.runs(), (false, false));
        let launcher = page(&service, Place::Launcher);
        let settings = page(&service, Place::Settings);
        assert_eq!(service.runs(), (true, true));
        launcher.window.destroy();
        settle(2500);
        assert_eq!(service.runs(), (true, true), "the settings still show them");
        settings.window.destroy();
        wait_until("the last one ends it", || service.runs() == (false, false));
    });
}

#[test]
fn both_pages_follow_one_join() {
    run("a join in two places", || {
        let service = NetworkService::fixture(fixture::state(""));
        let launcher = page(&service, Place::Launcher);
        let settings = page(&service, Place::Settings);
        service.sent();
        launcher.controls.parts.rows.borrow()["Example"].activator()();
        let path = service.state().snap.saved[1].path.clone();
        assert!(service.sent() == [Command::Network(Ask::Saved(path))]);

        service.set_fixture(fixture::state("connecting"));
        for page in [&launcher, &settings] {
            assert!(page.controls.parts.current.root.is_visible());
            assert!(!page.controls.parts.rows.borrow().contains_key("Example 5G"));
            button(&page.root, "Cancel");
        }
        launcher.window.destroy();
        settings.window.destroy();
    });
}

#[test]
fn only_the_settings_have_what_is_saved_and_the_adapters() {
    run("the launcher's page is the short one", || {
        let service = NetworkService::fixture(fixture::state(""));
        let launcher = page(&service, Place::Launcher);
        assert!(launcher.controls.rest.is_none());
        let words: Vec<String> = a11y::controls(&launcher.root)
            .iter()
            .filter_map(|w| w.downcast_ref::<Button>()?.label())
            .map(Into::into)
            .collect();
        for gone in ["Forget", "Details", "Block"] {
            assert!(!words.iter().any(|w| w == gone), "{gone} is in {words:?}");
        }
        let settings = page(&service, Place::Settings);
        let rest = settings.controls.rest.as_ref().expect("the rest");
        assert!(rest.saved.is_visible() && rest.wired.is_visible());
        assert!(!rest.others.is_visible());
        launcher.window.destroy();
        settings.window.destroy();
    });
}

#[test]
fn a_switch_moved_to_match_the_network_tells_it_nothing() {
    run("switches follow", || {
        let service = NetworkService::fixture(fixture::state(""));
        let settings = page(&service, Place::Settings);
        service.sent();
        let mut state = fixture::state("");
        state.snap.saved[0].autoconnect = false;
        if let Some(d) = &mut state.snap.wifi_details {
            d.autoconnect = false;
        }
        state.snap.vpns[0].active = true;
        service.set_fixture(state);
        for name in ["airplane", "no-wifi", "both", "service-down", ""] {
            service.set_fixture(fixture::state(name));
            settle(20);
        }
        assert!(service.sent().is_empty(), "nobody moved a switch");
        settings.window.destroy();
    });
}

#[test]
fn a_cable_alone_has_no_wifi_group_and_a_stopped_service_comes_back() {
    run("what the settings show", || {
        let service = NetworkService::fixture(fixture::state("no-wifi"));
        let p = page(&service, Place::Settings);
        let c = &p.controls;
        let rest = c.rest.as_ref().expect("the rest");
        assert!(!c.wifi.is_visible() && !c.networks.is_visible());
        assert!(rest.wired.is_visible());

        service.set_fixture(fixture::state("service-down"));
        assert!(c.trouble.is_visible());
        for part in [&c.wifi, &c.networks, &rest.wired, &rest.saved] {
            assert!(!part.is_visible());
        }
        let opens = |root| {
            a11y::controls(root).iter().any(|w| {
                let button = w.downcast_ref::<Button>();
                button.is_some_and(|b| {
                    b.is_mapped() && b.label().as_deref() == Some("Add from a file…")
                })
            })
        };
        assert!(!opens(&c.vpn), "there is nothing to add it to");
        service.set_fixture(fixture::state(""));
        assert!(!c.trouble.is_visible());
        assert!(c.wifi.is_visible() && c.networks.is_visible());

        // A cable beside it: the Wi-Fi in use keeps its card.
        service.set_fixture(fixture::state("both"));
        assert!(c.parts.current.root.is_visible());
        p.window.destroy();
    });
}

#[test]
fn an_adapter_keeps_its_open_details_when_a_cable_goes_in() {
    run("details stay open", || {
        let service = NetworkService::fixture(fixture::state(""));
        let p = page(&service, Place::Settings);
        let wired = &p.controls.rest.as_ref().expect("the rest").wired;
        let details = button(wired, "Details");
        details.emit_clicked();
        assert_eq!(details.label().as_deref(), Some("Less"));
        assert_eq!(service.state().snap.interfaces[0].link, Link::NoCable);
        service.set_fixture(fixture::state("both"));
        assert_eq!(button(wired, "Less"), details, "the same row");
        p.window.destroy();
    });
}

#[test]
fn a_forgotten_network_hands_the_keyboard_to_the_next() {
    run("focus after forget", || {
        let service = NetworkService::fixture(fixture::state(""));
        let p = page(&service, Place::Settings);
        let saved = &p.controls.rest.as_ref().expect("the rest").saved;
        let forget = button(saved, "Forget");
        forget.grab_focus();
        service.sent();
        forget.emit_clicked();
        assert!(service.sent().is_empty(), "the first press asks");
        forget.emit_clicked();
        let mut state = service.state();
        let first = state.snap.saved.remove(0);
        assert!(service.sent() == [Command::Forget(first.path)]);
        service.set_fixture(state);
        let focus = gtk4::prelude::RootExt::focus(&p.window).expect("a focus");
        assert!(focus.is_ancestor(saved));
        p.window.destroy();
    });
}

/// Every state, with every fold open: whatever can have the focus has a name.
#[test]
fn every_control_has_a_name_in_every_state() {
    run("names on the network parts", || {
        let service = NetworkService::fixture(fixture::state(""));
        let p = page(&service, Place::Settings);
        for name in [
            "",
            "both",
            "company",
            "connecting",
            "portal",
            "airplane",
            "blocked",
            "no-wifi",
            "service-down",
            "no-service",
            "vpn-file",
            "vpn-file-refused",
            "vpn-no-plugin",
        ] {
            service.set_fixture(fixture::state(name));
            settle(50);
            let faults = a11y::nameless(&p.window);
            assert!(faults.is_empty(), "{name:?}: {faults:?}");
        }
        p.window.destroy();
    });
}

/// The settings are built again on every open, on the one service.
#[test]
fn both_pages_are_freed() {
    run("network pages freed", || {
        let service = NetworkService::fixture(fixture::state("both"));
        for place in [Place::Launcher, Place::Settings] {
            let Page {
                window,
                root,
                controls,
            } = page(&service, place);
            drop(controls);
            window.destroy();
            drop(window);
            settle(50);
            assert_freed("a network page", root);
        }
        let section = NetworkSection::new(service.clone());
        section.set_on_settings(|| {});
        section.connect_tile_status(|_, _| {});
        let root = section.widget().clone();
        drop(section);
        assert_freed("the launcher's page", root);
        assert!(service.changes().is_empty());
    });
}
