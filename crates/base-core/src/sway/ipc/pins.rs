//! The pins that Poise draws, as its `poise_pins` event tells them (the
//! feature `pins` of its docs/PANELS.md).

use serde_json::Value;

use super::poise_events::{Event, PoiseWatch, watch};

const EVENT: Event = Event {
    name: "poise_pins",
    number: 0x8000_1002,
};

/// One pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoisePin {
    /// Names it in commands.
    pub key: u64,
    /// The workspace it shows, or the one its window is on.
    pub workspace: String,
    pub label: String,
    /// Moved by hand, so it does not follow the focus.
    pub fixed: bool,
    /// A piece of a window rather than a whole workspace.
    pub region: bool,
}

/// All pins, after something about them changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoisePins {
    /// Oldest first.
    pub pins: Vec<PoisePin>,
    pub tucked: bool,
    /// Pinned (`true`) or unpinned by somebody just now. `None` for every
    /// other change, a pin that went with its window, and the state told to
    /// a new subscriber.
    pub news: Option<(bool, PoisePin)>,
}

impl PoisePins {
    fn read(event: &Value) -> Option<PoisePins> {
        let pins = event.get("pins")?.as_array()?;
        let pinned = match event.get("change")?.as_str()? {
            _ if event.get("first").and_then(Value::as_bool) == Some(true) => None,
            "pinned" => Some(true),
            "unpinned" => Some(false),
            _ => None,
        };
        Some(PoisePins {
            pins: pins.iter().filter_map(PoisePin::read).collect(),
            tucked: event.get("tucked")?.as_bool()?,
            news: pinned.zip(event.get("pin").and_then(PoisePin::read)),
        })
    }
}

impl PoisePin {
    fn read(pin: &Value) -> Option<PoisePin> {
        let text = |name: &str| Some(pin.get(name)?.as_str()?.to_string());
        Some(PoisePin {
            key: pin.get("key")?.as_u64()?,
            workspace: text("workspace")?,
            label: text("label")?,
            fixed: pin.get("fixed")?.as_bool()?,
            region: pin.get("region").is_some_and(|r| !r.is_null()),
        })
    }
}

/// Hear of the pins: how they are now, and every change
/// ([`super::poise_events::watch`]).
pub fn watch_pins(then: impl Fn(PoisePins) + 'static) -> Option<PoiseWatch> {
    watch(EVENT, PoisePins::read, then)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn events_tell_all_pins_and_only_news_is_news() {
        let one = json!({"key": 3, "workspace": "2", "label": "Mail", "fixed": false,
            "region": null});
        let part = json!({"key": 4, "workspace": "5:web", "label": "firefox · web",
            "fixed": true, "region": {"con_id": 9, "app_id": "firefox", "crop": [0.0, 0.0, 0.5, 1.0]}});
        let event = |change: &str, first: bool, pin: &Value, pins: Value| {
            json!({"change": change, "first": first, "pin": pin, "pins": pins,
                "tucked": change == "tucked"})
        };
        let heard: Vec<PoisePins> = [
            event("update", true, &Value::Null, json!([one])),
            event("pinned", false, &part, json!([one, part])),
            event("tucked", false, &Value::Null, json!([one, part])),
            event("unpinned", false, &one, json!([part])),
            event("gone", false, &part, json!([])),
        ]
        .iter()
        .map(|e| PoisePins::read(e).expect("pins"))
        .collect();
        let news: Vec<_> = heard
            .iter()
            .map(|p| p.news.as_ref().map(|(on, pin)| (*on, pin.key)))
            .collect();
        assert_eq!(news, [None, Some((true, 4)), None, Some((false, 3)), None]);
        assert_eq!(
            heard.iter().map(|p| p.pins.len()).collect::<Vec<_>>(),
            [1, 2, 2, 1, 0]
        );
        assert!(heard[2].tucked && !heard[1].tucked);
        let part = &heard[1].pins[1];
        assert!(part.region && part.fixed && !heard[1].pins[0].region);
        assert_eq!(part.workspace, "5:web");
    }
}
