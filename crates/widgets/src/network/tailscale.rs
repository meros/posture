//! Tailscale beside the VPNs. Hidden on a machine without its command.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{DropDown, Switch};

use posture_devices::network::service::{Command, NetworkService};
use posture_devices::network::tailscale::Status;
use posture_ui::ui;

use crate::Place;

/// Tailscale: up or down, where it is, and which exit node carries the
/// traffic.
pub struct Tailscale {
    pub root: gtk4::Box,
    row: ui::Row,
    switch: Switch,
    exit: DropDown,
    /// The exit node each dropdown entry stands for; `None` is "none".
    exit_ips: Rc<RefCell<Vec<Option<String>>>>,
    syncing: Rc<Cell<bool>>,
    place: Place,
}

impl Tailscale {
    pub fn new(service: &Rc<NetworkService>, place: Place) -> Tailscale {
        let root = match place {
            Place::Launcher => ui::group(0),
            Place::Settings => ui::vbox(0),
        };
        root.set_visible(false);
        let (row, switch) = ui::switch_row("Tailscale", "");
        row.icon.set_label("󰖂");
        row.icon.set_visible(true);
        ui::glyph::adopt(&row.icon, ui::Text::Title, ui::Tone::Fg);
        root.append(&row.root);

        let exit_row = ui::row("", "Exit node", "Send all traffic through a device");
        let exit = ui::dropdown(&["None"]);
        ui::a11y::label(&exit, &exit_row.title);
        ui::a11y::describe(&exit, &exit_row.subtitle);
        exit_row.end.append(&exit);
        root.append(&exit_row.root);

        let this = Tailscale {
            root,
            row,
            switch,
            exit,
            exit_ips: Rc::default(),
            syncing: Rc::default(),
            place,
        };
        {
            let (syncing, service) = (this.syncing.clone(), service.clone());
            this.switch.connect_state_set(move |_, on| {
                if !syncing.get() {
                    service.send(Command::Tailscale(on));
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        {
            let (syncing, service) = (this.syncing.clone(), service.clone());
            let ips_c = this.exit_ips.clone();
            this.exit.connect_selected_notify(move |d| {
                if syncing.get() {
                    return;
                }
                let ip = ips_c.borrow().get(d.selected() as usize).cloned();
                if let Some(ip) = ip {
                    service.send(Command::ExitNode(ip));
                }
            });
        }
        this
    }

    pub fn update(&self, status: Option<&Status>) {
        let Some(s) = status else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_visible(true);
        self.syncing.set(true);
        let up = s.running();
        self.switch.set_active(up);
        self.switch.set_state(up);
        ui::set_selected(&self.row.root, up && self.place == Place::Launcher);
        let sub = if up {
            let mut parts = Vec::new();
            if let Some(t) = &s.tailnet {
                parts.push(t.clone());
            }
            if let Some(ip) = &s.self_ip {
                parts.push(ip.clone());
            }
            parts.push(format!("{} of {} online", s.peers_online, s.peers_total));
            parts.join(" · ")
        } else if s.state == "NeedsLogin" {
            "Needs you to log in (tailscale up)".to_string()
        } else {
            s.state.clone()
        };
        self.row.subtitle.set_label(&sub);
        self.row.subtitle.set_visible(true);

        let mut labels = vec!["None".to_string()];
        let mut ips = vec![None];
        for p in &s.exit_options {
            labels.push(if p.online {
                p.name.clone()
            } else {
                format!("{} (offline)", p.name)
            });
            ips.push(Some(p.ip.clone()));
        }
        let current = s
            .exit_node
            .as_ref()
            .and_then(|n| s.exit_options.iter().position(|p| p.name == *n))
            .map_or(0, |i| i + 1);
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.exit.set_model(Some(&gtk4::StringList::new(&refs)));
        self.exit.set_selected(current as u32);
        self.exit.set_sensitive(up && !s.exit_options.is_empty());
        *self.exit_ips.borrow_mut() = ips;
        self.syncing.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tailscale_group_is_freed() {
        posture_ui::gtk_test::run("tailscale group freed", || {
            let t = Tailscale::new(
                &NetworkService::fixture(Default::default()),
                Place::Launcher,
            );
            t.update(Some(&Status {
                state: "Running".into(),
                tailnet: Some("tail".into()),
                self_ip: Some("100.64.0.1".into()),
                self_name: None,
                exit_node: None,
                exit_options: vec![],
                peers_online: 1,
                peers_total: 2,
            }));
            let root = t.root.clone();
            drop(t);
            posture_ui::gtk_test::assert_freed("tailscale group", root);
        });
    }
}
