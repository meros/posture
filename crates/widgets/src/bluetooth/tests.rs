use super::*;

#[test]
fn the_tile_says_what_is_connected() {
    assert_eq!(bt_tile_status(true, true, &["WH-1000XM6"]), "WH-1000XM6");
    assert_eq!(bt_tile_status(true, true, &["A", "B"]), "2 devices");
    assert_eq!(bt_tile_status(true, true, &[]), "On");
    assert_eq!(bt_tile_status(true, false, &[]), "Off");
    assert_eq!(bt_tile_status(false, false, &[]), "");
}
use posture_devices::bluetooth::blocking::Snapshot;

fn dev(mac: &str, name: &str, connected: bool, paired: bool, rssi: Option<i16>) -> Device {
    Device {
        path: format!("/org/bluez/hci0/dev_{}", mac.replace(':', "_")),
        mac: mac.into(),
        name: name.into(),
        icon_hint: None,
        connected,
        paired,
        trusted: paired,
        battery: None,
        rssi,
        named: true,
    }
}

/// The list rebuilds every row of a group whose members or order
/// changed, which during a scan is every few seconds: a row it lets go
/// of must be freed. Its fold and Rename once held themselves through
/// their own handlers, and the panel grew by hundreds of MB an hour.
#[test]
fn a_dropped_device_row_is_freed() {
    posture_ui::gtk_test::run("device row freed", || {
        let service = BluetoothService::fixture(BtState::default());
        let row = DeviceRow::new(
            &service,
            &dev("00:00:00:00:00:02", "Headphones", false, true, None),
            Place::Settings,
        );
        let watched: Vec<(&str, gtk4::glib::WeakRef<gtk4::Widget>)> = vec![
            (
                "root",
                row.root.clone().upcast::<gtk4::Widget>().downgrade(),
            ),
            (
                "title",
                row.row.title.clone().upcast::<gtk4::Widget>().downgrade(),
            ),
            (
                "more",
                row.more.clone().upcast::<gtk4::Widget>().downgrade(),
            ),
            (
                "rename item",
                row.rename_item.clone().upcast::<gtk4::Widget>().downgrade(),
            ),
            (
                "forget item",
                row.forget_item.clone().upcast::<gtk4::Widget>().downgrade(),
            ),
            (
                "primary",
                row.primary.clone().upcast::<gtk4::Widget>().downgrade(),
            ),
        ];
        drop(row);
        for (what, weak) in watched {
            assert!(
                weak.upgrade().is_none(),
                "the row's {what} outlived the row"
            );
        }
    });
}

/// A scan changes the list every few seconds whether or not the page is
/// open; rows are built only once the section is on screen.
#[test]
fn an_unseen_section_builds_its_rows_only_once_shown() {
    posture_ui::gtk_test::run("rows wait for the map", || {
        let state = BtState {
            snapshot: Snapshot {
                available: true,
                powered: true,
                discovering: false,
                devices: vec![
                    dev("00:00:00:00:00:01", "Keyboard", true, true, None),
                    dev("00:00:00:00:00:02", "Phone", false, false, Some(-40)),
                ],
                adapter: None,
            },
            ..Default::default()
        };
        let section = BluetoothSection::new(BluetoothService::fixture(state));
        assert!(
            section.controls.parts.rows.borrow().is_empty(),
            "rows built while unmapped"
        );
        assert_eq!(
            section.section.summary.label(),
            "Keyboard",
            "the summary still follows"
        );
        section.expand_for_page();
        let window = gtk4::Window::new();
        window.set_child(Some(section.widget()));
        window.present();
        posture_ui::gtk_test::wait_until("the page is on screen", || {
            section.controls.power.is_mapped()
        });
        assert_eq!(
            section.controls.parts.rows.borrow().len(),
            2,
            "rows drawn on map"
        );
        window.destroy();
    });
}

#[test]
fn devices_fall_into_connected_mine_and_nearby() {
    let mut anonymous = dev(
        "00:00:00:00:00:06",
        "00:00:00:00:00:06",
        false,
        false,
        Some(-30),
    );
    anonymous.named = false;
    let state = BtState {
        snapshot: Snapshot {
            available: true,
            powered: true,
            devices: vec![
                dev("00:00:00:00:00:01", "Keyboard", true, true, None),
                dev("00:00:00:00:00:02", "Headphones", false, true, None),
                // Unpaired and not seen by this scan: not listed.
                dev("00:00:00:00:00:03", "Stale", false, false, None),
                dev("00:00:00:00:00:04", "Far", false, false, Some(-90)),
                dev("00:00:00:00:00:05", "Near", false, false, Some(-40)),
                anonymous,
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    let names: Vec<(Group, &str)> = grouped(&state)
        .into_iter()
        .map(|(g, d)| (g, d.name.as_str()))
        .collect();
    assert_eq!(
        names,
        vec![
            (Group::Connected, "Keyboard"),
            (Group::Mine, "Headphones"),
            (Group::Nearby, "Near"),
            (Group::Nearby, "Far"),
        ]
    );
}

#[test]
fn a_row_says_what_its_device_is_doing() {
    let mut d = dev("00:00:00:00:00:01", "Buds", true, true, None);
    d.battery = Some(72);
    assert!(subtitle(&d, Group::Connected, None).0.ends_with("72 %"));
    let (text, tone) = subtitle(&d, Group::Mine, Some(&Op::Failed("Not responding.".into())));
    assert_eq!((text.as_str(), tone), ("Not responding.", ui::Tone::Danger));
    assert_eq!(
        subtitle(&d, Group::Nearby, Some(&Op::Confirm("123 456".into()))).0,
        "Does Buds show 123 456?"
    );
}

#[test]
fn device_hints_pick_their_glyph() {
    assert_eq!(device_icon(Some("audio-headset")), icons::HEADSET);
    assert_eq!(device_icon(Some("audio-headphones")), icons::HEADPHONES);
    assert_eq!(device_icon(Some("input-keyboard")), icons::KEYBOARD);
    assert_eq!(device_icon(None), icons::BLUETOOTH);
}

fn shown(name: &str) -> BtState {
    posture_devices::bluetooth::made_up(name).expect("a made-up state")
}

/// The words and the button of every state without a switch, on a computer
/// with NixOS and on another.
#[test]
fn each_state_without_bluetooth_says_what_to_do() {
    let said = |name: &str, nixos| {
        trouble(&shown(name), nixos).map(|t| {
            let button = match t.way_out {
                None => "",
                Some(WayOut::Nix(_)) => "Copy as Nix",
                Some(WayOut::Send(label, _)) => label,
            };
            (t.title, button)
        })
    };
    for (name, title, button) in [
        ("no-adapter", "No Bluetooth adapter found", ""),
        (
            "no-service",
            "Bluetooth is not turned on in this system",
            "Copy as Nix",
        ),
        (
            "stopped",
            "The Bluetooth service is not answering",
            "Try again",
        ),
        (
            "switch",
            "A switch on this computer turns Bluetooth off",
            "",
        ),
        ("held-off", "Bluetooth is off", "Turn on"),
    ] {
        assert_eq!(said(name, true), Some((title, button)), "{name}");
    }
    let elsewhere = said("no-service", false).expect("a reason");
    assert_eq!(elsewhere.1, "", "no NixOS, nothing to copy");
    for fine in ["devices", "off", "airplane"] {
        assert_eq!(said(fine, true), None, "{fine}");
    }
    // Before the first answer there is nothing to say.
    assert_eq!(trouble(&BtState::default(), true), None);
}

fn press(button: &gtk4::Button) {
    assert!(button.get_visible(), "{:?} is hidden", button.label());
    button.emit_clicked();
}

#[test]
fn a_trouble_has_its_way_out_and_goes_with_it() {
    posture_ui::gtk_test::run("bluetooth troubles", || {
        let service = BluetoothService::fixture(shown("stopped"));
        let c = BluetoothControls::new(service.clone(), Place::Settings);
        let parts = &c.parts;
        assert!(!parts.switch_row.get_visible() && !c.mine.get_visible());
        press(&parts.trouble.act);
        assert_eq!(service.sent(), [Command::TryAgain]);

        service.set_fixture(shown("held-off"));
        press(&parts.trouble.act);
        assert_eq!(service.sent(), [Command::Power(true)]);

        service.set_fixture(shown("switch"));
        assert!(parts.trouble.root.get_visible() && !parts.trouble.act.get_visible());
        assert!(!parts.switch_row.get_visible());

        // The switch works in airplane mode too.
        service.set_fixture(shown("airplane"));
        assert!(!parts.trouble.root.get_visible() && parts.switch_row.get_visible());
        press(&parts.leave_airplane);
        parts.switch.set_active(true);
        assert_eq!(
            service.sent(),
            [Command::LeaveAirplane, Command::Power(true)]
        );

        service.set_fixture(shown("off"));
        assert!(!parts.leave_airplane.get_visible() && !c.nearby.get_visible());
        service.set_fixture(shown("devices"));
        assert!(c.mine.get_visible() && c.nearby.get_visible());
        assert!(service.sent().is_empty(), "drawing is no press");
    });
}

fn window_of(c: &BluetoothControls) -> gtk4::Window {
    let all = ui::vbox(0);
    for part in [&c.power, &c.mine, &c.nearby] {
        all.append(part);
    }
    let window = gtk4::Window::builder().child(&all).build();
    window.present();
    posture_ui::gtk_test::wait_until("the page is on screen", || c.nearby.is_mapped());
    window
}

/// Settings open from the launcher's page at the moment that page goes. The
/// search goes on through that, and ends once the settings are closed.
#[test]
fn a_search_goes_on_from_the_launcher_to_the_settings_and_ends_with_them() {
    posture_ui::gtk_test::run("bluetooth search", || {
        let service = BluetoothService::fixture(shown("devices"));
        let launcher = BluetoothControls::new(service.clone(), Place::Launcher);
        let first = window_of(&launcher);
        assert_eq!(service.sent(), [Command::Discover(true)]);

        first.set_visible(false);
        let settings = BluetoothControls::new(service.clone(), Place::Settings);
        let second = window_of(&settings);
        posture_ui::gtk_test::settle(2_300);
        assert_eq!(service.sent(), [], "nobody stopped it");

        second.destroy();
        drop(settings);
        let mut sent = Vec::new();
        posture_ui::gtk_test::wait_until("the search ends", || {
            sent.extend(service.sent());
            !sent.is_empty()
        });
        assert_eq!(sent, [Command::Discover(false)]);
        first.destroy();
    });
}

/// "More": renames, forgets, and says whether the device may connect by
/// itself.
#[test]
fn a_device_in_the_settings_can_be_told_not_to_connect_by_itself() {
    posture_ui::gtk_test::run("bluetooth trust", || {
        let mut state = shown("devices");
        let service = BluetoothService::fixture(state.clone());
        let c = BluetoothControls::new(service.clone(), Place::Settings);
        let window = window_of(&c);
        service.sent();
        let mac = state.snapshot.devices[0].mac.clone();
        let trust = {
            let rows = c.parts.rows.borrow();
            rows[&mac].trust.clone().expect("in the settings")
        };
        assert!(trust.has_css_class("selected"));
        press(&trust);
        let trust_to = |on| Command::Trust {
            mac: mac.clone(),
            on,
        };
        assert_eq!(service.sent(), [trust_to(false)]);
        state.snapshot.devices[0].trusted = false;
        service.set_fixture(state);
        assert!(!trust.has_css_class("selected"));
        press(&trust);
        assert_eq!(service.sent(), [trust_to(true)]);
        window.destroy();
    });
}

/// The button pressed goes while the device connects: the keyboard stays on
/// the row, also when the device moves to another list.
#[test]
fn the_keyboard_stays_with_the_device() {
    posture_ui::gtk_test::run("bluetooth focus", || {
        let mut state = shown("devices");
        state.ops.clear();
        let service = BluetoothService::fixture(state.clone());
        let c = BluetoothControls::new(service.clone(), Place::Settings);
        let window = window_of(&c);
        let phone = state.snapshot.devices[4].mac.clone();
        c.parts.rows.borrow()[&phone].primary.grab_focus();
        assert_eq!(c.parts.focused_row().as_ref(), Some(&phone));
        state.snapshot.devices[4].paired = true;
        state.snapshot.devices[4].connected = true;
        state.ops.insert(phone.clone(), Op::Connecting);
        service.set_fixture(state);
        assert_eq!(c.parts.focused_row(), Some(phone));
        window.destroy();
    });
}

#[test]
fn the_controls_are_freed_without_being_cut() {
    posture_ui::gtk_test::run("bluetooth controls freed", || {
        let service = BluetoothService::fixture(shown("devices"));
        for place in [Place::Launcher, Place::Settings] {
            let before = service.changes().len();
            let frame = {
                let c = BluetoothControls::new(service.clone(), place);
                let frame = ui::vbox(0);
                for part in [&c.power, &c.mine, &c.nearby] {
                    frame.append(part);
                }
                frame
            };
            posture_ui::gtk_test::assert_freed("bluetooth controls", frame);
            assert_eq!(service.changes().len(), before);
        }
    });
}
