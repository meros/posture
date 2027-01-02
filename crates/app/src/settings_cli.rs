//! `posture settings`: the settings file from a keybind or a script.
//!
//! The same file the pane writes, by dotted key, so a sway binding can flip
//! a switch (`posture settings set bar.osd_in_bar true`) and a dotfile can
//! seed an account without opening the panel. Every reader follows the file
//! on its own (`store.rs`), so nothing here signals anything.
//!
//! `apply` sends the saved wallpaper again, for an `exec_always` in the sway
//! config. The running shell does it by itself after a reload.
//!
//! While the battery saver holds the background black, each of them sends
//! black (`posture_system::wallpaper`), and the shell puts the pick there later.
//!
//! Standalone process, no GTK, and routed in `crates/posture/src/main.rs`
//! before `posture_app::run`,
//! which would otherwise treat the word as a request to the running panel.
//! It lives here rather than beside the store because setting the
//! wallpaper is the service's (`posture_system::wallpaper`).

use std::path::Path;

use serde_json::Value;

use posture_model::store::Settings;
use posture_model::wallpaper::is_video;
use posture_system::{video_wallpaper, wallpaper};

const USAGE: &str = "\
usage: posture settings                      the settings in force, as JSON
       posture settings get <section.field>  one value
       posture settings set <section.field> <value>
       posture settings reset [section]      drop the override for one section, or all
       posture settings nix <section>...     the sections as programs.posture.settings, for NixOS
       posture settings apply                re-apply the saved wallpaper (for exec_always)

sections and fields (crates/model/data/settings-defaults.json has every default):
  wallpaper  path (a picture, or a video), mode (fill|fit|stretch|center|tile)
  look       motion (full|reduced|off), tint (off|accents|full),
             video_speed (the animated wallpaper's speed, 0.1–4, 1 is its own)
  idle       dim_after_s, dim_level, lock_after_s, lock_dim_after_s, blank_after_s,
             battery_blank_after_s (shorter screen-off on battery, 0 is no override),
             suspend_after_s (on battery), suspend_after_ac_s (plugged in; 0 is never),
             walk_away_lock, face_unlock
  bar        clock_24h, clock_date, osd_in_bar, osd_messages, media, tray, messages, scratchpad, battery,
             presence, look_mode
  messages   apps (a JSON list of chat apps: docs/SETTINGS.md)
  battery_saver  enabled, when (battery|low|always), wallpaper (keep|pause|black),
             brightness (30-100, percent of what it was), dark, stop_motion,
             no_glass, power_profile
  modules    off (a JSON list of the modules to switch off: [\"backup\"])
  names      workspaces, keys (JSON objects: docs/SETTINGS.md)
  startup    apps (true opens the apps that are set to open at login, from the next login)
  storage    warn (when a disk is nearly full)
  daylight   fixed_times, day_from_h, day_from_m, night_from_h, night_from_m,
             latitude, longitude, sunrise_offset_m, sunset_offset_m
  pins       size (small|medium|large),
             corner (bottom_right|bottom_left|top_right|top_left)
  keys       volume_step, brightness_step, volume_boost
  alerts     linger (short|normal|long), corner (top_right|top_left|bottom_right|bottom_left),
             stack, quiet, quiet_from_h, quiet_to_h
  capture    folder, after (both|save|copy), annotate
  input      layouts (a JSON list: [\"se\", \"us(dvorak)\"]), layout_switch, caps,
             repeat_delay_ms, repeat_rate, touchpad_tap, touchpad_natural_scroll,
             touchpad_speed, touchpad_accel_profile, touchpad_dwt,
             touchpad_click_method, touchpad_scroll_method,
             mouse_speed, mouse_accel_profile, mouse_natural_scroll
A value is JSON where it parses (600, true) and a string otherwise (fit, /path/to.png).";

/// The settings into this process, for a subcommand that shows the user's names.
pub fn load() {
    posture_model::store::init();
}

pub fn run(args: impl Iterator<Item = String>) {
    let args: Vec<String> = args.collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match execute(&words) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
        }
        Err(msg) => {
            eprintln!("posture settings: {msg}");
            std::process::exit(2);
        }
    }
}

/// The verbs, with the file as the only side effect, so the parsing and the
/// wording can be tested without a compositor.
fn execute(words: &[&str]) -> Result<String, String> {
    match words {
        [] => {
            serde_json::to_string_pretty(&Settings::load().effective()).map_err(|e| e.to_string())
        }
        ["get", key] => {
            let settings = Settings::load();
            let value = settings.get(key).or_else(|| {
                // No pick means the config's wallpaper is in force; say
                // which, as the pane does, rather than "no such key".
                let field = key.strip_prefix("wallpaper.")?;
                let system = serde_json::to_value(wallpaper::system_default()?).ok()?;
                system.get(field).cloned()
            });
            value
                .map(|v| render(&v))
                .ok_or_else(|| format!("no such key `{key}`\n{USAGE}"))
        }
        ["set", key, value] => {
            let mut settings = Settings::load_to_edit()?;
            // A video is chosen by the still that stands for it.
            let still = (*key == "wallpaper.path" && is_video(Path::new(value)))
                .then(|| posture_system::video_still::still_for(Path::new(value)))
                .transpose()?;
            let value = still.as_ref().and_then(|s| s.to_str()).unwrap_or(value);
            settings.set(key, parse_value(value))?;
            settings.save();
            // The one section with a reader that does not follow the file:
            // the compositor.
            let speed = settings.look().video_speed;
            if key.starts_with("wallpaper.")
                && let Some(w) = &settings.wallpaper
            {
                wallpaper::apply_blocking(w, speed)?;
            }
            // The panel gives a playing video the new speed; the unit's
            // file is kept for its next start even with no panel running.
            if *key == "look.video_speed" {
                video_wallpaper::set_speed(speed);
            }
            Ok(String::new())
        }
        ["reset"] | ["reset", _] => {
            let mut settings = Settings::load_to_edit()?;
            settings.reset(words.get(1).copied())?;
            settings.save();
            if matches!(words.get(1), None | Some(&"wallpaper")) {
                match wallpaper::system_default() {
                    Some(w) => wallpaper::apply_blocking(&w, settings.look().video_speed)?,
                    None => log::warn!("wallpaper: no system default to reset to"),
                }
            }
            Ok(String::new())
        }
        ["nix", sections @ ..] if !sections.is_empty() => {
            let settings = Settings::load();
            let nix = settings.as_nix(sections).ok_or_else(|| {
                format!(
                    "`{}` has no Nix form; the sections are {}",
                    sections.join(" "),
                    Settings::NIX_SECTIONS.join(", ")
                )
            })?;
            // Beside the option, not in it: that is piped into a file.
            if settings.nix_has_serials(sections) {
                eprintln!("posture settings: the serial numbers of your screens are in this");
            }
            if settings.nix_rounds_place(sections) {
                eprintln!("posture settings: your place is rounded to whole degrees");
            }
            Ok(nix)
        }
        ["apply"] => {
            let settings = Settings::load();
            match &settings.wallpaper {
                Some(w) => wallpaper::apply_blocking(w, settings.look().video_speed),
                None => Ok(()),
            }
            .map(|()| String::new())
        }
        ["help"] | ["--help"] | ["-h"] => Ok(USAGE.to_string()),
        _ => Err(USAGE.to_string()),
    }
}

/// `600` and `true` as JSON, anything else as the string it is.
fn parse_value(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw) {
        Ok(v @ (Value::Number(_) | Value::Bool(_))) => v,
        _ => Value::String(raw.to_string()),
    }
}

/// A scalar without JSON's quotes, so `$(posture settings get wallpaper.path)`
/// is a path.
fn render(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_parse_as_json_where_they_can() {
        assert_eq!(parse_value("600"), serde_json::json!(600));
        assert_eq!(parse_value("true"), serde_json::json!(true));
        assert_eq!(parse_value("fit"), serde_json::json!("fit"));
        // A quoted string on the command line is still the string, not
        // JSON's idea of it, so a path that happens to be valid JSON stays
        // a path.
        assert_eq!(parse_value("[1]"), serde_json::json!("[1]"));
        assert_eq!(parse_value("/tmp/a.png"), serde_json::json!("/tmp/a.png"));
    }

    #[test]
    fn scalars_render_bare() {
        assert_eq!(render(&serde_json::json!("/tmp/a.png")), "/tmp/a.png");
        assert_eq!(render(&serde_json::json!(600)), "600");
        assert_eq!(render(&serde_json::json!(false)), "false");
    }

    #[test]
    fn unknown_verbs_and_keys_fail_with_the_usage() {
        assert!(execute(&["frobnicate"]).unwrap_err().contains("usage:"));
        assert!(
            execute(&["get", "idle.nope"])
                .unwrap_err()
                .contains("no such key")
        );
        assert!(execute(&["nix", "wallpaper"]).is_err());
        assert!(execute(&["nix"]).unwrap_err().contains("usage:"));
        assert!(
            execute(&["nix", "keys", "bar"])
                .unwrap()
                .contains("  bar = {\n")
        );
        assert!(execute(&["help"]).unwrap().starts_with("usage:"));
    }
}
