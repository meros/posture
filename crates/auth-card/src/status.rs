//! The capsule at the top right: keyboard layout, what keeps the computer
//! awake, and the battery.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_system::power::ChargeState;
use posture_system::{inhibit, inhibit::Inhibitor};
use posture_ui::ui;
use posture_ui::ui::icons;

/// Snapshot of what the top-right battery indicator displays.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BatteryReadout {
    pub capacity: u8,
    pub charge: ChargeState,
}

const BATTERY_WARN_PCT: u8 = 30;
const BATTERY_CRIT_PCT: u8 = 15;
const ICON_CHARGING: &str = "\u{f0084}";
const ICON_PLUGGED: &str = "\u{f06a5}";

/// Top-right quiet thin-glass telemetry capsule: keyboard layout (multi-layout
/// only, clickable to cycle), active session inhibitors, and laptop battery.
#[derive(Clone)]
pub(super) struct StatusPill {
    pub(super) root: gtk4::Box,
    layout_btn: gtk4::Button,
    layout_label: gtk4::Label,
    sep_after_layout: gtk4::Label,
    inhibitors: gtk4::Box,
    sep_after_inh: gtk4::Label,
    has_inhibitors: Rc<Cell<bool>>,
    battery_box: gtk4::Box,
    battery_icon: gtk4::Label,
    battery_pct: gtk4::Label,
    has_layout: Cell<bool>,
    has_battery: Cell<bool>,
}

impl StatusPill {
    pub(super) fn new() -> Self {
        let root = ui::hbox(3);
        root.set_halign(gtk4::Align::End);
        root.set_valign(gtk4::Align::Start);
        ui::card::adopt(&root, ui::Card::Thin);
        root.add_css_class("lock-status-pill");
        root.set_visible(false);

        let sep = || {
            let s = ui::text("\u{00B7}", ui::Text::Label, ui::Tone::Faint);
            s.set_can_focus(false);
            s.set_can_target(false);
            s.set_visible(false);
            s
        };
        let sep_after_layout = sep();
        let sep_after_inh = sep();

        // Clickable active keyboard layout chip (hidden on single-layout setups).
        let layout_label = ui::text("", ui::Text::Label, ui::Tone::Fg);
        ui::set_weight(&layout_label, ui::Weight::Strong);
        let layout_btn = ui::button_with(
            ui::Face::Child(layout_label.upcast_ref()),
            ui::Kind::Flat,
            ui::Size::Small,
        );
        layout_btn.set_can_focus(false);
        layout_btn.add_css_class("lock-status-layout");
        layout_btn.set_tooltip_text(Some("Switch keyboard layout"));
        layout_btn.set_visible(false);
        layout_btn.connect_clicked(|_| {
            posture_base_core::sway::ipc::next_keyboard_layout();
        });

        // Active inhibitors (No Sleep, No Lock), observed live.
        let has_inhibitors = Rc::new(Cell::new(false));
        let inhibitors = ui::hbox(2);
        inhibitors.set_valign(gtk4::Align::Center);
        inhibitors.set_can_focus(false);
        inhibitors.set_can_target(false);
        inhibitors.set_visible(false);
        let glyphs: Vec<(Inhibitor, gtk4::Label)> = Inhibitor::ALL
            .into_iter()
            .map(|which| {
                let glyph = ui::text(which.icon(), ui::Text::Body, ui::Tone::Muted);
                ui::glyph::adopt(&glyph, ui::Text::Body, ui::Tone::Muted);
                glyph.set_can_focus(false);
                inhibitors.append(&glyph);
                (which, glyph)
            })
            .collect();

        // Battery glyph + tabular percentage (hidden on desktops without battery).
        let battery_box = ui::hbox(2);
        battery_box.set_valign(gtk4::Align::Center);
        battery_box.set_can_focus(false);
        battery_box.set_can_target(false);
        battery_box.set_visible(false);
        let battery_icon = ui::text("", ui::Text::TitleSm, ui::Tone::Muted);
        ui::glyph::adopt(&battery_icon, ui::Text::TitleSm, ui::Tone::Muted);
        let battery_pct = ui::text("", ui::Text::Label, ui::Tone::Muted);
        ui::set_numeric(&battery_pct, true);
        ui::set_weight(&battery_pct, ui::Weight::Strong);
        battery_box.append(&battery_icon);
        battery_box.append(&battery_pct);

        root.append(&layout_btn);
        root.append(&sep_after_layout);
        root.append(&inhibitors);
        root.append(&sep_after_inh);
        root.append(&battery_box);

        let pill = Self {
            root,
            layout_btn,
            layout_label,
            sep_after_layout,
            inhibitors,
            sep_after_inh,
            has_inhibitors: has_inhibitors.clone(),
            battery_box,
            battery_icon,
            battery_pct,
            has_layout: Cell::new(false),
            has_battery: Cell::new(false),
        };

        let pill_for_inh = pill.clone();
        let sync_inhibitors = Rc::new(move || {
            let mut any = false;
            for (which, glyph) in &glyphs {
                let armed = inhibit::observed(*which, |c| c.with(|a| *a));
                glyph.set_visible(armed);
                any |= armed;
            }
            pill_for_inh.inhibitors.set_visible(any);
            pill_for_inh.has_inhibitors.set(any);
            pill_for_inh.sync_visibility();
        });
        for which in Inhibitor::ALL {
            let sync = sync_inhibitors.clone();
            inhibit::observed(which, |cell| cell.watch(&pill.root, move |_| sync()));
        }
        sync_inhibitors();
        pill
    }

    pub(super) fn set_layout(&self, code: Option<&str>) {
        match code {
            Some(c) if !c.is_empty() => {
                self.layout_label.set_label(c);
                self.layout_btn.set_visible(true);
                self.has_layout.set(true);
            }
            _ => {
                self.layout_btn.set_visible(false);
                self.has_layout.set(false);
            }
        }
        self.sync_visibility();
    }

    pub(super) fn set_battery(&self, reading: Option<BatteryReadout>) {
        match reading {
            Some(b) => {
                let plugged = matches!(
                    b.charge,
                    ChargeState::Charging | ChargeState::Full | ChargeState::Idle
                );
                let glyph = match b.charge {
                    ChargeState::Charging => ICON_CHARGING,
                    ChargeState::Full | ChargeState::Idle => ICON_PLUGGED,
                    ChargeState::Discharging | ChargeState::Unknown => icons::battery(b.capacity),
                };
                let tone = if plugged {
                    ui::Tone::Muted
                } else if b.capacity <= BATTERY_CRIT_PCT {
                    ui::Tone::Danger
                } else if b.capacity <= BATTERY_WARN_PCT {
                    ui::Tone::Warning
                } else {
                    ui::Tone::Muted
                };
                self.battery_icon.set_label(glyph);
                self.battery_pct.set_label(&format!("{}%", b.capacity));
                ui::set_tone(&self.battery_icon, tone);
                ui::set_tone(&self.battery_pct, tone);
                self.battery_box.set_visible(true);
                self.has_battery.set(true);
            }
            None => {
                self.battery_box.set_visible(false);
                self.has_battery.set(false);
            }
        }
        self.sync_visibility();
    }

    fn sync_visibility(&self) {
        let l = self.has_layout.get();
        let i = self.has_inhibitors.get();
        let b = self.has_battery.get();
        self.sep_after_layout.set_visible(l && (i || b));
        self.sep_after_inh.set_visible(i && b);
        self.root.set_visible(l || i || b);
    }
}
