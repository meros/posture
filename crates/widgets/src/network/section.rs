//! The launcher's page: [`NetworkControls`] under a header that says what is
//! connected, and the way to the settings for the rest.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_base_core::service::Wanted;
use posture_devices::network::model::{self, Snapshot};
use posture_devices::network::service::NetworkService;
use posture_devices::network::{
    ActiveConnection, ConnectivityState, ICON_DISCONNECTED, ICON_ETHERNET, ICON_NETWORK,
    display_name, signal_icon,
};
use posture_ui::ui;

use super::NetworkControls;
use crate::Place;

/// The Wi-Fi tile's status line: the network in use, joining, not connected;
/// off, or off while a cable carries the traffic; airplane mode. Empty when
/// there is nothing to say (the service down: the tile is unavailable and says
/// why itself).
pub fn wifi_tile_status(s: &Snapshot) -> String {
    if !s.available || !s.has_wifi {
        return String::new();
    }
    if model::airplane(s) {
        return "Airplane mode".to_string();
    }
    if !s.wifi_enabled {
        return match s.active {
            ActiveConnection::Ethernet { .. } => "Off · on Ethernet".to_string(),
            _ => "Off".to_string(),
        };
    }
    if let Some(a) = &s.activating {
        return format!("Joining {}…", a.ssid);
    }
    match &s.active {
        ActiveConnection::Wifi { ssid, .. } => ssid.clone(),
        _ => "Not connected".to_string(),
    }
}

/// Opens the settings on their Network page.
type OnSettings = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

struct Inner {
    section: ui::Section,
    controls: NetworkControls,
    service: Rc<NetworkService>,
    /// The Helm's Wi-Fi tile's status line, told on every draw.
    tile_status: crate::TileStatus,
    /// The Helm is shown: the network is followed, for the tile. The page
    /// itself says when it is on screen.
    helm: RefCell<Option<Wanted>>,
    on_settings: OnSettings,
}

#[derive(Clone)]
pub struct NetworkSection(Rc<Inner>);

impl NetworkSection {
    pub fn new(service: Rc<NetworkService>) -> Self {
        let section = ui::section(ICON_DISCONNECTED, "Wi-Fi", "Disconnected");
        ui::glyph::adopt(&section.icon, ui::Text::Title, ui::Tone::Fg);
        let body = ui::vbox(4);
        section.body.append(&body);
        let controls = NetworkControls::new(service.clone(), Place::Launcher, &section.root);
        for part in [
            &controls.trouble,
            &controls.wifi,
            &controls.networks,
            &controls.vpn,
        ] {
            body.append(part);
        }

        let on_settings: OnSettings = Rc::default();
        let settings = ui::row(
            ICON_NETWORK,
            "Network settings…",
            "Saved networks, cables, addresses and DNS",
        );
        let open = ui::button_with(
            ui::Face::Label("Open"),
            ui::Kind::Secondary,
            ui::Size::Small,
        );
        ui::a11y::describe(&open, &settings.title);
        {
            let on_settings = on_settings.clone();
            open.connect_clicked(move |_| {
                // Out of the borrow first: it hides this page.
                let f = on_settings.borrow().clone();
                if let Some(f) = f {
                    f();
                }
            });
        }
        settings.end.append(&open);
        body.append(&settings.root);

        let this = NetworkSection(Rc::new(Inner {
            section,
            controls,
            service,
            tile_status: RefCell::default(),
            helm: RefCell::default(),
            on_settings,
        }));
        let weak = Rc::downgrade(&this.0);
        let summarise = move || {
            if let Some(inner) = weak.upgrade() {
                inner.summarise();
            }
        };
        {
            let summarise = summarise.clone();
            let changes = this.0.service.changes();
            changes.watch(&this.0.section.root, move |_| summarise());
        }
        posture_devices::watch(&this.0.section.root, move |_| summarise());
        this.0.summarise();
        this
    }

    /// Open the settings on their Network page.
    pub fn set_on_settings(&self, f: impl Fn() + 'static) {
        *self.0.on_settings.borrow_mut() = Some(Rc::new(f));
    }

    /// The Helm opened or closed: the state follows the network for as long,
    /// so the Wi-Fi tile says what is true, and nothing runs at rest.
    pub fn set_helm_shown(&self, shown: bool) {
        let wanted = shown.then(|| self.0.service.want_state());
        self.0.helm.replace(wanted);
    }

    /// Tell `f` the Wi-Fi tile's status line and whether the radio is on
    /// (`None` when there is no radio to switch), on every draw.
    pub fn connect_tile_status(&self, f: impl Fn(&str, Option<bool>) + 'static) {
        *self.0.tile_status.borrow_mut() = Some(Box::new(f));
        self.0.summarise();
    }

    pub fn refresh(&self) {
        self.0.service.refresh();
    }

    /// The page's default: the first network, which Enter joins.
    pub fn first_network(&self) -> Option<crate::PageDefault> {
        self.0.controls.first_network()
    }

    pub fn expand_for_page(&self) {
        self.0.section.show_as_page();
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.0.section.root
    }
}

impl Inner {
    fn summarise(&self) {
        let s = self.service.state().snap;
        if let Some(f) = self.tile_status.borrow().as_ref() {
            let on = (s.available && s.has_wifi).then_some(s.wifi_enabled);
            f(&wifi_tile_status(&s), on);
        }
        let (icon, text) = summary(&s);
        self.section.icon.set_label(icon);
        self.section.summary.set_label(&text);
    }
}

fn summary(s: &Snapshot) -> (&'static str, String) {
    if !s.available {
        return (ICON_DISCONNECTED, "Unavailable".to_string());
    }
    if model::airplane(s) {
        return ("󰀝", "Airplane mode".to_string());
    }
    if let Some(a) = &s.activating {
        return (signal_icon(60), format!("{}…", a.ssid));
    }
    match &s.active {
        ActiveConnection::Wifi { ssid, signal, .. } => {
            let mut text = ssid.clone();
            match s.connectivity {
                ConnectivityState::Portal => text.push_str(" · Sign in"),
                ConnectivityState::Limited | ConnectivityState::None => {
                    text.push_str(" · No internet")
                }
                _ => {}
            }
            (signal_icon(*signal), text)
        }
        // The adapter's name, as Wi-Fi shows the network's.
        ActiveConnection::Ethernet { device } => (
            ICON_ETHERNET,
            s.interfaces
                .iter()
                .find(|i| &i.device == device)
                .map(|i| display_name(&i.label, i.mac.as_deref()))
                .unwrap_or_else(|| "Wired".to_string()),
        ),
        ActiveConnection::Disconnected if !s.wifi_enabled => (ICON_DISCONNECTED, "Off".to_string()),
        ActiveConnection::Disconnected => (ICON_DISCONNECTED, "Not connected".to_string()),
    }
}
