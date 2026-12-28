//! A module's page in the panel, and how each status looks there and in the
//! bar (`posture_modules`).
//!
//! What the state file says is data from somebody's script: every word goes
//! into a label as plain text, never as markup.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_modules::job::{Job, Log};
use posture_modules::{Command, Live, Status};
use posture_system::systemd::Verb;
use posture_ui::ui::{self, Kind, Text, Tone};

/// How a status looks: its tone, and the mark after the icon. The icon says
/// which module it is, so it stays; the mark gives each status a shape of its
/// own (docs/internals/BAR.md P3).
pub fn look(status: Status) -> (Tone, &'static str) {
    match status {
        Status::Idle => (Tone::Muted, ""),
        Status::Working => (Tone::Muted, "…"),
        Status::Ready => (Tone::Accent, "•"),
        Status::Warning => (Tone::Warning, "!"),
        Status::Failed => (Tone::Warning, "×"),
        Status::Unknown => (Tone::Faint, "?"),
        Status::Stopped => (Tone::Faint, "–"),
    }
}

/// The status in a word, and its colour on the page.
fn verdict(status: Status) -> (ui::Status, &'static str) {
    match status {
        Status::Idle => (ui::Status::Success, "All good"),
        Status::Working => (ui::Status::Neutral, "Working"),
        Status::Ready => (ui::Status::Neutral, "Ready"),
        Status::Warning => (ui::Status::Warning, "Needs a look"),
        Status::Failed => (ui::Status::Danger, "Failed"),
        Status::Unknown => (ui::Status::Neutral, "Unknown"),
        Status::Stopped => (ui::Status::Neutral, "Stopped"),
    }
}

/// The title and what the state says, for the icon's tooltip.
pub fn tooltip(live: &Live) -> String {
    let state = live.state();
    let said = if state.summary.is_empty() {
        verdict(state.status).1
    } else {
        &state.summary
    };
    format!("{}\n{said}", live.module.title)
}

struct Parts {
    live: Rc<Live>,
    verdict: gtk4::Label,
    summary: gtk4::Label,
    facts: gtk4::Box,
    lists: gtk4::Box,
    buttons: gtk4::Box,
    error: gtk4::Label,
    job: gtk4::Box,
    job_head: gtk4::Label,
    job_tail: gtk4::Label,
}

pub struct ModulePage {
    root: gtk4::Box,
    parts: Rc<Parts>,
}

/// A label for words of any length: it wraps, and can be copied.
fn words(size: Text, tone: Tone) -> gtk4::Label {
    let l = ui::text("", size, tone);
    l.set_wrap(true);
    l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    l.set_selectable(true);
    // Selectable labels take the focus otherwise, before the first button.
    l.set_focusable(false);
    l
}

/// A group of lines, the same distance from its edge as the rows beside it.
/// The second box takes the lines.
fn lines(step: usize) -> (gtk4::Box, gtk4::Box) {
    let group = ui::group(0);
    let inside = ui::vbox(step);
    ui::pad(&inside, 4);
    inside.set_margin_start(posture_tokens::space(5));
    inside.set_margin_end(posture_tokens::space(5));
    group.append(&inside);
    (group, inside)
}

impl ModulePage {
    pub fn new(live: &Rc<Live>) -> Self {
        let root = ui::vbox(4);

        let (head_group, head) = lines(3);
        let verdict = ui::status(ui::Status::Neutral, "");
        verdict.set_xalign(0.0);
        let summary = words(Text::Body, Tone::Fg);
        let buttons = ui::hbox(3);
        let error = words(Text::Caption, Tone::Danger);
        head.append(&verdict);
        head.append(&summary);
        head.append(&buttons);
        head.append(&error);
        root.append(&head_group);

        let job = ui::well();
        let inside = ui::vbox(2);
        ui::pad(&inside, 4);
        inside.set_margin_start(posture_tokens::space(5));
        inside.set_margin_end(posture_tokens::space(5));
        let job_head = ui::status(ui::Status::Neutral, "");
        job_head.set_xalign(0.0);
        let job_tail = words(Text::Caption, Tone::Muted);
        ui::set_mono(&job_tail, true);
        inside.append(&job_head);
        inside.append(&job_tail);
        job.append(&inside);
        root.append(&job);

        let facts = ui::group(1);
        facts.add_css_class("section-group");
        root.append(&facts);
        let lists = ui::vbox(4);
        root.append(&lists);

        let parts = Rc::new(Parts {
            live: live.clone(),
            verdict,
            summary,
            facts,
            lists,
            buttons,
            error,
            job,
            job_head,
            job_tail,
        });
        parts.error.set_visible(false);
        parts.draw_state();
        parts.draw_job();

        // Weak: the service outlives the page.
        let weak = Rc::downgrade(&parts);
        live.state_changes().watch(&root, move |_| {
            if let Some(parts) = weak.upgrade() {
                parts.draw_state();
            }
        });
        let weak = Rc::downgrade(&parts);
        live.job_changes().watch(&root, move |_| {
            if let Some(parts) = weak.upgrade() {
                parts.draw_job();
                parts.draw_buttons();
            }
        });
        let opened = live.clone();
        root.connect_map(move |_| opened.refresh());

        ModulePage { root, parts }
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// The first action, for the keyboard.
    pub fn first_action(&self) -> Option<gtk4::Widget> {
        self.parts
            .buttons
            .first_child()
            .filter(|b| b.is_sensitive())
    }
}

impl Parts {
    fn draw_state(self: &Rc<Self>) {
        let state = self.live.state();
        let (kind, word) = verdict(state.status);
        ui::set_status(&self.verdict, kind);
        self.verdict.set_label(&format!("\u{25cf} {word}"));
        self.summary.set_label(&state.summary);
        self.summary.set_visible(!state.summary.is_empty());

        ui::clear_children(&self.facts);
        self.facts.set_visible(!state.rows.is_empty());
        for (label, value) in &state.rows {
            let row = ui::row("", label, "");
            let value = gtk4::Label::builder()
                .label(value)
                .xalign(1.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .tooltip_text(value)
                .build();
            row.end.append(&value);
            self.facts.append(&row.root);
        }

        ui::clear_children(&self.lists);
        for list in &state.lists {
            let (group, inside) = lines(2);
            if !list.title.is_empty() {
                inside.append(&ui::heading(&list.title));
            }
            for item in &list.items {
                let line = ui::text(item, Text::Body, Tone::Muted);
                line.set_wrap(true);
                line.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                inside.append(&line);
            }
            self.lists.append(&group);
        }
        self.draw_buttons();
    }

    /// One button for each action there is now. While a command runs they
    /// wait: systemd would refuse a second one.
    fn draw_buttons(self: &Rc<Self>) {
        ui::clear_children(&self.buttons);
        let names = self.live.available();
        self.buttons.set_visible(!names.is_empty());
        let running = self.live.job().running();
        for (i, name) in names.into_iter().enumerate() {
            let action = &self.live.module.actions[name];
            // Stopping something is offered, never urged.
            let stops = matches!(action.command, Command::Units(_, Verb::Stop));
            let kind = if i == 0 && !stops {
                Kind::Primary
            } else {
                Kind::Secondary
            };
            let button = ui::button(&action.label, kind);
            button.set_sensitive(!running);
            let weak = Rc::downgrade(self);
            let act = move |button: &gtk4::Button| {
                if let Some(parts) = weak.upgrade() {
                    parts.act(name, button);
                }
            };
            match &action.confirm {
                Some(question) => ui::arm(&button, question, act),
                None => {
                    button.connect_clicked(act);
                }
            }
            self.buttons.append(&button);
        }
    }

    fn act(self: &Rc<Self>, name: &'static str, button: &gtk4::Button) {
        button.set_sensitive(false);
        self.error.set_visible(false);
        let weak = Rc::downgrade(self);
        self.live.act(name, move |result| {
            let Some(parts) = weak.upgrade() else {
                return;
            };
            if let Err(e) = result {
                parts.error.set_label(&e);
                parts.error.set_visible(true);
            }
            parts.draw_buttons();
        });
    }

    fn draw_job(&self) {
        let job = self.live.job();
        let label = |log: &Log| {
            let action = self.live.module.actions.get(&log.action);
            action.map_or_else(|| log.action.clone(), |a| a.label.clone())
        };
        let (kind, head, log) = match &job {
            Job::None => {
                self.job.set_visible(false);
                return;
            }
            Job::Running(log) => (
                ui::Status::Neutral,
                format!("{} is running", label(log)),
                log,
            ),
            Job::Done(log, 0) => (ui::Status::Success, format!("{} finished", label(log)), log),
            Job::Done(log, code) => (
                ui::Status::Danger,
                format!("{} failed (exit {code})", label(log)),
                log,
            ),
            Job::Lost(log) => (
                ui::Status::Warning,
                format!("{} was stopped", label(log)),
                log,
            ),
        };
        self.job.set_visible(true);
        ui::set_status(&self.job_head, kind);
        self.job_head.set_label(&format!("\u{25cf} {head}"));
        self.job_tail.set_label(&log.tail.join("\n"));
        self.job_tail.set_visible(!log.tail.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Status; 7] = [
        Status::Idle,
        Status::Working,
        Status::Ready,
        Status::Warning,
        Status::Failed,
        Status::Unknown,
        Status::Stopped,
    ];

    /// The bar has to read through a greyscale filter, and red there means
    /// "act now", which no module can claim.
    #[test]
    fn each_status_has_its_own_mark_and_none_is_red() {
        let marks: std::collections::HashSet<_> = ALL.iter().map(|s| look(*s).1).collect();
        assert_eq!(marks.len(), ALL.len());
        assert!(ALL.iter().all(|s| look(*s).0 != Tone::Danger));
    }

    #[test]
    fn a_page_shows_the_state_as_plain_text_and_is_freed() {
        posture_ui::gtk_test::run("module page", || {
            let dir = std::env::temp_dir().join(format!("posture-page-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("m.json");
            let text = serde_json::json!({
                "status": "ready", "summary": "<b>3</b> new & more",
                "rows": [{"label": "Built", "value": "today"}],
                "lists": [{"title": "New", "items": ["one"]}],
                "actions": ["go"]
            });
            std::fs::write(&file, text.to_string()).unwrap();
            let module = posture_modules::parse(
                "m",
                &serde_json::json!({
                    "version": 1, "id": "m", "title": "M", "state": { "file": file },
                    "actions": { "go": { "label": "Go", "start": "m.service" },
                                 "hidden": { "label": "No", "start": "m.service" } }
                })
                .to_string(),
            )
            .unwrap();
            let modules = posture_modules::Modules::start(Box::leak(Box::new([module])));
            let live = modules.iter().next().unwrap();
            let slots = || (live.state_changes().len(), live.job_changes().len());
            let before = slots();
            let page = ModulePage::new(live);
            assert_eq!(page.parts.summary.text(), "<b>3</b> new & more");
            assert_eq!(page.parts.buttons.observe_children().n_items(), 1);
            assert!(page.first_action().is_some());
            let root = page.root.clone();
            drop(page);
            posture_ui::gtk_test::assert_freed("module page", root);
            assert_eq!(slots(), before);
            std::fs::remove_dir_all(&dir).unwrap();
        });
    }
}
