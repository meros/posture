//! The VPNs: one switch row each, first-class rather than behind
//! "Advanced". After Wi-Fi itself, a VPN is the network setting that
//! changes most often in a day.
//!
//! In the settings each has its details too, with Remove. A row is kept for as
//! long as its VPN is saved, so that folded-out details stay open.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, Label, ListBox, ListBoxRow, Switch};

use posture_devices::network::service::{Command, NetworkService};
use posture_devices::network::{ICON_VPN, VpnConnection};
use posture_ui::ui;

use super::details::ConnectionDetails;
use super::set_signal_glyph;
use crate::Place;

pub struct VpnList {
    pub list: ListBox,
    rows: RefCell<Vec<VpnRow>>,
    service: Rc<NetworkService>,
    place: Place,
    nixos: bool,
}

struct VpnRow {
    /// The path of its connection. Two may have one name.
    path: String,
    list_row: ListBoxRow,
    row: ui::Row,
    switch: Switch,
    more: Option<More>,
    /// Set while the switch is moved to match the state, so its handler knows
    /// it was not a hand.
    syncing: Rc<Cell<bool>>,
}

/// What only the settings have.
struct More {
    details: ConnectionDetails,
    remove: Button,
    declared: Label,
}

/// The connection's path.
fn path(v: &VpnConnection) -> &str {
    let connection = v.details.connection.as_ref();
    connection.map_or("", |c| c.path.as_str())
}

/// The line under its name.
fn words(v: &VpnConnection) -> String {
    if v.active {
        format!("{} · Connected", v.vpn_type)
    } else if v.coming {
        format!("{} · Connecting…", v.vpn_type)
    } else {
        v.vpn_type.clone()
    }
}

impl VpnList {
    pub fn new(service: &Rc<NetworkService>, place: Place) -> VpnList {
        VpnList {
            list: ui::list("VPN"),
            rows: RefCell::default(),
            service: service.clone(),
            place,
            nixos: posture_host::Host::here().nixos,
        }
    }

    /// `errors` has why one did not come up, by its path. `true` when the row
    /// with the keyboard's focus went and no other could take it.
    pub fn update(&self, vpns: &[VpnConnection], errors: &BTreeMap<String, String>) -> bool {
        let focused = self.focused();
        let mut rows = self.rows.borrow_mut();
        let mut kept: Vec<VpnRow> = Vec::with_capacity(vpns.len());
        let mut lost = None;
        for v in vpns {
            kept.push(match rows.iter().position(|r| r.path == path(v)) {
                Some(at) => rows.remove(at),
                None => self.row(path(v)),
            });
        }
        for gone in rows.drain(..) {
            if focused.as_ref().is_some_and(|(_, f)| *f == gone.path) {
                lost = focused.as_ref().map(|(at, _)| *at);
            }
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
        for (row, v) in kept.iter().zip(vpns) {
            row.update(v, errors.get(path(v)), self);
        }
        // The one removed had the keyboard: the next one has it now.
        let next = lost.and_then(|at| kept.get(at).or(kept.last()));
        let next = next.map(|row| row.switch.clone());
        *rows = kept;
        drop(rows);
        match (lost, next) {
            (None, _) => false,
            (Some(_), Some(switch)) => !switch.grab_focus(),
            (Some(_), None) => true,
        }
    }

    /// The row with the keyboard's focus: where it is, and its path.
    fn focused(&self) -> Option<(usize, String)> {
        let focus = self.list.root()?.focus()?;
        let rows = self.rows.borrow();
        let at = rows.iter().position(|r| focus.is_ancestor(&r.list_row))?;
        Some((at, rows[at].path.clone()))
    }

    fn row(&self, path: &str) -> VpnRow {
        let body = ui::vbox(0);
        let row = ui::row(ICON_VPN, "", "");
        set_signal_glyph(&row.icon, ICON_VPN, ui::Tone::Fg);
        body.append(&row.root);
        let switch = ui::switch();
        ui::a11y::label(&switch, &row.title);
        ui::a11y::describe(&switch, &row.subtitle);
        let syncing: Rc<Cell<bool>> = Rc::default();
        {
            let (path, syncing, service) =
                (path.to_string(), syncing.clone(), self.service.clone());
            switch.connect_state_set(move |_, on| {
                if !syncing.get() {
                    service.send(Command::Vpn {
                        connection: path.clone(),
                        on,
                    });
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        let more = (self.place == Place::Settings).then(|| {
            let details = ConnectionDetails::new(&self.service, &row.title);
            body.append(&details.tray);
            let remove =
                ui::button_with(ui::Face::Label("Remove"), ui::Kind::Flat, ui::Size::Small);
            ui::a11y::describe(&remove, &row.title);
            {
                let (path, service) = (path.to_string(), self.service.clone());
                ui::arm(&remove, "Remove it?", move |_| {
                    service.send(Command::RemoveVpn(path.clone()));
                });
            }
            let declared = ui::text(
                "Set in your NixOS configuration",
                ui::Text::Label,
                ui::Tone::Muted,
            );
            declared.add_css_class("device-note");
            details.actions.append(&remove);
            details.actions.append(&declared);
            row.end.append(&details.button);
            More {
                details,
                remove,
                declared,
            }
        });
        row.end.append(&switch);
        VpnRow {
            path: path.to_string(),
            list_row: ListBoxRow::builder().child(&body).build(),
            row,
            switch,
            more,
            syncing,
        }
    }
}

impl VpnRow {
    fn update(&self, v: &VpnConnection, error: Option<&String>, of: &VpnList) {
        self.row.title.set_label(&v.name);
        // Off again is how one that is on its way up is stopped.
        let on = v.active || v.coming;
        self.syncing.set(true);
        self.switch.set_active(on);
        self.switch.set_state(on);
        self.syncing.set(false);
        ui::set_selected(&self.row.root, v.active && of.place == Place::Launcher);
        let error = error.filter(|_| !on);
        let tone = match error {
            Some(_) => ui::Tone::Danger,
            None => ui::Tone::Muted,
        };
        self.row
            .subtitle
            .set_label(&error.cloned().unwrap_or_else(|| words(v)));
        ui::set_tone(&self.row.subtitle, tone);
        self.row.subtitle.set_visible(true);
        if let Some(more) = &self.more {
            let declared = v.temporary && of.nixos;
            more.details.update(&v.details, &v.details.device);
            if declared {
                more.details.only_read();
            }
            more.remove.set_visible(!declared);
            more.declared.set_visible(declared);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_devices::network::fixture;
    use posture_ui::ui::a11y;

    fn vpns() -> Vec<VpnConnection> {
        fixture::snapshot("").vpns
    }

    fn named(root: &impl IsA<gtk4::Widget>, label: &str) -> Vec<Button> {
        a11y::controls(root)
            .iter()
            .filter_map(|w| w.downcast_ref::<Button>().cloned())
            .filter(|b| b.label().as_deref() == Some(label) && b.is_visible())
            .collect()
    }

    /// A row that a removed VPN leaves, and the list itself, must be freed.
    #[test]
    fn vpn_rows_the_list_drops_are_freed() {
        posture_ui::gtk_test::run("vpn rows freed", || {
            for place in [Place::Launcher, Place::Settings] {
                let list = VpnList::new(&NetworkService::fixture(Default::default()), place);
                let all = vpns();
                list.update(&all, &BTreeMap::new());
                let first = list.list.row_at_index(0).expect("a row");
                let second = list.list.row_at_index(1).expect("a row");
                let gone = posture_ui::gtk_test::watch(&first);
                drop(first);
                list.update(&all[1..], &BTreeMap::new());
                assert_eq!(list.list.row_at_index(0), Some(second), "the same row");
                gone.assert_gone("the row of the VPN that went");
                let root = list.list.clone();
                drop(list);
                posture_ui::gtk_test::assert_freed("vpn list", root);
            }
        });
    }

    #[test]
    fn two_of_one_name_are_two_and_each_says_its_own_trouble() {
        posture_ui::gtk_test::run("vpns of one name", || {
            let service = NetworkService::fixture(Default::default());
            let list = VpnList::new(&service, Place::Settings);
            let mut all = vpns();
            all[1].name = all[0].name.clone();
            all[1].active = false;
            let second = path(&all[1]).to_string();
            let why = "The server did not answer".to_string();
            let errors = BTreeMap::from([(second.clone(), why.clone())]);
            list.update(&all, &errors);
            let subtitle = |at: usize| list.rows.borrow()[at].row.subtitle.label();
            assert_eq!(subtitle(0), "WireGuard");
            assert_eq!(subtitle(1), why.as_str());
            assert!(service.sent().is_empty(), "nobody moved a switch");
            let switch = list.rows.borrow()[1].switch.clone();
            switch.set_active(true);
            let asked = Command::Vpn {
                connection: second.clone(),
                on: true,
            };
            assert!(service.sent() == [asked]);
            // Another try: what the last one said is old.
            all[1].coming = true;
            list.update(&all, &errors);
            assert_eq!(subtitle(1), "WireGuard · Connecting…");
        });
    }

    #[test]
    fn remove_asks_once_and_the_system_keeps_what_it_declares() {
        posture_ui::gtk_test::run("removing a vpn", || {
            let service = NetworkService::fixture(Default::default());
            let mut list = VpnList::new(&service, Place::Settings);
            list.nixos = true;
            let mut all = vpns();
            all[1].temporary = true;
            list.update(&all, &BTreeMap::new());
            let rows = list.rows.borrow();
            let more = |at: usize| rows[at].more.as_ref().expect("details");
            for at in [0, 1] {
                more(at).details.tray.set_reveal_child(true);
            }
            assert!(more(0).remove.is_visible() && !more(0).declared.is_visible());
            assert!(!more(1).remove.is_visible() && more(1).declared.is_visible());
            assert_eq!(named(&list.list, "Remove").len(), 1);
            more(0).remove.emit_clicked();
            assert!(service.sent().is_empty(), "the first press asks");
            more(0).remove.emit_clicked();
            assert!(service.sent() == [Command::RemoveVpn(path(&all[0]).into())]);
            drop(rows);
            // Elsewhere a program put it there, which may be removed.
            list.nixos = false;
            list.update(&all, &BTreeMap::new());
            assert_eq!(named(&list.list, "Remove").len(), 2);
        });
    }

    #[test]
    fn the_launcher_has_only_the_switch() {
        posture_ui::gtk_test::run("vpns in the launcher", || {
            let service = NetworkService::fixture(Default::default());
            let list = VpnList::new(&service, Place::Launcher);
            list.update(&vpns(), &BTreeMap::new());
            assert!(named(&list.list, "Details").is_empty());
            assert!(named(&list.list, "Remove").is_empty());
        });
    }
}
