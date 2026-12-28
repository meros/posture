//! The eleven panes: their names, prefixes and search rows, and how each is built.

use std::rc::Rc;

use posture_host::Host;

use crate::panes::{self, View};

/// Which sidebar group a pane sits in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Group {
    /// Edits a setting.
    Settings,
    /// Shows this host and acts on it; edits nothing.
    Machine,
}

impl Group {
    pub(super) fn title(self) -> &'static str {
        match self {
            Group::Settings => "Settings",
            Group::Machine => "This machine",
        }
    }
}

/// A pane: its stack name, its sidebar title and glyph, its group, and the
/// omnibox prefixes that open it.
pub(super) struct Pane {
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    pub(super) glyph: &'static str,
    pub(super) group: Group,
    pub(super) prefixes: &'static [&'static str],
    /// The pane's rows, for the search index (`posture_settings_kit::search::Entry`).
    pub(super) search: &'static [posture_settings_kit::search::Entry],
    pub(super) build: fn() -> Rc<dyn View>,
}

pub(super) static PANES: [Pane; 11] = [
    Pane {
        name: "look",
        title: "Appearance",
        glyph: "󰏘",
        group: Group::Settings,
        prefixes: &[
            ":look", ":appear", ":wall", ":bg", ":paper", ":motion", ":theme",
        ],
        search: panes::look::SEARCH,
        build: || Rc::new(panes::look::LookPane::new()),
    },
    Pane {
        name: "glass",
        title: "Glass",
        glyph: "󰂵",
        group: Group::Settings,
        prefixes: &[":glass", ":material"],
        search: panes::glass::SEARCH,
        build: || Rc::new(panes::glass::GlassPane::new()),
    },
    Pane {
        name: "idle",
        title: "Idle & Lock",
        glyph: "󰌾",
        group: Group::Settings,
        prefixes: &[
            ":idle", ":lock", ":timeout", ":sleep", ":sudo", ":elevate", ":admin",
        ],
        search: panes::idle::SEARCH,
        build: || Rc::new(panes::idle::IdlePane::new()),
    },
    Pane {
        name: "battery",
        title: "Battery",
        glyph: "󰁹",
        group: Group::Settings,
        prefixes: &[":battery", ":saver"],
        search: panes::battery::SEARCH,
        build: || Rc::new(panes::battery::BatteryPane::new()),
    },
    Pane {
        name: "bar",
        title: "Bar",
        glyph: "󰍜",
        group: Group::Settings,
        prefixes: &[":bar", ":clock", ":osd", ":pins"],
        search: panes::bar::SEARCH,
        build: || Rc::new(panes::bar::BarPane::new()),
    },
    Pane {
        name: "input",
        title: "Input",
        glyph: posture_ui::ui::icons::KEYBOARD,
        group: Group::Settings,
        prefixes: &[
            ":input",
            ":keyboard",
            ":layout",
            ":touchpad",
            ":mouse",
            ":keys",
        ],
        search: panes::input::SEARCH,
        build: || Rc::new(panes::input::InputPane::new()),
    },
    Pane {
        name: "alerts",
        title: "Alerts",
        glyph: posture_ui::ui::icons::NOTIFICATION,
        group: Group::Settings,
        prefixes: &[":alerts", ":shot", ":capture"],
        search: panes::alerts::SEARCH,
        build: || Rc::new(panes::alerts::AlertsPane::new()),
    },
    Pane {
        name: "launcher",
        title: "Launcher",
        glyph: "󰍉",
        group: Group::Settings,
        prefixes: &[":launch", ":search"],
        search: panes::launcher::SEARCH,
        build: || Rc::new(panes::launcher::LauncherPane::new()),
    },
    Pane {
        name: "displays",
        title: "Displays",
        glyph: posture_ui::ui::icons::DISPLAY,
        group: Group::Settings,
        prefixes: &[":monitor", ":output", ":arrange"],
        search: panes::displays::SEARCH,
        build: || Rc::new(panes::displays::DisplaysPane::new()),
    },
    Pane {
        name: "system",
        title: "System",
        // [`Pane::glyph`] on a machine that is not NixOS.
        glyph: "󱄅",
        group: Group::Machine,
        prefixes: panes::system::PREFIXES,
        search: panes::system::SEARCH,
        build: || Rc::new(panes::system::SystemPane::new()),
    },
    Pane {
        name: "quality",
        title: "Quality",
        glyph: "󰃤",
        group: Group::Machine,
        prefixes: &[":quality", ":report", ":crash"],
        search: panes::quality::SEARCH,
        build: || Rc::new(panes::quality::QualityPane::new()),
    },
];

/// The part of a pane that depends on the machine: only System's, Bar's,
/// Idle & Lock's and Appearance's do, and whether there is a Battery at all.
impl Pane {
    /// Whether `host` has anything for this pane to set.
    pub(super) fn is_on(&self, host: Host) -> bool {
        self.name != "battery" || host.battery
    }

    pub(super) fn glyph(&self, host: Host) -> &'static str {
        match self.name {
            "system" if !host.nixos => posture_ui::ui::icons::COMPUTER,
            _ => self.glyph,
        }
    }

    pub(super) fn prefixes(&self, host: Host) -> &'static [&'static str] {
        match self.name {
            "system" => panes::system::prefixes(host),
            _ if !self.is_on(host) => &[],
            _ => self.prefixes,
        }
    }

    pub(super) fn search(&self, host: Host) -> &'static [posture_settings_kit::search::Entry] {
        match self.name {
            "system" => panes::system::search(host),
            "bar" => panes::bar::search(host),
            "idle" => panes::idle::search(host),
            "look" => panes::look::search(host),
            _ if !self.is_on(host) => &[],
            _ => self.search,
        }
    }
}

/// Every prefix and the pane it opens, for the omnibox's help page and the
/// launcher's page rows.
pub fn prefixes() -> impl Iterator<Item = (&'static [&'static str], String)> {
    let host = Host::here();
    PANES
        .iter()
        .filter(move |p| p.is_on(host))
        .map(move |p| (p.prefixes(host), format!("Settings · {}", p.title)))
}

/// Hand every pane's search table to the index (`posture_settings_kit::search::install`), which
/// the launcher and this window query. The panel process calls it at
/// startup; the window calls it too, so a window on its own searches.
pub fn install_search() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // The tests look for every row, on whatever computer they run.
        let host = if cfg!(test) { Host::FULL } else { Host::here() };
        posture_settings_kit::search::install(
            PANES
                .iter()
                .map(|p| posture_settings_kit::search::Tab {
                    name: p.name,
                    title: p.title,
                    entries: p.search(host),
                })
                .collect(),
        );
    });
}

/// Every pane's prefixes and its stack name: the table the omnibox reads
/// (`posture_launcher::route`). `:set` and `:pref` open settings on
/// whatever pane it was last on and are not in this table.
pub fn pane_prefixes() -> &'static [(&'static [&'static str], &'static str)] {
    static TABLE: std::sync::OnceLock<Vec<(&[&str], &str)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let host = Host::here();
        PANES
            .iter()
            .filter(|p| p.is_on(host))
            .map(|p| (p.prefixes(host), p.name))
            .collect()
    })
}
