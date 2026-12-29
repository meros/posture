//! What Poise writes below a workspace in its overview and its switcher.
//!
//! Poise knows a workspace by its name in the config ("2:web") and would
//! write that. This tells it what the bar says instead, the name from the
//! settings (`names.workspaces`) and the one somebody saved, with `poise_workspace_title`.
//!
//! Poise keeps a title with the workspace itself: it stays through a rename
//! and goes when the workspace does. So what was said is remembered by the
//! workspace's id and not by its name.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use posture_base_core::sway::features::{self, Features};
use posture_base_core::sway::ipc::{OrderedQueue, SwayService, WorkspaceInfo};
use posture_base_core::sway::workspace::{label, quoted};

use crate::store;

/// Workspace id → the title it has in Poise, empty for none.
type Said = BTreeMap<i64, String>;

struct Titles {
    sway: Rc<SwayService>,
    /// The compositor takes titles.
    takes: Cell<bool>,
    said: RefCell<Said>,
    /// One after the other: a rename can follow a title at once.
    queue: OrderedQueue,
}

/// Keep the titles in Poise up to date, for as long as the process lives.
pub fn tell(sway: &Rc<SwayService>) {
    let titles = Rc::new(Titles {
        sway: sway.clone(),
        takes: Cell::new(false),
        said: RefCell::default(),
        queue: OrderedQueue::new("workspace-titles"),
    });
    let reloads = Cell::new(None);
    let this = titles.clone();
    let on_sway = move || {
        // After a reload it can be another compositor, which knows no titles.
        let now = this.sway.snapshot().reloads;
        if reloads.replace(Some(now)) != Some(now) {
            this.meet();
        } else {
            this.update();
        }
    };
    on_sway();
    sway.changes().forever(on_sway);
    store::watch_forever(move || titles.update());
}

impl Titles {
    fn meet(self: &Rc<Self>) {
        self.takes.set(false);
        let this = self.clone();
        features::ask(move |answer| {
            // Older than Poise's list of features, so not a name in it.
            this.takes
                .set(answer.as_ref().is_some_and(Features::listed));
            this.said.borrow_mut().clear();
            this.update();
        });
    }

    fn update(&self) {
        if self.takes.get() {
            let workspaces = self.sway.snapshot().workspaces;
            let mut said = self.said.borrow_mut();
            self.queue
                .run_commands(commands(&mut said, &workspaces, store::name_of));
        }
    }
}

/// What to tell about `workspaces`, given what was said, which is then that.
fn commands(
    said: &mut Said,
    workspaces: &[WorkspaceInfo],
    saved: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut commands = Vec::new();
    let mut now = Said::new();
    for ws in workspaces {
        let title = title(ws, saved(&ws.name)).unwrap_or_default();
        let before = said.get(&ws.id).map_or("", String::as_str);
        if before != title {
            commands.push(format!(
                "poise_workspace_title {} {}",
                quoted(&ws.name),
                quoted(&title)
            ));
        }
        now.insert(ws.id, title);
    }
    *said = now;
    commands
}

/// What the bar calls `ws`, or `None` when that is only its name: Poise has
/// that itself, and leaves a number out that is on the key beside it.
fn title(ws: &WorkspaceInfo, saved: Option<String>) -> Option<String> {
    let mark = label(&ws.name);
    match saved {
        Some(saved) => Some(format!("{mark} {saved}")),
        None => (mark != ws.name).then_some(mark),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: i64, num: i32, name: &str) -> WorkspaceInfo {
        WorkspaceInfo {
            id,
            num,
            name: name.into(),
            output: "DP-1".into(),
            focused: false,
            urgent: false,
            visible: false,
        }
    }

    const NONE: fn(&str) -> Option<String> = |_| None;

    /// Names no other test asks for: they share the process.
    fn named() {
        posture_base_core::sway::workspace::set_names(BTreeMap::from([
            ("2:web".to_string(), "Web".to_string()),
            ("5:chat".to_string(), "Chat".to_string()),
        ]));
    }

    #[test]
    fn a_title_is_what_the_bar_says_and_is_told_once() {
        named();
        let mut said = Said::new();
        let all = [ws(1, 2, "2:web"), ws(2, 33, "33:mail"), ws(3, 3, "3")];
        assert_eq!(
            commands(&mut said, &all, NONE),
            ["poise_workspace_title \"2:web\" \"Web\""]
        );
        assert!(commands(&mut said, &all, NONE).is_empty());
    }

    #[test]
    fn a_saved_name_follows_the_label_and_goes_again() {
        named();
        let mut said = Said::new();
        let all = [ws(1, 2, "2:web"), ws(3, 3, "3")];
        let saved = |_: &str| Some("Tax; \"2026\"".to_string());
        assert_eq!(
            commands(&mut said, &all, saved),
            [
                r#"poise_workspace_title "2:web" "Web Tax; \"2026\"""#,
                r#"poise_workspace_title "3" "3 Tax; \"2026\"""#,
            ]
        );
        assert_eq!(
            commands(&mut said, &all, NONE),
            [
                "poise_workspace_title \"2:web\" \"Web\"",
                "poise_workspace_title \"3\" \"\"",
            ]
        );
    }

    #[test]
    fn a_rename_and_a_workspace_that_came_back_are_told() {
        named();
        let mut said = Said::new();
        commands(&mut said, &[ws(1, 2, "2:web")], NONE);
        assert_eq!(
            commands(&mut said, &[ws(1, 99, "99:spare")], NONE),
            ["poise_workspace_title \"99:spare\" \"\""]
        );
        assert_eq!(
            commands(&mut said, &[ws(1, 5, "5:chat")], NONE),
            ["poise_workspace_title \"5:chat\" \"Chat\""]
        );
        assert_eq!(
            commands(&mut said, &[ws(7, 5, "5:chat")], NONE),
            ["poise_workspace_title \"5:chat\" \"Chat\""]
        );
    }
}
