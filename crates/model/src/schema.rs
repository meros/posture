//! The settings file's shape: every section, its defaults, and what can be
//! done to a `Settings` without touching a file. `store.rs` owns the files
//! and the panel's live copy; this owns the types they move around.
//!
//! Every section is a struct with a `Default` that is the binary's own
//! fallback, `#[serde(default …)]` on each field so an older file still
//! loads, and a `sanitized` where a bad value is worse than ugly. The
//! [`Section`] trait is what lets the panes and the CLI edit a section by
//! type rather than by a copy of the same six lines.
use std::fmt::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::store::system;

mod alerts;
mod bar;
mod battery;
mod devices;
mod displays;
mod idle;
mod input;
mod launcher;
mod look;
mod messages;
mod modules;
mod names;
mod night;
mod pins;
mod startup;
#[cfg(test)]
mod tests;

pub use alerts::*;
pub use bar::*;
pub use battery::*;
pub use devices::*;
pub use displays::*;
pub use idle::*;
pub use input::*;
pub use launcher::*;
pub use look::*;
pub use messages::*;
pub use modules::*;
pub use names::*;
pub use night::*;
pub use pins::*;
pub use startup::*;

/// Maximum output volume with the volume boost on, as a fraction of nominal.
/// Above 1.0 is software amplification (`posture_audio` clamps to it).
pub const VOLUME_CEILING: f64 = 1.5;

fn yes() -> bool {
    true
}

/// Take out of a settings file what an older build wrote and this one does
/// not have, before its keys are checked: an old file then loads without a
/// word about it, and the next save leaves it out. An `alerts` section left
/// empty is removed, or it would hold every alert setting at its default
/// over the system's.
pub fn migrate(value: &mut Value) {
    let Some(root) = value.as_object_mut() else {
        return;
    };
    // The pins' frame rate (gone 2026-12-26).
    if let Some(pins) = root.get_mut("pins").and_then(Value::as_object_mut) {
        pins.remove("fps");
    }
    // The extra screen, for a TV or a VNC viewer (gone 2026-12-26).
    root.remove("extra_screens");
    if let Some(alerts) = root.get_mut("alerts").and_then(Value::as_object_mut)
        && alerts.remove("on_extra_screens").is_some()
        && alerts.is_empty()
    {
        root.remove("alerts");
    }
    // The bar's task board (gone 2026-12-26), and the marks that are modules
    // now (2026-12-28).
    if let Some(bar) = root.get_mut("bar").and_then(Value::as_object_mut) {
        let had = bar.len();
        for gone in ["board", "backup", "fyr", "t3code", "nx_update"] {
            bar.remove(gone);
        }
        if bar.is_empty() && had > 0 {
            root.remove("bar");
        }
    }
    migrate_wallpaper_on_battery(root);
    if let Some(profiles) = root
        .get_mut("displays")
        .and_then(|d| d.get_mut("profiles"))
        .and_then(Value::as_array_mut)
    {
        for profile in profiles.iter_mut().filter_map(Value::as_object_mut) {
            profile.remove("extra_screen");
        }
    }
}

/// `look.wallpaper_on_battery` was a setting of its own, always in force,
/// until the battery saver (2026-12-28). A choice made there becomes a
/// battery saver that is on and does that and nothing else.
fn migrate_wallpaper_on_battery(root: &mut serde_json::Map<String, Value>) {
    let Some(look) = root.get_mut("look").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(old) = look.remove("wallpaper_on_battery") else {
        return;
    };
    if look.is_empty() {
        root.remove("look");
    }
    if (old == "pause" || old == "black") && !root.contains_key("battery_saver") {
        let saver = serde_json::json!({
            "enabled": true,
            "when": "battery",
            "wallpaper": old,
            "dark": old == "black",
            "stop_motion": false,
            "no_glass": false,
            "brightness": 100,
            "power_profile": false,
        });
        root.insert("battery_saver".into(), saver);
    }
}

// ── The file ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<Wallpaper>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<Idle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<Bar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<Messages>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<Modules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Names>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Pins>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Keys>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alerts: Option<Alerts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<Capture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevate: Option<Elevate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher: Option<Launcher>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night_light: Option<NightLight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daylight: Option<Daylight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_saver: Option<BatterySaver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub displays: Option<Displays>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Input>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<Startup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<Devices>,
}

impl Settings {
    /// The section names, in the order the file and the pane list them.
    pub const SECTIONS: [&'static str; 20] = [
        "wallpaper",
        "look",
        "idle",
        "bar",
        "messages",
        "modules",
        "names",
        "pins",
        "keys",
        "alerts",
        "capture",
        "elevate",
        "launcher",
        "night_light",
        "daylight",
        "battery_saver",
        "displays",
        "input",
        "startup",
        "devices",
    ];

    /// The sections with a system layer, which is every one but the
    /// wallpaper (its system default is the sway config's `bg` line) and the
    /// device names (a person's own).
    pub const NIX_SECTIONS: [&'static str; 18] = [
        "look",
        "idle",
        "bar",
        "messages",
        "modules",
        "names",
        "pins",
        "keys",
        "alerts",
        "capture",
        "elevate",
        "launcher",
        "night_light",
        "daylight",
        "battery_saver",
        "displays",
        "input",
        "startup",
    ];

    /// The section in force: the user's, else the system's, else the
    /// binary's. One per section, so a reader names what it wants.
    pub fn look(&self) -> Look {
        self.look.or(system().look).unwrap_or_default()
    }
    pub fn idle(&self) -> Idle {
        self.idle.or(system().idle).unwrap_or_default()
    }
    pub fn bar(&self) -> Bar {
        self.bar.or(system().bar).unwrap_or_default()
    }
    pub fn messages(&self) -> Messages {
        self.messages
            .clone()
            .or_else(|| system().messages.clone())
            .unwrap_or_default()
    }
    pub fn modules(&self) -> Modules {
        self.modules
            .clone()
            .or_else(|| system().modules.clone())
            .unwrap_or_default()
    }
    pub fn names(&self) -> Names {
        self.names
            .clone()
            .or_else(|| system().names.clone())
            .unwrap_or_default()
    }
    pub fn pins(&self) -> Pins {
        self.pins.or(system().pins).unwrap_or_default()
    }
    pub fn keys(&self) -> Keys {
        self.keys.or(system().keys).unwrap_or_default()
    }
    pub fn alerts(&self) -> Alerts {
        self.alerts.or(system().alerts).unwrap_or_default()
    }
    pub fn capture(&self) -> Capture {
        self.capture
            .clone()
            .or_else(|| system().capture.clone())
            .unwrap_or_default()
    }
    pub fn elevate(&self) -> Elevate {
        self.elevate.or(system().elevate).unwrap_or_default()
    }
    pub fn launcher(&self) -> Launcher {
        self.launcher.or(system().launcher).unwrap_or_default()
    }
    pub fn night_light(&self) -> NightLight {
        self.night_light
            .or(system().night_light)
            .unwrap_or_default()
    }
    pub fn daylight(&self) -> Daylight {
        self.daylight.or(system().daylight).unwrap_or_default()
    }
    pub fn battery_saver(&self) -> BatterySaver {
        self.battery_saver
            .or(system().battery_saver)
            .unwrap_or_default()
    }
    pub fn displays(&self) -> Displays {
        self.displays
            .clone()
            .or_else(|| system().displays.clone())
            .unwrap_or_default()
    }
    pub fn input(&self) -> Input {
        self.input
            .clone()
            .or_else(|| system().input.clone())
            .unwrap_or_default()
    }
    pub fn startup(&self) -> Startup {
        self.startup.or(system().startup).unwrap_or_default()
    }
    /// User layer only, like the wallpaper.
    pub fn devices(&self) -> Devices {
        self.devices.clone().unwrap_or_default()
    }

    /// True when nothing is overridden, which is when the file should not
    /// exist.
    pub fn is_default(&self) -> bool {
        *self == Settings::default()
    }

    /// What is in force, every section filled in.
    pub fn effective(&self) -> Settings {
        Settings {
            wallpaper: self.wallpaper.clone(),
            look: Some(self.look()),
            idle: Some(self.idle()),
            bar: Some(self.bar()),
            messages: Some(self.messages()),
            modules: Some(self.modules()),
            names: Some(self.names()),
            pins: Some(self.pins()),
            keys: Some(self.keys()),
            alerts: Some(self.alerts()),
            capture: Some(self.capture()),
            elevate: Some(self.elevate()),
            launcher: Some(self.launcher()),
            night_light: Some(self.night_light()),
            daylight: Some(self.daylight()),
            battery_saver: Some(self.battery_saver()),
            displays: Some(self.displays()),
            input: Some(self.input()),
            startup: Some(self.startup()),
            devices: self.devices.clone(),
        }
    }

    /// Every section at the binary's defaults, the wallpaper included with
    /// an empty path: the shape of the file, for checking keys against.
    ///
    /// Built from the `Default`s directly, never through the accessors:
    /// this runs inside `system()`'s own initialisation (`read` checks the
    /// system file's keys against it), and an accessor would call
    /// `system()` again from within its `OnceLock`, which hangs the
    /// process on the first read of a system file with any section in it.
    fn probe() -> Settings {
        Settings {
            wallpaper: Some(Wallpaper {
                path: PathBuf::new(),
                mode: WallpaperMode::default(),
            }),
            look: Some(Look::default()),
            idle: Some(Idle::default()),
            bar: Some(Bar::default()),
            messages: Some(Messages::default()),
            modules: Some(Modules::default()),
            names: Some(Names::default()),
            pins: Some(Pins::default()),
            keys: Some(Keys::default()),
            alerts: Some(Alerts::default()),
            capture: Some(Capture::default()),
            elevate: Some(Elevate::default()),
            launcher: Some(Launcher::default()),
            night_light: Some(NightLight::default()),
            daylight: Some(Daylight::default()),
            battery_saver: Some(BatterySaver::default()),
            displays: Some(Displays::default()),
            input: Some(Input::default()),
            startup: Some(Startup::default()),
            devices: Some(Devices::default()),
        }
    }

    /// Clamp what a hand-edited file may have put out of range. Zero on a
    /// timer is a valid "never" and is left alone.
    pub(super) fn sanitized(self) -> Settings {
        Settings {
            idle: self.idle.map(Idle::sanitized),
            look: self.look.map(Look::sanitized),
            messages: self.messages.map(Messages::sanitized),
            names: self.names.map(Names::sanitized),
            keys: self.keys.map(Keys::sanitized),
            alerts: self.alerts.map(Alerts::sanitized),
            night_light: self.night_light.map(NightLight::sanitized),
            daylight: self.daylight.map(Daylight::sanitized),
            battery_saver: self.battery_saver.map(BatterySaver::sanitized),
            displays: self.displays.map(Displays::sanitized),
            input: self.input.map(Input::sanitized),
            devices: self.devices.map(Devices::sanitized),
            ..self
        }
    }

    /// The section names and field names a file may carry.
    fn known(section: &str) -> Option<Vec<String>> {
        let probe = serde_json::to_value(Self::probe()).ok()?;
        Some(probe.get(section)?.as_object()?.keys().cloned().collect())
    }

    /// One value by dotted key, `idle.lock_after_s`, out of the effective
    /// settings. `None` for a key that is not a field.
    pub fn get(&self, key: &str) -> Option<Value> {
        let (section, field) = key.split_once('.')?;
        let all = serde_json::to_value(self.effective()).ok()?;
        all.get(section)?.get(field).cloned()
    }

    /// Set one field by dotted key. The section is taken from what is in
    /// force, so setting `idle.lock_after_s` on a fresh account produces an
    /// idle section with every other timer at the system default rather than
    /// at zero. A wrong key or a value of the wrong type is an error, and
    /// nothing changes.
    pub fn set(&mut self, key: &str, value: Value) -> Result<(), String> {
        let (section, field) = key
            .split_once('.')
            .ok_or_else(|| format!("`{key}` is not <section>.<field>"))?;
        let known = Self::known(section).ok_or_else(|| {
            format!(
                "no section `{section}`; one of {}",
                Self::SECTIONS.join(", ")
            )
        })?;
        // A field the struct does not have would be dropped silently by
        // serde, which reads as success. Check by name first.
        if !known.iter().any(|k| k == field) {
            return Err(format!(
                "no field `{field}` in `{section}`; one of {}",
                known.join(", ")
            ));
        }
        let all = serde_json::to_value(self.effective()).map_err(|e| e.to_string())?;
        let with = |value: Value| {
            let mut all = all.clone();
            let mut obj = all[section].as_object().cloned().unwrap_or_default();
            obj.insert(field.to_string(), value);
            all[section] = Value::Object(obj);
            serde_json::from_value::<Settings>(all)
        };
        // The command line hands every value over as a string unless it is a
        // number or a boolean. A field that takes a list or an object
        // (`displays.profiles`) gets the string read as JSON, and only then:
        // a path that happens to be valid JSON stays a path.
        let next = match with(value.clone()) {
            Ok(next) => next,
            Err(e) => match value
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .filter(|v| v.is_array() || v.is_object())
            {
                Some(parsed) => with(parsed).map_err(|e| format!("`{key}`: {e}"))?,
                None => return Err(format!("`{key}`: {e}")),
            },
        };
        let next = next.sanitized();
        // Only the section named moves; the rest of `next` is the effective
        // copy, which must not become an override.
        let mut mine = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        let mut moved = serde_json::to_value(&next).map_err(|e| e.to_string())?;
        mine[section] = moved[section].take();
        *self = serde_json::from_value(mine).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Drop one section, or every section, from the override.
    pub fn reset(&mut self, section: Option<&str>) -> Result<(), String> {
        let Some(section) = section else {
            *self = Settings::default();
            return Ok(());
        };
        if !Self::SECTIONS.contains(&section) {
            return Err(format!(
                "no section `{section}`; one of {}",
                Self::SECTIONS.join(", ")
            ));
        }
        let mut mine = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        mine[section] = Value::Null;
        *self = serde_json::from_value(mine).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// `sections` as the NixOS option that makes them this computer's
    /// defaults, `programs.posture.settings` (nix/modules/nixos.nix), to
    /// keep what was tried out here. The lines between the first and the
    /// last are the sections alone, for a config that has them in a file of
    /// their own. `None` for the wallpaper, which the sway config owns, and
    /// for a name that is not a section.
    ///
    /// Many people have their configuration in a public repository, so what
    /// is personal is made less so: [`Daylight::rounded`] and
    /// [`Capture::under_home`]. [`Settings::nix_says`] tells the person.
    pub fn as_nix(&self, sections: &[&str]) -> Option<String> {
        let all = serde_json::to_value(Settings {
            daylight: Some(self.daylight().rounded()),
            capture: Some(self.capture().under_home(posture_base_core::paths::home())),
            ..self.effective()
        })
        .ok()?;
        let mut out = String::from("programs.posture.settings = {\n");
        for section in sections {
            if !Self::NIX_SECTIONS.contains(section) {
                return None;
            }
            let _ = writeln!(out, "  {section} = {};", nix_literal(all.get(section)?, 2));
        }
        out.push_str("};\n");
        Some(out)
    }

    /// What to say once [`Settings::as_nix`] of `sections` is copied.
    pub fn nix_says(&self, sections: &[&str]) -> String {
        let copied = if self.nix_has_serials(sections) {
            "Copied, with the serial numbers of your screens."
        } else {
            "Copied."
        };
        let place = if self.nix_rounds_place(sections) {
            " Your place is rounded."
        } else {
            ""
        };
        format!("{copied}{place} {NIX_PASTE}")
    }

    /// Whether [`Settings::as_nix`] of `sections` names screens by their
    /// serial numbers.
    pub fn nix_has_serials(&self, sections: &[&str]) -> bool {
        sections.contains(&"displays") && self.displays().has_serials()
    }

    /// Whether [`Settings::as_nix`] of `sections` has a place in it, which
    /// it rounds.
    pub fn nix_rounds_place(&self, sections: &[&str]) -> bool {
        sections.contains(&"daylight") && self.daylight().latitude.is_some()
    }
}

/// Where a copy goes: the end of what every "Copy as Nix" says.
pub const NIX_PASTE: &str = "Paste it into your NixOS configuration";

/// A JSON value as Nix would have it written, its later lines indented by
/// `indent` spaces. An attrset and a list of attrsets (`displays.profiles`)
/// take a line per item; a list of anything else stays on one.
fn nix_literal(value: &Value, indent: usize) -> String {
    let lines = |open: char, close: char, lines: Vec<String>| {
        let pad = " ".repeat(indent);
        let body: String = lines.iter().map(|l| format!("{pad}  {l}\n")).collect();
        format!("{open}\n{body}{pad}{close}")
    };
    match value {
        Value::String(s) => {
            let s = s.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{}\"", s.replace("${", "\\${").replace('\n', "\\n"))
        }
        Value::Array(items) if items.is_empty() => "[ ]".to_string(),
        Value::Array(items) => {
            let literal = |v: &Value| match nix_literal(v, indent + 2) {
                // A list has no unary minus of its own.
                n if n.starts_with('-') => format!("({n})"),
                other => other,
            };
            let literals: Vec<String> = items.iter().map(literal).collect();
            if items.iter().any(Value::is_object) {
                lines('[', ']', literals)
            } else {
                format!("[ {} ]", literals.join(" "))
            }
        }
        Value::Object(fields) => {
            let field = |(key, value)| format!("{key} = {};", nix_literal(value, indent + 2));
            lines('{', '}', fields.iter().map(field).collect())
        }
        other => other.to_string(),
    }
}

/// One section of [`Settings`], as a type: the accessor that resolves it
/// through the layers, and the slot in the user's override it lives in.
/// `store::edit` and `store::reset` are generic over this, which is what
/// keeps six panes from carrying the same edit-and-normalise dance.
pub trait Section: Clone + PartialEq + Default {
    /// The section in force: the user's, else the system's, else the
    /// binary's.
    fn in_force(settings: &Settings) -> Self;
    /// The user's override for it.
    fn slot(settings: &mut Settings) -> &mut Option<Self>;
}

macro_rules! section {
    ($ty:ident, $field:ident, $accessor:ident) => {
        impl Section for $ty {
            fn in_force(settings: &Settings) -> Self {
                settings.$accessor()
            }
            fn slot(settings: &mut Settings) -> &mut Option<Self> {
                &mut settings.$field
            }
        }
    };
}

section!(Look, look, look);
section!(Idle, idle, idle);
section!(Bar, bar, bar);
section!(Messages, messages, messages);
section!(Modules, modules, modules);
section!(Names, names, names);
section!(Pins, pins, pins);
section!(Keys, keys, keys);
section!(Alerts, alerts, alerts);
section!(Capture, capture, capture);
section!(Elevate, elevate, elevate);
section!(Launcher, launcher, launcher);
section!(NightLight, night_light, night_light);
section!(Daylight, daylight, daylight);
section!(BatterySaver, battery_saver, battery_saver);
section!(Displays, displays, displays);
section!(Input, input, input);
section!(Startup, startup, startup);
section!(Devices, devices, devices);

/// Every `section` or `section.field` in `value` that the structs do not
/// have.
pub(crate) fn unknown_keys(value: &Value) -> Vec<String> {
    let Some(sections) = value.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (section, body) in sections {
        let Some(known) = Settings::known(section) else {
            out.push(section.clone());
            continue;
        };
        if let Some(fields) = body.as_object() {
            for field in fields.keys() {
                if !known.contains(field) {
                    out.push(format!("{section}.{field}"));
                }
            }
        }
    }
    out
}
