//! What Poise says that a command did, as its `poise_news` event tells it
//! (the feature `news_event` of its docs/PANELS.md).

use serde_json::Value;

use super::poise_events::{Event, PoiseWatch, watch};

const EVENT: Event = Event {
    name: "poise_news",
    number: 0x8000_1003,
};

/// One message. Every topic has these; what only one has is in `layout`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoiseNews {
    /// A few words, ready to show.
    pub text: String,
    /// `false`: the command did nothing, and `text` says why.
    pub done: bool,
    /// A key, a button or a gesture ran the command, and not a program.
    pub by_binding: bool,
    /// The connector of the screen where it happened.
    pub output: String,
    /// The workspace it is about shows there.
    pub visible: bool,
    /// For the topic `layout`: the layout, or that of the group of windows
    /// that changed. Poise's word for it, or sway's.
    pub layout: Option<String>,
}

impl PoiseNews {
    fn read(event: &Value) -> Option<PoiseNews> {
        let text = |key: &str| Some(event.get(key)?.as_str()?.to_string());
        let layout = (text("topic")? == "layout")
            .then(|| text("container").or_else(|| text("layout")))
            .flatten();
        Some(PoiseNews {
            text: text("text")?,
            done: event.get("done")?.as_bool()?,
            by_binding: text("by")? == "binding",
            output: text("output")?,
            visible: event.get("visible")?.as_bool()?,
            layout,
        })
    }
}

/// Hear of news ([`super::poise_events::watch`]).
pub fn watch_news(then: impl Fn(PoiseNews) + 'static) -> Option<PoiseWatch> {
    watch(EVENT, PoiseNews::read, then)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn news(more: Value) -> Option<PoiseNews> {
        let mut event = json!({
            "topic": "layout", "text": "Dwindle", "done": true, "by": "binding",
            "workspace": "2", "output": "DP-1", "visible": true,
            "layout": "dwindle", "old": "manual", "container": null, "old_container": null,
        });
        for (key, value) in more.as_object().expect("an object") {
            event[key] = value.clone();
        }
        PoiseNews::read(&event)
    }

    #[test]
    fn a_layout_is_named_by_the_group_that_changed_or_the_workspace() {
        let whole = news(json!({})).expect("news");
        assert_eq!(whole.layout.as_deref(), Some("dwindle"));
        assert_eq!((whole.text.as_str(), whole.done), ("Dwindle", true));
        assert!(whole.by_binding && whole.visible && whole.output == "DP-1");
        let group = news(json!({"container": "tabbed", "layout": "manual"}));
        assert_eq!(group.expect("news").layout.as_deref(), Some("tabbed"));
    }

    #[test]
    fn a_topic_of_tomorrow_has_its_words_and_no_layout() {
        let other = news(
            json!({"topic": "zoom", "text": "Nothing to zoom", "done": false,
            "by": "command"}),
        );
        let other = other.expect("news");
        assert_eq!(
            (other.text.as_str(), other.layout),
            ("Nothing to zoom", None)
        );
        assert!(!other.done && !other.by_binding);
    }

    #[test]
    fn an_event_without_words_is_none() {
        assert_eq!(news(json!({"text": null})), None);
    }
}
