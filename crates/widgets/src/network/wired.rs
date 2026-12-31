//! The wired adapters, and the others that are not Wi-Fi: a row each, with a
//! switch to bring it up or down and what the connection on it is made of.
//!
//! Each row reads as the adapter's name ("Ethernet on Lenovo dock",
//! `posture_devices::network::naming`, or the one the person gave it), and
//! Rename (`widgets::rename`) stores one under the adapter's MAC address.
//! Block tells NetworkManager to leave an adapter alone until it is unplugged
//! (`posture_devices::network::is_banned`): it stays in the list, with Unblock
//! in the switch's place.
//!
//! A row is kept for as long as its adapter is there: folded-out details stay
//! open when a cable goes in.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, ListBox, ListBoxRow, Switch};

use posture_devices::network::model::{Details, Snapshot, active_subtitle};
use posture_devices::network::service::{Command, NetworkService};
use posture_devices::network::{
    ActiveConnection, ConnectivityState, Link, NetworkInterface, display_name, iface_type_icon,
};
use posture_ui::ui;

use super::details::ConnectionDetails;
use super::set_signal_glyph;

const WIRED: &str = "ethernet";

pub struct Adapters {
    pub root: gtk4::Box,
    list: ListBox,
    wired: bool,
    service: Rc<NetworkService>,
    rows: RefCell<Vec<AdapterRow>>,
}

struct AdapterRow {
    /// What the row was made for: another one is another adapter.
    of: (String, String, Option<String>),
    list_row: ListBoxRow,
    row: ui::Row,
    switch: Switch,
    block: Button,
    unblock: Button,
    details: ConnectionDetails,
    syncing: Rc<Cell<bool>>,
}

impl Adapters {
    /// The wired ones, or all the others.
    pub fn new(service: &Rc<NetworkService>, wired: bool) -> Adapters {
        let root = ui::vbox(0);
        let list = ui::list(if wired {
            "Wired connections"
        } else {
            "Other adapters"
        });
        root.append(&list);
        Adapters {
            root,
            list,
            wired,
            service: service.clone(),
            rows: RefCell::default(),
        }
    }

    pub fn update(&self, s: &Snapshot) {
        let adapters: Vec<&NetworkInterface> = s
            .interfaces
            .iter()
            .filter(|i| (i.iface_type == WIRED) == self.wired)
            .collect();
        self.root.set_visible(!adapters.is_empty());
        let mut rows = self.rows.borrow_mut();
        let mut kept: Vec<AdapterRow> = Vec::with_capacity(adapters.len());
        for a in &adapters {
            let of = (a.device.clone(), a.label.clone(), a.mac.clone());
            kept.push(match rows.iter().position(|r| r.of == of) {
                Some(at) => rows.swap_remove(at),
                None => AdapterRow::new(&self.service, a, of),
            });
        }
        for gone in rows.drain(..) {
            self.list.remove(&gone.list_row);
        }
        for (at, row) in kept.iter().enumerate() {
            if row.list_row.index() != at as i32 {
                if row.list_row.parent().is_some() {
                    self.list.remove(&row.list_row);
                }
                self.list.insert(&row.list_row, at as i32);
            }
        }
        for (row, a) in kept.iter().zip(adapters) {
            let leads =
                matches!(&s.active, ActiveConnection::Ethernet { device } if *device == a.device);
            row.update(
                a,
                if leads {
                    &s.connectivity
                } else {
                    &ConnectivityState::Unknown
                },
            );
        }
        *rows = kept;
    }
}

/// The line under an adapter's name.
fn words(a: &NetworkInterface, connectivity: &ConnectivityState) -> String {
    match a.link {
        _ if a.banned => "Blocked until it is unplugged".into(),
        Link::Up => active_subtitle(connectivity, a.details.as_ref()),
        Link::Coming => "Connecting…".into(),
        Link::NoCable if a.iface_type == WIRED => "No cable".into(),
        Link::NoCable => "Not available".into(),
        Link::Down => "Off".into(),
    }
}

impl AdapterRow {
    fn new(
        service: &Rc<NetworkService>,
        a: &NetworkInterface,
        of: (String, String, Option<String>),
    ) -> AdapterRow {
        let body = ui::vbox(0);
        let row = ui::row(iface_type_icon(&a.iface_type), "", "");
        body.append(&row.root);
        let details = ConnectionDetails::new(service, &row.title);
        body.append(&details.tray);

        let block_button = |label: &str, on: bool| {
            let b = ui::button_with(ui::Face::Label(label), ui::Kind::Flat, ui::Size::Small);
            ui::a11y::describe(&b, &row.title);
            let (service, device) = (service.clone(), a.device.clone());
            b.connect_clicked(move |_| {
                service.send(Command::Block {
                    device: device.clone(),
                    on,
                });
            });
            b
        };
        let unblock = block_button("Unblock", false);
        let block = block_button("Block", true);
        block.set_tooltip_text(Some("Use Wi-Fi instead until this adapter is unplugged"));
        details.actions.prepend(&block);
        if let Some(mac) = &a.mac {
            let title = row.title.downgrade();
            let mac = mac.clone();
            details.actions.prepend(&crate::rename::button(
                &row.title,
                move || {
                    title
                        .upgrade()
                        .map_or_else(String::new, |t| t.label().into())
                },
                &a.label,
                // Kept by Posture and not by NetworkManager.
                move |name| {
                    posture_devices::rename(&posture_devices::DeviceKey::Net(mac.clone()), &name);
                },
            ));
        }

        let switch = ui::switch();
        ui::a11y::label(&switch, &row.title);
        ui::a11y::describe(&switch, &row.subtitle);
        let syncing: Rc<Cell<bool>> = Rc::default();
        {
            let (service, device, syncing) = (service.clone(), a.device.clone(), syncing.clone());
            switch.connect_state_set(move |_, on| {
                if !syncing.get() {
                    service.send(Command::Adapter {
                        device: device.clone(),
                        on,
                    });
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        row.end.append(&unblock);
        row.end.append(&details.button);
        row.end.append(&switch);
        AdapterRow {
            of,
            list_row: ListBoxRow::builder().child(&body).build(),
            row,
            switch,
            block,
            unblock,
            details,
            syncing,
        }
    }

    fn update(&self, a: &NetworkInterface, connectivity: &ConnectivityState) {
        let tone = if a.banned {
            ui::Tone::Warning
        } else {
            ui::Tone::Fg
        };
        set_signal_glyph(&self.row.icon, iface_type_icon(&a.iface_type), tone);
        let name = display_name(&a.label, a.mac.as_deref());
        self.row.title.set_label(&name);
        self.row.subtitle.set_label(&words(a, connectivity));
        self.row.subtitle.set_visible(true);
        self.unblock.set_visible(a.banned);
        self.block.set_visible(!a.banned && a.iface_type == WIRED);
        self.switch.set_visible(!a.banned);
        // Nothing here plugs a cable in.
        self.switch
            .set_sensitive(a.enabled || a.link != Link::NoCable);
        self.syncing.set(true);
        self.switch.set_active(a.enabled);
        self.switch.set_state(a.enabled);
        self.syncing.set(false);

        let adapter = match &a.chipset {
            Some(chipset) => format!("{chipset} · {}", a.device),
            None => a.device.clone(),
        };
        let unplugged = || Details {
            device: a.device.clone(),
            hw_address: a.mac.clone(),
            ..Default::default()
        };
        let details = a.details.clone().unwrap_or_else(unplugged);
        self.details.update(&details, &adapter);
    }
}
