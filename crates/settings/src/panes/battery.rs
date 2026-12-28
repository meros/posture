//! The Battery tab: the battery saver, when it saves and what on.
//!
//! One `battery_saver` section. `posture_ambient::saver` follows it, so an edit
//! while it saves shows at once. A computer without a battery has no such tab.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_ambient::saver;
use posture_model::{
    store,
    store::{BatterySaver, SaverWallpaper, SaverWhen},
};
use posture_settings_kit::{
    form,
    form::{Toggle, dropdown_row, section_box, switch_row},
};
use posture_system::{battery, power};

use super::View;

/// What it saves on, one switch each, in the order of the page.
static SAVINGS: &[Toggle<BatterySaver>] = &[
    Toggle {
        label: "Go dark",
        hint: "The shell goes dark, and with it the apps that follow it, whatever Appearance says.",
        line: Some("Saves on OLED screens"),
        get: |s| s.dark,
        set: |s, v| s.dark = v,
    },
    Toggle {
        label: "Stop animations",
        hint: "Everything jumps to its end, in the shell and in the apps that follow it.",
        line: None,
        get: |s| s.stop_motion,
        set: |s, v| s.stop_motion = v,
    },
    Toggle {
        label: "Turn off glass",
        hint: "Cards become opaque, so the graphics card has no blur or refraction to draw behind them.",
        line: Some("Cards become opaque"),
        get: |s| s.no_glass,
        set: |s, v| s.no_glass = v,
    },
    Toggle {
        label: "Power saver profile",
        hint: "The processor's power-saver profile. The profile from before comes back afterwards.",
        line: Some("Slower, cooler processor"),
        get: |s| s.power_profile,
        set: |s, v| s.power_profile = v,
    },
];

/// How it stands now, in a line.
fn now(saver: &BatterySaver, saving: bool) -> &'static str {
    match (saver.enabled, saving, saver.when) {
        (false, ..) => "Off. Nothing below happens.",
        (true, true, _) => "Saving now.",
        (true, false, SaverWhen::Low) => "Waiting for the charge to get low.",
        (true, false, _) => "Waiting for the charger to be unplugged.",
    }
}

struct State {
    enabled: gtk4::Switch,
    now: gtk4::Label,
    when: gtk4::DropDown,
    wallpaper: gtk4::DropDown,
    brightness: gtk4::Scale,
    switches: Vec<(gtk4::Switch, &'static Toggle<BatterySaver>)>,
    /// Every row that means something only while it is on.
    rows: Vec<gtk4::Box>,
    status: gtk4::Label,
    guard: form::Sync,
}

impl State {
    fn edit(&self, f: impl FnOnce(&mut BatterySaver)) {
        self.guard.edit(f, || self.sync());
    }

    fn sync(&self) {
        self.guard.writing(|| self.draw());
    }

    fn draw(&self) {
        let settings = store::current();
        let s = settings.battery_saver();
        self.enabled.set_active(s.enabled);
        self.now.set_label(now(&s, saver::saving()));
        let at = |i: Option<usize>| i.unwrap_or(0) as u32;
        self.when
            .set_selected(at(SaverWhen::ALL.iter().position(|w| *w == s.when)));
        self.wallpaper.set_selected(at(SaverWallpaper::ALL
            .iter()
            .position(|w| *w == s.wallpaper)));
        self.brightness.set_value(f64::from(s.brightness));
        for (w, t) in &self.switches {
            w.set_active((t.get)(&s));
        }
        let rows: Vec<&gtk4::Box> = self.rows.iter().collect();
        form::set_live(&rows, s.enabled);
        form::set_source(
            &self.status,
            settings.battery_saver.is_some(),
            "System default: off. Switched on it stops a video wallpaper, the animations and the glass on battery, and cuts the brightness to 70 %",
        );
    }
}

pub struct BatteryPane {
    root: gtk4::Box,
    state: Rc<State>,
}

impl BatteryPane {
    pub fn new() -> Self {
        let root = form::pane();
        // Settings in a process of its own has nobody to start it.
        battery::start();
        let s = store::current().battery_saver();
        let mut rows = Vec::new();

        let main = section_box(
            "Battery saver",
            "Less on the screen, longer on the battery. Everything comes back when it ends.",
        );
        let (row, enabled) = switch_row(
            "Battery saver",
            "The same switch as on the Power page and in the search.",
            s.enabled,
        );
        main.append(&row);
        let now = form::caption("", posture_ui::ui::Tone::Muted);
        // In line with the rows' labels.
        now.set_margin_start(posture_tokens::space(3));
        main.append(&now);
        let labels = SaverWhen::ALL.map(SaverWhen::label);
        let (row, when) = dropdown_row(
            "When",
            "On battery is no charger connected. A low charge counts only without a charger.",
            &labels,
        );
        main.append(&row);
        rows.push(row);

        let savings = section_box(
            "What it saves on",
            "Each by itself. A change shows at once while it saves.",
        );
        let labels = SaverWallpaper::ALL.map(SaverWallpaper::label);
        let (row, wallpaper) = dropdown_row(
            "Wallpaper",
            "A video slows to a stop and holds its picture, or the wallpaper fades to black.",
            &labels,
        );
        savings.append(&row);
        rows.push(row);
        let (row, brightness) = form::scale_row(
            "Brightness",
            "How bright the screen is, out of what it was. A brightness you set yourself meanwhile stays.",
            (f64::from(BatterySaver::MIN_BRIGHTNESS), 100.0, 5.0),
            |v| {
                if v >= 100.0 {
                    "No change".to_string()
                } else {
                    format!("{v:.0} %")
                }
            },
        );
        savings.append(&row);
        rows.push(row);
        let mut switches = Vec::new();
        for t in SAVINGS {
            let (row, w) = t.row(&s);
            savings.append(&row);
            if t.label == "Power saver profile" {
                show_where_it_can_be_set(&row);
            }
            rows.push(row);
            switches.push((w, t));
        }

        let reset = form::ResetButtons::new(
            "Put the system's choices back and drop the battery saver section from the settings file.",
        );
        let (footer, status) = form::reset_footer(
            &reset,
            "The battery saver as a NixOS option, to make it the default of this computer.",
            &["battery_saver"],
        );

        let state = Rc::new(State {
            enabled,
            now,
            when,
            wallpaper,
            brightness,
            switches,
            rows,
            status,
            guard: form::Sync::default(),
        });
        connect(&state, &reset);
        {
            // Switched on the Power page, or by the charger. Tied to the root,
            // which the state does not hold.
            let weak = Rc::downgrade(&state);
            let sync = move || {
                if let Some(state) = weak.upgrade() {
                    state.sync();
                }
            };
            let on_saving = sync.clone();
            saver::watch(&root, move |_| on_saving());
            store::watch_section(&root, |s| s.battery_saver(), move |_, _| sync());
        }

        root.append(&main);
        root.append(&savings);
        root.append(&footer);
        state.sync();

        BatteryPane { root, state }
    }
}

fn connect(state: &Rc<State>, reset: &form::ResetButtons) {
    // Weak: the state holds the controls these handlers sit on.
    let edit = {
        let weak = Rc::downgrade(state);
        move |f: &dyn Fn(&mut BatterySaver)| {
            if let Some(state) = weak.upgrade() {
                state.edit(f);
            }
        }
    };
    {
        let edit = edit.clone();
        state.enabled.connect_active_notify(move |w| {
            let on = w.is_active();
            edit(&|s| s.enabled = on);
        });
    }
    {
        let edit = edit.clone();
        state.when.connect_selected_notify(move |d| {
            if let Some(when) = SaverWhen::ALL.get(d.selected() as usize) {
                edit(&|s| s.when = *when);
            }
        });
    }
    {
        let edit = edit.clone();
        state.wallpaper.connect_selected_notify(move |d| {
            if let Some(wallpaper) = SaverWallpaper::ALL.get(d.selected() as usize) {
                edit(&|s| s.wallpaper = *wallpaper);
            }
        });
    }
    {
        let edit = edit.clone();
        state.brightness.connect_value_changed(move |w| {
            let percent = ((w.value() / 5.0).round() * 5.0) as u8;
            edit(&|s| s.brightness = percent);
        });
    }
    for (w, t) in &state.switches {
        let edit = edit.clone();
        let set = t.set;
        w.connect_active_notify(move |w| {
            let on = w.is_active();
            edit(&|s| set(s, on));
        });
    }
    let (after, undone) = (Rc::downgrade(state), Rc::downgrade(state));
    let sync = |state: &std::rc::Weak<State>| {
        if let Some(state) = state.upgrade() {
            state.sync();
        }
    };
    reset.connect(
        move || {
            store::reset::<BatterySaver>();
            sync(&after);
        },
        move || sync(&undone),
    );
}

/// Hide `row` until the system says that a daemon lets the profile be set.
fn show_where_it_can_be_set(row: &gtk4::Box) {
    row.set_visible(false);
    let row = row.downgrade();
    posture_base_core::spawn::spawn_work(power::read_profile, move |profile| {
        if let Some(row) = row.upgrade() {
            row.set_visible(matches!(profile, power::Profile::Daemon { .. }));
        }
    });
}

impl View for BatteryPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn refresh(&self) {
        self.state.sync();
    }
}

// ── Search ──────────────────────────────────────────────────────────────

use posture_settings_kit::search::{Choice, Entry, row};

/// This tab's rows as the launcher finds them (`search.rs`). A row added
/// to the tab gets a line here; the test there fails until it does.
#[rustfmt::skip]
pub const SEARCH: &[Entry] = &[
    row("Battery saver", "Battery saver", "Less on the screen, longer on the battery", &["battery", "power saving", "save power", "low power mode", "energy saver", "eco"]).keys(&["battery_saver.enabled"]).toggle("battery_saver.enabled"),
    row("Battery saver", "When", "On battery, at a low charge, or all the time", &["low battery", "unplugged", "automatic"]).keys(&["battery_saver.when"]).segmented("battery_saver.when", &[Choice::new("Battery", "battery"), Choice::new("Low", "low"), Choice::new("Always", "always")]),
    row("What it saves on", "Wallpaper", "Stop a video or go black while saving", &["black background", "pause video", "stop video", "battery"]).keys(&["battery_saver.wallpaper"]).segmented("battery_saver.wallpaper", &[Choice::new("Keep", "keep"), Choice::new("Stop", "pause"), Choice::new("Black", "black")]),
    row("What it saves on", "Brightness", "Dim the screen while saving", &["dim on battery", "backlight on battery"]).keys(&["battery_saver.brightness"]).slider("battery_saver.brightness", 30.0, 100.0, 5.0, 0, " %"),
    row("What it saves on", "Go dark", "The shell in dark mode while saving", &["dark on battery", "oled"]).keys(&["battery_saver.dark"]).toggle("battery_saver.dark"),
    row("What it saves on", "Stop animations", "No animations while saving", &["animations on battery"]).keys(&["battery_saver.stop_motion"]).toggle("battery_saver.stop_motion"),
    row("What it saves on", "Turn off glass", "Opaque cards while saving", &["glass on battery", "blur on battery", "opaque"]).keys(&["battery_saver.no_glass"]).toggle("battery_saver.no_glass"),
    row("What it saves on", "Power saver profile", "A slower processor while saving", &["power profile", "cpu"]).keys(&["battery_saver.power_profile"]).toggle("battery_saver.power_profile"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every switch moves its own field and only that one.
    #[test]
    fn each_switch_owns_one_field() {
        let mut moved = form::fields_moved(SAVINGS, |s| serde_json::to_value(s).unwrap());
        moved.sort_unstable();
        moved.dedup();
        assert_eq!(moved.len(), SAVINGS.len());
    }
}
