//! Every page of the panel, with a name on whatever can have the focus.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_notifyd::store::NotificationStore;
use posture_panel::{HelmServices, Panel};
use posture_ui::gtk_test::{run, settle, settle_work};
use posture_ui::ui::a11y;

use crate::preview::fixtures;

/// A page's rows are there only with something to list, so sound, Bluetooth,
/// the network and the notifications are made up.
#[test]
fn everything_on_the_panels_pages_has_a_name() {
    run("names on the panel's pages", || {
        // SAFETY: as in `gtk_test::run`: Rust's own readers take std's lock.
        unsafe {
            std::env::set_var("PSTR_SESSION", "/nonexistent");
            std::env::set_var("POSTURE_NET_FIXTURE", "connected");
        }
        posture_settings::install_search();
        let app = gtk4::Application::builder()
            .application_id("dev.posture.test.names")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let _ = app.register(gio::Cancellable::NONE);
        let services = HelmServices {
            audio: posture_audio::AudioService::fixture(posture_audio::made_up()),
            bluetooth: posture_devices::bluetooth::BluetoothService::fixture(fixtures::bluetooth()),
            mpris: posture_system::mpris::MprisService::fixture(None),
            modules: posture_modules::Modules::start(&[]),
        };
        let store = Rc::new(RefCell::new(NotificationStore::new()));
        let (_, pending) = store
            .borrow_mut()
            .add(crate::autostart::question(&["One", "Two"], true));
        pending.fire();
        let panel = Panel::new(
            crate::panel_surface(&app),
            store,
            &services,
            Rc::new(|_| {}),
        );
        panel.toggle();
        settle(200);

        let mut faults = std::collections::BTreeSet::new();
        let mut met = 0;
        // A page for each prefix, and what a search, a sum, a command and the
        // look of a setting show.
        for page in [
            ":", ":wifi", ":bt", ":disp", ":vol", ":clip", ":notif", ":power", ":media", "lock",
            "=2*21", ">ls", "dark", "blur",
        ] {
            panel.open_page(page);
            settle_work(400);
            settle(250);
            met = met.max(a11y::controls(panel.window()).len());
            for fault in a11y::nameless(panel.window()) {
                faults.insert(fault);
            }
        }
        // Closed first, as in use: a page puts down what it held.
        panel.toggle();
        settle(300);
        assert!(met > 40, "only {met} controls were met");
        let faults: Vec<String> = faults.into_iter().collect();
        assert!(faults.is_empty(), "no name:\n{}", faults.join("\n"));
    });
}
