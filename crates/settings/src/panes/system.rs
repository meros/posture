//! The System tab: the machine's facts, read from `/proc`, `/etc` and the
//! filesystems on a worker thread. It reads only while it is on screen: once
//! when it is shown, every [`POLL`] after that, and on Refresh.
//!
//! What a computer adds to itself (an update that waits, a service, a
//! backup) is not here but a module (`posture_modules`).

mod facts;
mod storage;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;

use facts::Facts;
use posture_base_core::fmt;
use posture_base_core::spawn::{Timeout, spawn_work};
use posture_host::Host;
use posture_settings_kit::search::{Entry, row};
use posture_settings_kit::{form, form::section_box};

use super::View;

/// How often the tab re-reads while it is open.
const POLL: Duration = Duration::from_secs(30);

struct Pane {
    root: gtk4::Box,
    nixos: bool,
    host: gtk4::Label,
    version: gtk4::Label,
    shell: gtk4::Label,
    kernel: gtk4::Label,
    uptime: gtk4::Label,
    disk: gtk4::Label,
    /// Hidden on a machine without /nix.
    nix_row: gtk4::Box,
    nix: gtk4::Label,
    memory: gtk4::Label,
    checked: gtk4::Label,
    reading: Cell<bool>,
    poll: Timeout,
}

pub struct SystemPane {
    pane: Rc<Pane>,
}

fn value_row(group: &gtk4::Box, label: &str) -> (gtk4::Box, gtk4::Label) {
    let v = form::words_label();
    v.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    v.set_selectable(true);
    let row = form::kind_row(label, &v);
    group.append(&row);
    (row, v)
}

/// A value with an icon before it, where the icon is installed.
fn icon_row(group: &gtk4::Box, label: &str, icon: &str) -> gtk4::Label {
    let v = form::words_label();
    v.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    v.set_selectable(true);
    let line = posture_ui::ui::hbox(3);
    let installed = gtk4::gdk::Display::default()
        .is_some_and(|d| gtk4::IconTheme::for_display(&d).has_icon(icon));
    if installed {
        let image = gtk4::Image::from_icon_name(icon);
        image.set_pixel_size(24);
        line.append(&image);
    }
    line.append(&v);
    group.append(&form::kind_row(label, &line));
    v
}

impl SystemPane {
    pub fn new() -> Self {
        Self::on(Host::here())
    }

    fn on(host: Host) -> Self {
        let root = form::pane();
        let machine = section_box("This machine", "");
        let system = if host.nixos { "NixOS" } else { "System" };
        let row = |label| value_row(&machine, label).1;
        let (name, version, shell) = (
            row("Host"),
            row(system),
            icon_row(&machine, "Posture", "posture"),
        );
        let (kernel, uptime, disk) = (row("Kernel"), row("Uptime"), row("Disk /"));
        let (nix_row, nix) = value_row(&machine, "Disk /nix");
        let memory = row("Memory");
        let refresh = form::action_button("Refresh", "Read everything again now.");
        let (footer, checked) = form::footer(&[&refresh]);
        root.append(&machine);
        root.append(&storage::group(host));
        root.append(&footer);

        let pane = Rc::new(Pane {
            root,
            nixos: host.nixos,
            host: name,
            version,
            shell,
            kernel,
            uptime,
            disk,
            nix_row,
            nix,
            memory,
            checked,
            reading: Cell::new(false),
            poll: Timeout::new(),
        });
        let p = pane.clone();
        refresh.connect_clicked(move |_| p.read());
        let p = pane.clone();
        pane.root.connect_map(move |_| p.shown());
        let p = pane.clone();
        pane.root.connect_unmap(move |_| p.poll.cancel());
        SystemPane { pane }
    }
}

impl View for SystemPane {
    fn widget(&self) -> &gtk4::Box {
        &self.pane.root
    }

    /// The panel opened. The map handler does the reading, and only when
    /// this tab is the one on screen.
    fn refresh(&self) {
        if self.pane.root.is_mapped() {
            self.pane.read();
        }
    }
}

impl Pane {
    fn shown(self: &Rc<Self>) {
        self.read();
        if !self.poll.is_armed() {
            let p = Rc::downgrade(self);
            self.poll.every(POLL, move || {
                let Some(p) = p.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                p.read();
                glib::ControlFlow::Continue
            });
        }
    }

    /// Everything, on a worker thread. A read already out is not doubled.
    fn read(self: &Rc<Self>) {
        if self.reading.replace(true) {
            return;
        }
        let (p, nixos) = (self.clone(), self.nixos);
        spawn_work(
            move || facts::read(nixos),
            move |facts| {
                p.reading.set(false);
                p.show(facts);
                p.checked.set_text(&format!(
                    "Checked at {} · again every {} s while this tab is open",
                    glib::DateTime::now_local()
                        .and_then(|t| t.format("%H:%M:%S"))
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    POLL.as_secs()
                ));
            },
        );
    }

    fn show(&self, f: Facts) {
        let or_unknown = |v: Option<String>| v.unwrap_or_else(|| "unknown".to_string());
        let space = |mount: &str| {
            let d = f.disks.iter().find(|d| d.mount == mount)?;
            Some(format!(
                "{} free of {}",
                fmt::bytes(d.free),
                fmt::bytes(d.total)
            ))
        };
        self.host.set_text(&f.host);
        self.version.set_text(&or_unknown(f.version.clone()));
        self.shell.set_text(&f.shell);
        self.kernel.set_text(&or_unknown(f.kernel.clone()));
        self.uptime
            .set_text(&or_unknown(f.uptime_s.map(|s| fmt::hm(s, fmt::Hm::Prose))));
        self.disk.set_text(&or_unknown(space("/")));
        self.nix_row.set_visible(space("/nix").is_some());
        self.nix.set_text(&or_unknown(space("/nix")));
        self.memory
            .set_text(&or_unknown(f.memory.map(|(avail, total)| {
                format!("{} available of {}", fmt::bytes(avail), fmt::bytes(total))
            })));
    }
}

// What the launcher's settings search finds (`settings::search`).
pub const SEARCH: &[Entry] = &[
    row(
        "This machine",
        "",
        "Host, version, kernel, uptime, disk and memory",
        &[
            "about",
            "system info",
            "version",
            "kernel",
            "uptime",
            "memory",
            "ram",
        ],
    ),
    row(
        "Storage",
        "Warn when it is nearly full",
        "A notification while there is still room",
        &[
            "disk",
            "storage",
            "disk space",
            "disk full",
            "low space",
            "drive",
        ],
    )
    .keys(&["storage.warn"])
    .toggle("storage.warn"),
    row(
        "Storage",
        "What takes the space",
        "Look inside the disk",
        &[
            "disk",
            "disk usage",
            "full",
            "baobab",
            "filelight",
            "ncdu",
            "large files",
        ],
    ),
    row(
        "Storage",
        OLD_VERSIONS,
        "How much they take, and the command that deletes them",
        &[
            "disk",
            "space",
            "full",
            "nixos",
            "generations",
            "garbage",
            "clean up",
        ],
    ),
];

const OLD_VERSIONS: &str = "Old versions of the system";

/// [`SEARCH`] without the rows `host` does not have.
pub fn search(host: Host) -> &'static [Entry] {
    posture_settings_kit::search::only(SEARCH, |e| host.nixos || e.title != OLD_VERSIONS)
}

/// The omnibox prefixes that open this tab.
pub const PREFIXES: &[&str] = &[":host", ":disk"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_versions_of_the_system_are_for_nixos_alone() {
        assert_eq!(search(Host::FULL).len(), SEARCH.len());
        let bare = search(Host::BARE);
        assert_eq!(bare.len(), SEARCH.len() - 1);
        assert!(bare.iter().all(|e| e.title != OLD_VERSIONS));
    }
}
