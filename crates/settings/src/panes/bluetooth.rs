//! The Bluetooth page: the launcher's Bluetooth controls, each part as a
//! group.
//!
//! The controls are `posture_widgets::bluetooth::BluetoothControls`, a second
//! time. BlueZ keeps everything set here, so the page has no Reset: nothing of
//! it is in the settings file.

use std::rc::Rc;

use posture_devices::bluetooth::BluetoothService;
use posture_settings_kit::form;
use posture_settings_kit::search::{Entry, row};
use posture_widgets::Place;
use posture_widgets::bluetooth::BluetoothControls;

use gtk4::prelude::*;

use super::{View, frame};

pub struct BluetoothPane {
    root: gtk4::Box,
    controls: Option<BluetoothControls>,
}

impl BluetoothPane {
    pub fn new(service: Option<Rc<BluetoothService>>) -> Self {
        let root = form::pane();
        let controls = service.map(|s| BluetoothControls::new(s, Place::Settings));
        if let Some(c) = &controls {
            root.append(&frame("Bluetooth", "", &c.power));
            root.append(&frame(
                "My devices",
                "What this computer knows already.",
                &c.mine,
            ));
            root.append(&frame(
                "Nearby",
                "Put the new device in pairing mode. Posture looks while this page is open.",
                &c.nearby,
            ));
        }
        BluetoothPane { root, controls }
    }
}

impl View for BluetoothPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn refresh(&self) {
        if let Some(controls) = &self.controls {
            controls.refresh();
        }
    }
}

pub const SEARCH: &[Entry] = &[
    row(
        "Bluetooth",
        "",
        "Turn Bluetooth on or off",
        &[
            "bluetooth",
            "bluetooth not working",
            "bluetooth off",
            "adapter",
        ],
    ),
    row(
        "My devices",
        "",
        "Connect, rename or forget a device you have paired",
        &[
            "bluetooth devices",
            "connect",
            "disconnect",
            "forget device",
            "rename device",
            "trust",
            "headphones",
            "battery of headphones",
        ],
    ),
    row(
        "Nearby",
        "",
        "Pair a new device",
        &[
            "pair",
            "pairing",
            "new device",
            "add device",
            "headphones",
            "earbuds",
            "headset",
            "phone",
            "wireless mouse",
            "wireless keyboard",
        ],
    ),
];
