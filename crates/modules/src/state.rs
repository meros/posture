//! The state of a module, as its file says it. The file is data from any
//! script: it is cut to size, its control characters go, and nothing in it is
//! run or read as markup.

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::describe::read_capped;

const MAX_BYTES: u64 = 64 * 1024;
const MAX_TEXT: usize = 300;
const MAX_ROWS: usize = 20;
const MAX_LISTS: usize = 5;
const MAX_ITEMS: usize = 50;
const MAX_ACTIONS: usize = 8;

/// How things are. The list is closed, so that Posture can give each its
/// colour and its shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Nothing to say. The icon hides, unless the description keeps it.
    Idle,
    Working,
    /// Something waits for the user.
    Ready,
    Warning,
    Failed,
    #[default]
    Unknown,
    /// A systemd unit that does not run. A file cannot say it.
    Stopped,
}

impl Status {
    /// The names a state file may use.
    pub const NAMES: [(&'static str, Status); 6] = [
        ("idle", Status::Idle),
        ("working", Status::Working),
        ("ready", Status::Ready),
        ("warning", Status::Warning),
        ("failed", Status::Failed),
        ("unknown", Status::Unknown),
    ];
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub status: Status,
    pub summary: String,
    /// Label and value.
    pub rows: Vec<(String, String)>,
    pub lists: Vec<List>,
    /// The actions that can be taken now, by name, in the order to show.
    pub actions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub title: String,
    pub items: Vec<String>,
}

/// One line of plain text, at most [`MAX_TEXT`] characters.
fn line(value: Option<&Value>) -> String {
    let text = match value {
        Some(Value::String(s)) => s.clone(),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => v.to_string(),
        _ => return String::new(),
    };
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = text.trim();
    if text.chars().count() <= MAX_TEXT {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(MAX_TEXT - 1).collect();
    cut.push('…');
    cut
}

fn items(value: Option<&Value>, max: usize) -> impl Iterator<Item = &Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(max)
}

fn lines(value: Option<&Value>, max: usize) -> Vec<String> {
    items(value, max)
        .map(|v| line(Some(v)))
        .filter(|s| !s.is_empty())
        .collect()
}

impl State {
    fn unknown(summary: impl Into<String>) -> State {
        State {
            summary: summary.into(),
            ..State::default()
        }
    }

    /// `text` as a state. Only `status` has to be there, and it has to be one
    /// of [`Status::NAMES`]; fields this build does not know are passed over.
    pub fn parse(text: &str) -> Result<State, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let name = value
            .get("status")
            .and_then(Value::as_str)
            .ok_or("no status")?;
        let status = Status::NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, s)| *s)
            .ok_or_else(|| format!("no status is called {name:?}"))?;
        Ok(State {
            status,
            summary: line(value.get("summary")),
            rows: items(value.get("rows"), MAX_ROWS)
                .map(|r| (line(r.get("label")), line(r.get("value"))))
                .filter(|(label, _)| !label.is_empty())
                .collect(),
            lists: items(value.get("lists"), MAX_LISTS)
                .map(|l| List {
                    title: line(l.get("title")),
                    items: lines(l.get("items"), MAX_ITEMS),
                })
                .filter(|l| !l.items.is_empty())
                .collect(),
            actions: lines(value.get("actions"), MAX_ACTIONS),
        })
    }

    /// The state in the file at `path`, and when it was written.
    pub(crate) fn read(id: &str, path: &Path) -> (State, Option<SystemTime>) {
        let at = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if at.is_none() {
            return (State::unknown("Nothing has been reported yet."), None);
        }
        let read = read_capped(path, MAX_BYTES)
            .map_err(|e| e.to_string())
            .and_then(|text| State::parse(&text));
        match read {
            Ok(state) => (state, at),
            Err(e) => {
                log::warn!("module {id}: {}: {e}", path.display());
                (State::unknown("The last report could not be read."), None)
            }
        }
    }

    /// The state `age` after it was written, when it may be `limit` old. One
    /// that already says something is wrong stays as it is.
    pub(crate) fn aged(mut self, age: Duration, limit: Duration) -> State {
        let calm = matches!(self.status, Status::Idle | Status::Working | Status::Ready);
        if calm && age >= limit {
            self.status = Status::Warning;
            let ago =
                posture_base_core::fmt::ago(age.as_secs(), posture_base_core::fmt::Ago::Rounded);
            self.summary = format!("The last report is from {ago}. {}", self.summary)
                .trim()
                .to_string();
        }
        self
    }

    /// The state of a unit, from its `LoadState` and `ActiveState`.
    pub(crate) fn of_unit(name: &str, load: &str, active: &str) -> State {
        let (status, summary) = match (load, active) {
            ("not-found", _) => (
                Status::Unknown,
                format!("There is no {name} on this computer."),
            ),
            (_, "active" | "reloading" | "refreshing") => (Status::Idle, "Running.".into()),
            (_, "activating") => (Status::Working, "Starting.".into()),
            (_, "deactivating") => (Status::Working, "Stopping.".into()),
            (_, "failed") => (
                Status::Failed,
                format!("Failed. journalctl -u {name} says why."),
            ),
            (_, "inactive") => (Status::Stopped, "Stopped.".into()),
            _ => (Status::Unknown, "systemd did not answer.".into()),
        };
        State {
            status,
            summary,
            ..State::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_state_is_read_in_order() {
        let s = State::parse(
            r#"{"status": "ready", "summary": "3 new", "later": 1,
                "rows": [{"label": "Built", "value": "today"}, {"label": "Jobs", "value": 2}],
                "lists": [{"title": "New", "items": ["b", "a"]}, {"title": "Empty", "items": []}],
                "actions": ["later", "apply"]}"#,
        )
        .unwrap();
        assert_eq!(s.status, Status::Ready);
        assert_eq!(s.rows[1], ("Jobs".into(), "2".into()));
        assert_eq!(s.lists.len(), 1, "an empty list is no list");
        assert_eq!(s.lists[0].items, ["b", "a"]);
        assert_eq!(s.actions, ["later", "apply"]);
    }

    #[test]
    fn every_name_is_read_and_no_other() {
        for (name, status) in Status::NAMES {
            let s = State::parse(&format!(r#"{{"status":"{name}"}}"#)).unwrap();
            assert_eq!(s.status, status);
        }
        for wrong in [
            "",
            "[]",
            "{}",
            r#"{"status":"stopped"}"#,
            r#"{"status":"Ready"}"#,
            r#"{"status":3}"#,
        ] {
            assert!(State::parse(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn text_is_one_line_and_everything_has_a_limit() {
        let long = "å".repeat(5000);
        let s = State::parse(
            &serde_json::json!({
                "status": "idle",
                "summary": "one\ntwo\u{1b}[1m",
                "rows": vec![serde_json::json!({"label": long, "value": [1]}); 100],
                "lists": vec![serde_json::json!({"items": vec!["x"; 500]}); 100],
                "actions": vec!["a"; 100],
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(s.summary, "one two [1m");
        assert_eq!(s.rows.len(), MAX_ROWS);
        assert_eq!(s.rows[0].0.chars().count(), MAX_TEXT);
        assert_eq!(s.rows[0].1, "");
        assert_eq!(
            (s.lists.len(), s.lists[0].items.len()),
            (MAX_LISTS, MAX_ITEMS)
        );
        assert_eq!(s.actions.len(), MAX_ACTIONS);
    }

    #[test]
    fn an_old_state_is_a_warning_that_keeps_its_words() {
        let hour = Duration::from_secs(3600);
        let state = |status| State {
            status,
            summary: "All well.".into(),
            ..State::default()
        };
        assert_eq!(
            state(Status::Idle).aged(hour / 2, hour),
            state(Status::Idle)
        );
        let old = state(Status::Idle).aged(2 * hour, hour);
        assert_eq!(old.status, Status::Warning);
        assert!(old.summary.contains("All well."), "{}", old.summary);
        assert_eq!(
            state(Status::Failed).aged(2 * hour, hour),
            state(Status::Failed)
        );
    }

    #[test]
    fn a_unit_has_a_status_for_each_of_its_states() {
        let of = |load, active| State::of_unit("x.service", load, active).status;
        assert_eq!(of("loaded", "active"), Status::Idle);
        assert_eq!(of("loaded", "activating"), Status::Working);
        assert_eq!(of("loaded", "inactive"), Status::Stopped);
        assert_eq!(of("loaded", "failed"), Status::Failed);
        assert_eq!(of("not-found", "inactive"), Status::Unknown);
        assert_eq!(of("", ""), Status::Unknown);
    }

    #[test]
    fn a_missing_or_strange_file_is_unknown() {
        let dir = std::env::temp_dir();
        let (state, at) = State::read("m", &dir.join("posture-no-such-state.json"));
        assert_eq!((state.status, at), (Status::Unknown, None));
        // A directory: read_capped refuses it before opening.
        assert_eq!(State::read("m", &dir).0.status, Status::Unknown);
    }
}
