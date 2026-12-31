//! The VPNs: one switch row each, first-class rather than behind
//! "Advanced". After Wi-Fi itself, a VPN is the network setting that
//! changes most often in a day.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{ListBox, ListBoxRow, Switch};

use posture_devices::network::service::{Command, NetworkService};
use posture_devices::network::{ICON_VPN, VpnConnection};
use posture_ui::ui;

use super::set_signal_glyph;
use crate::Place;

pub struct VpnList {
    pub list: ListBox,
    rows: RefCell<Vec<(String, ui::Row, Switch)>>,
    /// Set while the switches are moved to match the snapshot, so the
    /// handlers know it was not a hand.
    syncing: Rc<Cell<bool>>,
    service: Rc<NetworkService>,
    place: Place,
}

impl VpnList {
    pub fn new(service: &Rc<NetworkService>, place: Place) -> VpnList {
        VpnList {
            list: ui::list("VPN"),
            rows: RefCell::default(),
            syncing: Rc::default(),
            service: service.clone(),
            place,
        }
    }

    /// `errors` has why one did not come up, by its name.
    pub fn update(&self, vpns: &[VpnConnection], errors: &BTreeMap<String, String>) {
        let same = {
            let rows = self.rows.borrow();
            rows.len() == vpns.len() && rows.iter().zip(vpns).all(|((n, ..), v)| *n == v.name)
        };
        if !same {
            ui::clear_children(&self.list);
            let mut rows = self.rows.borrow_mut();
            rows.clear();
            for v in vpns {
                let (r, sw) = ui::switch_row(&v.name, &v.vpn_type);
                set_signal_glyph(&r.icon, ICON_VPN, ui::Tone::Fg);
                r.icon.set_visible(true);
                {
                    let (name, syncing, service) =
                        (v.name.clone(), self.syncing.clone(), self.service.clone());
                    sw.connect_state_set(move |_, on| {
                        if !syncing.get() {
                            service.send(Command::Vpn {
                                name: name.clone(),
                                on,
                            });
                        }
                        gtk4::glib::Propagation::Proceed
                    });
                }
                self.list
                    .append(&ListBoxRow::builder().child(&r.root).build());
                rows.push((v.name.clone(), r, sw));
            }
        }
        self.syncing.set(true);
        for ((_, r, sw), v) in self.rows.borrow().iter().zip(vpns) {
            sw.set_active(v.active);
            sw.set_state(v.active);
            ui::set_selected(&r.root, v.active && self.place == Place::Launcher);
            match errors.get(&v.name) {
                Some(msg) => {
                    r.subtitle.set_label(msg);
                    ui::set_tone(&r.subtitle, ui::Tone::Danger);
                }
                None => {
                    let text = if v.active {
                        format!("{} · Connected", v.vpn_type)
                    } else {
                        v.vpn_type.clone()
                    };
                    r.subtitle.set_label(&text);
                    ui::set_tone(&r.subtitle, ui::Tone::Muted);
                }
            }
            r.subtitle.set_visible(true);
        }
        self.syncing.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vpn(name: &str) -> VpnConnection {
        VpnConnection {
            name: name.into(),
            active: false,
            vpn_type: "wireguard".into(),
        }
    }

    /// The rows are rebuilt when the set of VPNs changes: the ones let go
    /// of, and the list itself, must be freed.
    #[test]
    fn vpn_rows_the_list_drops_are_freed() {
        posture_ui::gtk_test::run("vpn rows freed", || {
            let vpns = VpnList::new(
                &NetworkService::fixture(Default::default()),
                Place::Launcher,
            );
            vpns.update(&[vpn("work"), vpn("home")], &BTreeMap::new());
            let first = posture_ui::gtk_test::watch(&vpns.list.first_child().expect("a row"));
            vpns.update(&[vpn("home"), vpn("lab")], &BTreeMap::new());
            first.assert_gone("the rows the update let go of");
            let list = vpns.list.clone();
            drop(vpns);
            posture_ui::gtk_test::assert_freed("vpn list", list);
        });
    }
}
