//! The keyboard layout: its short code, which one is on, the next one.

use swayipc::EventType;

use super::command::run_command;
use super::connect::connect;

/// Short two-letter indicator for an XKB layout name ("Swedish" → "SE",
/// "English (US)" → "US", "English (UK)" → "GB", "German" → "DE").
pub fn short_layout_code(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.contains("(us)") || lower == "us" || lower.contains("american") {
        return "US".into();
    }
    if lower.contains("(uk)") || lower.contains("british") || lower == "gb" {
        return "GB".into();
    }
    for (prefix, code) in [
        ("swedish", "SE"),
        ("norwegian", "NO"),
        ("danish", "DK"),
        ("finnish", "FI"),
        ("german", "DE"),
        ("french", "FR"),
        ("spanish", "ES"),
        ("italian", "IT"),
        ("dutch", "NL"),
        ("polish", "PL"),
        ("portuguese", "PT"),
        ("russian", "RU"),
        ("japanese", "JP"),
        ("korean", "KR"),
        ("chinese", "ZH"),
        ("english", "EN"),
    ] {
        if lower.starts_with(prefix) {
            return code.into();
        }
    }
    let letters: String = name
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(2)
        .collect();
    if letters.is_empty() {
        "KB".into()
    } else {
        letters.to_ascii_uppercase()
    }
}

/// Active keyboard layout code when sway has more than one layout configured,
/// or `None` on single-layout setups (so single-layout desktops show no
/// indicator at all).
pub fn active_keyboard_layout() -> Option<String> {
    let mut conn = connect().ok()?;
    let inputs = conn.get_inputs().ok()?;
    layout_from_inputs(&inputs)
}

fn layout_from_inputs(inputs: &[swayipc::Input]) -> Option<String> {
    let kb = inputs
        .iter()
        .find(|i| i.input_type == "keyboard" && i.xkb_layout_names.len() > 1)?;
    let name = kb.xkb_active_layout_name.as_deref().or_else(|| {
        kb.xkb_active_layout_index
            .and_then(|idx| kb.xkb_layout_names.get(idx as usize))
            .map(String::as_str)
    })?;
    Some(short_layout_code(name))
}

/// Cycle to the next XKB keyboard layout via sway IPC, off the main thread.
pub fn next_keyboard_layout() {
    crate::spawn::spawn_thread("sway-xkb-next", || {
        if let Ok(mut conn) = connect() {
            let _ = conn.run_command("input type:keyboard xkb_switch_layout next");
        }
    });
}

/// Event-driven stream of active keyboard layout codes (only emits `Some`
/// when >1 layout is configured). Zero polling: subscribes to sway's `input`
/// event channel and sends updates whenever the layout changes.
pub fn watch_keyboard_layout() -> async_channel::Receiver<Option<String>> {
    let (tx, rx) = async_channel::unbounded();
    crate::spawn::spawn_thread("sway-xkb-watch", move || {
        let initial = active_keyboard_layout();
        if tx.send_blocking(initial.clone()).is_err() {
            return;
        }
        let Ok(conn) = connect() else { return };
        let Ok(events) = conn.subscribe([EventType::Input]) else {
            return;
        };
        let mut last = initial;
        for ev in events.flatten() {
            if let swayipc::Event::Input(inp) = ev {
                let next =
                    if inp.input.input_type == "keyboard" && inp.input.xkb_layout_names.len() > 1 {
                        layout_from_inputs(std::slice::from_ref(&inp.input))
                    } else {
                        active_keyboard_layout()
                    };
                if next != last {
                    last = next.clone();
                    if tx.send_blocking(next).is_err() {
                        return;
                    }
                }
            }
        }
    });
    rx
}
