//! What the compositor can do beyond sway, as it says itself.
//!
//! Poise answers `get_version` with `poise_features`, a list of names (its
//! docs/PANELS.md). A name is a promise that never changes its meaning, and
//! a name that is missing from a list is a no. Sway, SwayFX and an older
//! Poise send no list, which says nothing: what Posture did for them before
//! stays right. Versions are never compared.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

/// How long a start may wait for the answer. A compositor answers in less
/// than a millisecond; one that is stuck must not keep the shell away.
const PATIENCE: Duration = Duration::from_millis(500);

const BLUR_PROBE: &str = r#"layer_effects "posture-motion-probe" "blur enable""#;

/// The answer to one `get_version`, and what a compositor that sends no list
/// showed when it was asked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Features {
    names: Option<BTreeSet<String>>,
    blur: bool,
}

impl Features {
    /// The list promises `name`.
    pub fn has(&self, name: &str) -> bool {
        self.names
            .as_ref()
            .is_some_and(|names| names.contains(name))
    }

    /// There is a list: this is a Poise, and not sway.
    pub fn listed(&self) -> bool {
        self.names.is_some()
    }

    /// There is a list and `name` is not in it. Without a list nobody knows.
    pub fn denies(&self, name: &str) -> bool {
        self.names
            .as_ref()
            .is_some_and(|names| !names.contains(name))
    }

    /// The answer of a Poise that promises `names`, for tests.
    pub fn listing(names: &[&str]) -> Features {
        Features {
            names: Some(names.iter().map(|n| n.to_string()).collect()),
            blur: false,
        }
    }

    fn from_version(version: &serde_json::Value) -> Features {
        Features {
            names: version
                .get("poise_features")
                .and_then(serde_json::Value::as_array)
                .map(|names| {
                    let names = names.iter().filter_map(serde_json::Value::as_str);
                    names.map(str::to_string).collect()
                }),
            blur: false,
        }
    }

    /// It takes `layer_effects`, and so can blur what is behind a surface,
    /// though it has no list to say so in: SwayFX. A compositor with a list
    /// is never asked.
    pub fn blurs(&self) -> bool {
        self.blur
    }

    /// Ask one without a list whether it knows the command, on a namespace
    /// that no surface has: sway refuses a command it does not know.
    fn ask_about_blur(mut self, takes: impl FnOnce(&str) -> bool) -> Features {
        self.blur = !self.listed() && takes(BLUR_PROBE);
        self
    }
}

/// The last answer in this process. A compositor can be replaced by another
/// build while its clients stay, so whoever hears of a reload asks again.
static KNOWN: Mutex<Option<Features>> = Mutex::new(None);

/// The last answer, or `None` when nobody has asked or nothing answered.
pub fn known() -> Option<Features> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Ask, and wait for the answer. No answer leaves the last one standing.
pub fn ask_now() -> Option<Features> {
    match super::ipc::version_json(PATIENCE) {
        Ok(version) => {
            let features = Features::from_version(&version)
                .ask_about_blur(|probe| super::ipc::run_command_blocking(probe).is_ok());
            *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(features);
        }
        Err(e) => log::info!("{e}"),
    }
    known()
}

/// The last answer, or [`ask_now`]'s: for a worker thread.
pub fn known_or_ask() -> Option<Features> {
    known().or_else(ask_now)
}

/// Ask on a worker thread; `then` runs on the GTK thread.
pub fn ask(then: impl FnOnce(Option<Features>) + 'static) {
    crate::spawn::spawn_work(ask_now, then);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_promises_and_denies_and_no_list_does_neither() {
        let poise = Features::from_version(&serde_json::json!({
            "human_readable": "poise 0.9.0",
            "poise_features": ["layer_effects", "liquid_glass", "a name of tomorrow"],
        }));
        assert!(poise.has("liquid_glass") && !poise.denies("liquid_glass"));
        assert!(!poise.has("handoff") && poise.denies("handoff"));

        let sway = Features::from_version(&serde_json::json!({"human_readable": "1.12"}));
        assert!(!sway.has("liquid_glass") && !sway.denies("liquid_glass"));
    }

    /// SwayFX takes the command and sway does not, and neither has a list. One
    /// with a list has said what it can do.
    #[test]
    fn blur_is_asked_about_where_there_is_no_list() {
        let sway = || Features::from_version(&serde_json::json!({"human_readable": "1.12"}));
        assert!(sway().ask_about_blur(|probe| probe == BLUR_PROBE).blurs());
        assert!(!sway().ask_about_blur(|_| false).blurs());
        let poise = Features::listing(&["layer_effects"]);
        let poise = poise.ask_about_blur(|_| panic!("a compositor with a list was asked"));
        assert!(!poise.blurs());
    }

    #[test]
    fn only_a_list_says_that_this_is_poise() {
        let from = |v| Features::from_version(&v).listed();
        assert!(from(serde_json::json!({ "poise_features": [] })));
        assert!(!from(serde_json::json!({ "human_readable": "1.11" })));
    }
}
