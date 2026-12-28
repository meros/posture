//! Pins where Poise draws them: its feature `pins`.
//!
//! Poise owns such a pin whole: what it shows, where it stands, and what the
//! pointer does on it. Posture keeps what is around the pins, the bar's mark
//! and popover, the peek's button, the setting, the region selector and the
//! OSD card, and says what they want with `poise_pin` commands. What is
//! pinned comes back as an event ([`watch_pins`]), whoever pinned it.
//!
//! Nothing else of Posture asks who draws the pins: `pin.rs` does, at each
//! of its doors, and its own pins are then none.

use std::cell::RefCell;

use posture_base_core::sway::features::{self, Features};
use posture_base_core::sway::ipc::{self, PinWatch, PoisePins, watch_pins};
use posture_model::store;

/// The name in Poise's list of features.
const FEATURE: &str = "pins";

#[derive(Default)]
struct Known {
    watch: Option<PinWatch>,
    pins: PoisePins,
}

thread_local! {
    /// `Some` while the compositor draws the pins.
    static KNOWN: RefCell<Option<Known>> = const { RefCell::new(None) };
}

/// Whether the compositor draws the pins.
pub fn on() -> bool {
    KNOWN.with(|k| k.borrow().is_some())
}

/// Ask the compositor whether it draws pins, at the start and after every
/// reload, when it can be another one. `then` runs with the answer, and
/// `heard` with each change of the pins.
pub fn meet(then: impl FnOnce(bool) + 'static, heard: impl Fn(PoisePins) + 'static) {
    features::ask(move |answer| {
        let draws = answer.as_ref().is_some_and(draws_pins);
        let known = draws.then(|| {
            log::info!(target: "posture::feed", "pins are the compositor's");
            send_setting();
            Known {
                watch: watch_pins(move |now| {
                    let kept = KNOWN.with(|k| {
                        let mut k = k.borrow_mut();
                        k.as_mut().map(|k| k.pins = now.clone()).is_some()
                    });
                    if kept {
                        heard(now);
                    }
                }),
                pins: PoisePins::default(),
            }
        });
        // The last watch goes after the new one is there.
        let last = KNOWN.with(|k| k.replace(known));
        drop(last.and_then(|k| k.watch));
        then(draws);
    });
}

/// Not with `POSTURE_LIVE=capture`, which has Posture draw every live picture.
fn draws_pins(features: &Features) -> bool {
    features.has(FEATURE) && posture_ui::window_view::available()
}

/// Tell Poise the Pins & previews setting.
pub fn send_setting() {
    ipc::run_commands(setting_commands(store::with(|s| s.pins())));
}

fn setting_commands(pins: store::Pins) -> Vec<String> {
    let word = |v: serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let size = serde_json::to_value(pins.size).map(word);
    let corner = serde_json::to_value(pins.corner).map(word);
    [("size", size), ("corner", corner)]
        .into_iter()
        .filter_map(|(what, word)| Some(format!("poise_pin_{what} {}", word.ok()?)))
        .collect()
}

pub fn toggle(workspace: &str) {
    ipc::run_command(&format!("poise_pin toggle {}", quoted(workspace)));
}

pub fn toggle_focused() {
    ipc::run_command("poise_pin");
}

pub fn unpin(workspace: &str) {
    ipc::run_command(&format!("poise_pin off {}", quoted(workspace)));
}

pub fn tuck(tucked: bool) {
    let word = if tucked { "on" } else { "off" };
    ipc::run_command(&format!("poise_pin tuck {word}"));
}

pub fn pin_region(con_id: i64, (x, y, w, h): (f64, f64, f64, f64)) {
    ipc::run_command(&format!(
        "[con_id={con_id}] poise_pin region {x:.5} {y:.5} {w:.5} {h:.5}"
    ));
}

/// Let the pin of `workspace` follow the focus again.
pub fn follow_focus(workspace: &str) {
    if let Some(key) = key_of(workspace) {
        ipc::run_command(&format!("poise_pin follow {key}"));
    }
}

pub fn is_fixed(workspace: &str) -> bool {
    with_pins(|p| {
        p.pins
            .iter()
            .any(|p| !p.region && p.workspace == workspace && p.fixed)
    })
}

fn key_of(workspace: &str) -> Option<u64> {
    with_pins(|p| {
        let mut pins = p.pins.iter();
        pins.find(|p| !p.region && p.workspace == workspace)
            .map(|p| p.key)
    })
}

fn with_pins<R>(f: impl FnOnce(&PoisePins) -> R) -> R {
    KNOWN.with(|k| match &*k.borrow() {
        Some(k) => f(&k.pins),
        None => f(&PoisePins::default()),
    })
}

/// A workspace's name as one word of a command.
pub(super) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_model::store::{Corner, PinSize, Pins};

    /// Poise's words for sizes and corners are the settings file's.
    #[test]
    fn the_setting_is_two_commands() {
        let commands = setting_commands(Pins {
            size: PinSize::Large,
            corner: Corner::TopLeft,
        });
        assert_eq!(
            commands,
            ["poise_pin_size large", "poise_pin_corner top_left"]
        );
    }

    #[test]
    fn a_name_is_one_word() {
        assert_eq!(quoted("3: a \"b\" \\c"), r#""3: a \"b\" \\c""#);
    }
}
