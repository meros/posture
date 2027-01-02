//! The panes: their names, prefixes and search rows, and how each is built.

use std::rc::Rc;

use posture_host::Host;

use crate::panes::{self, View};

/// What runs in the shell already and a pane may show: each is started once
/// by the app. A pane says what it does without one, as a preview and a test
/// have none.
#[derive(Clone, Default)]
pub struct Services {
    pub audio: Option<Rc<posture_audio::AudioService>>,
    pub bluetooth: Option<Rc<posture_devices::bluetooth::BluetoothService>>,
    pub network: Option<Rc<posture_devices::network::service::NetworkService>>,
}

/// Which sidebar group a pane sits in, in the sidebar's order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Group {
    /// What the computer is connected to.
    Connections,
    /// How everything looks.
    Look,
    /// The parts of the desktop, and what drives them.
    Desktop,
    /// The computer itself.
    Computer,
}

impl Group {
    pub(super) fn title(self) -> &'static str {
        match self {
            Group::Connections => "Connections",
            Group::Look => "Look",
            Group::Desktop => "Desktop",
            Group::Computer => "This computer",
        }
    }
}

/// A pane: its stack name, its sidebar title and glyph, its group, and the
/// omnibox prefixes that open it. The stack name is in links and scripts: it
/// stays when the title changes.
#[derive(Clone, Copy)]
pub(super) struct Pane {
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    /// Names it had before: a search finds it by them too.
    pub(super) also: &'static [&'static str],
    pub(super) glyph: &'static str,
    pub(super) group: Group,
    pub(super) prefixes: &'static [&'static str],
    /// The pane's rows, for the search index (`posture_settings_kit::search::Entry`).
    pub(super) search: &'static [posture_settings_kit::search::Entry],
    pub(super) build: fn(&Services) -> Rc<dyn View>,
}

pub(super) static PANES: [Pane; 15] = [
    Pane {
        name: "displays",
        title: "Displays",
        also: &[],
        glyph: posture_ui::ui::icons::DISPLAY,
        group: Group::Connections,
        prefixes: &[":monitor", ":output", ":arrange"],
        search: panes::displays::SEARCH,
        build: |_| Rc::new(panes::displays::DisplaysPane::new()),
    },
    Pane {
        name: "audio",
        title: "Sound",
        also: &["Audio"],
        glyph: posture_ui::ui::icons::SPEAKER_HIGH,
        group: Group::Connections,
        prefixes: &[":headset", ":speaker"],
        search: panes::audio::SEARCH,
        build: |s| Rc::new(panes::audio::SoundPane::new(s.audio.clone())),
    },
    Pane {
        name: posture_settings_kit::search::BLUETOOTH,
        title: "Bluetooth",
        also: &[],
        glyph: posture_ui::ui::icons::BLUETOOTH,
        group: Group::Connections,
        prefixes: &[":pair"],
        search: panes::bluetooth::SEARCH,
        build: |s| Rc::new(panes::bluetooth::BluetoothPane::new(s.bluetooth.clone())),
    },
    Pane {
        name: "network",
        title: "Network",
        also: &["Internet"],
        glyph: posture_devices::network::ICON_NETWORK,
        group: Group::Connections,
        prefixes: &[":ip", ":dns", ":ethernet", ":saved"],
        search: panes::network::SEARCH,
        build: |s| Rc::new(panes::network::NetworkPane::new(s.network.clone())),
    },
    Pane {
        name: "look",
        title: "Appearance",
        also: &[],
        glyph: "󰏘",
        group: Group::Look,
        prefixes: &[
            ":look", ":appear", ":wall", ":bg", ":paper", ":motion", ":theme",
        ],
        search: panes::look::SEARCH,
        build: |_| Rc::new(panes::look::LookPane::new()),
    },
    Pane {
        name: "glass",
        title: "Glass",
        also: &[],
        glyph: "󰂵",
        group: Group::Look,
        prefixes: &[":glass", ":material"],
        search: panes::glass::SEARCH,
        build: |_| Rc::new(panes::glass::GlassPane::new()),
    },
    Pane {
        name: "bar",
        title: "Bar",
        also: &[],
        glyph: "󰍜",
        group: Group::Desktop,
        prefixes: &[":bar", ":clock", ":osd", ":pins"],
        search: panes::bar::SEARCH,
        build: |_| Rc::new(panes::bar::BarPane::new()),
    },
    Pane {
        name: "launcher",
        title: "Launcher",
        also: &[],
        glyph: "󰍉",
        group: Group::Desktop,
        prefixes: &[":launch", ":search"],
        search: panes::launcher::SEARCH,
        build: |_| Rc::new(panes::launcher::LauncherPane::new()),
    },
    Pane {
        name: "apps",
        title: "Apps",
        also: &[],
        glyph: "󰀻",
        group: Group::Desktop,
        prefixes: &[":apps", ":default", ":browser", ":startup"],
        search: panes::apps::SEARCH,
        build: |_| Rc::new(panes::apps::AppsPane::new()),
    },
    Pane {
        name: "alerts",
        title: "Notifications",
        also: &["Alerts"],
        glyph: posture_ui::ui::icons::NOTIFICATION,
        group: Group::Desktop,
        prefixes: &[":alerts", ":shot", ":capture"],
        search: panes::alerts::SEARCH,
        build: |_| Rc::new(panes::alerts::AlertsPane::new()),
    },
    Pane {
        name: "input",
        title: "Keyboard & pointer",
        also: &["Input"],
        glyph: posture_ui::ui::icons::KEYBOARD,
        group: Group::Desktop,
        prefixes: &[
            ":input",
            ":keyboard",
            ":layout",
            ":touchpad",
            ":mouse",
            ":keys",
        ],
        search: panes::input::SEARCH,
        build: |_| Rc::new(panes::input::InputPane::new()),
    },
    Pane {
        name: "idle",
        title: "Lock & sleep",
        also: &["Idle"],
        glyph: "󰌾",
        group: Group::Computer,
        prefixes: &[
            ":idle", ":lock", ":timeout", ":sleep", ":sudo", ":elevate", ":admin",
        ],
        search: panes::idle::SEARCH,
        build: |_| Rc::new(panes::idle::IdlePane::new()),
    },
    Pane {
        name: "battery",
        title: "Battery",
        also: &[],
        glyph: "󰁹",
        group: Group::Computer,
        prefixes: &[":battery", ":saver"],
        search: panes::battery::SEARCH,
        build: |_| Rc::new(panes::battery::BatteryPane::new()),
    },
    Pane {
        name: "system",
        title: "System",
        also: &[],
        // [`Pane::glyph`] on a machine that is not NixOS.
        glyph: "󱄅",
        group: Group::Computer,
        prefixes: panes::system::PREFIXES,
        search: panes::system::SEARCH,
        build: |_| Rc::new(panes::system::SystemPane::new()),
    },
    Pane {
        name: "quality",
        title: "Troubleshooting",
        also: &["Quality"],
        glyph: "󰃤",
        group: Group::Computer,
        prefixes: &[":quality", ":report", ":crash"],
        search: panes::quality::SEARCH,
        build: |_| Rc::new(panes::quality::QualityPane::new()),
    },
];

/// The part of a pane that depends on the machine: only System's, Bar's,
/// Lock & sleep's and Appearance's do, and whether there is a Battery or a
/// Bluetooth at all.
impl Pane {
    /// Whether `host` has anything for this pane to set.
    pub(super) fn is_on(&self, host: Host) -> bool {
        match self.name {
            "battery" => host.battery,
            posture_settings_kit::search::BLUETOOTH => host.bluetooth,
            _ => true,
        }
    }

    pub(super) fn glyph(&self, host: Host) -> &'static str {
        match self.name {
            "system" if !host.nixos => posture_ui::ui::icons::COMPUTER,
            _ => self.glyph,
        }
    }

    pub(super) fn prefixes(&self, host: Host) -> &'static [&'static str] {
        match self.name {
            _ if !self.is_on(host) => &[],
            _ => self.prefixes,
        }
    }

    pub(super) fn search(&self, host: Host) -> &'static [posture_settings_kit::search::Entry] {
        match self.name {
            "apps" => panes::apps::search(host),
            "bar" => panes::bar::search(host),
            "idle" => panes::idle::search(host),
            "look" => panes::look::search(host),
            "system" => panes::system::search(host),
            // The index is made once and an adapter can come later: the
            // search leaves the page out itself (`install_search`).
            posture_settings_kit::search::BLUETOOTH => self.search,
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
                    also: p.also,
                    entries: p.search(host),
                })
                .collect(),
        );
        if !cfg!(test) {
            posture_settings_kit::search::hide(|tab| {
                PANES
                    .iter()
                    .any(|p| p.name == tab && !p.is_on(Host::here()))
            });
        }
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
