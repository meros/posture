//! The command line (`>`): completing what is typed, earlier commands, and
//! what a command that runs here writes.
//!
//! The list under the field is about the word at the cursor. It follows the
//! typing by itself; Tab writes what all of its rows have in common, and
//! after that goes through them. Nothing here reads a disk: the answers come
//! from `posture_launcher::complete`, on a worker.
//!
//! `Enter` hands the command to the compositor and closes the Helm.
//! `Ctrl+Enter` runs it here ([`CommandStream`]); editing the line, Escape,
//! `Ctrl+C` and closing the Helm end it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::accessible::Relation;
use gtk4::prelude::*;

use posture_base_core::spawn::Timeout;
use posture_launcher::complete::{Answer, Completer, Edit, Kind};
use posture_launcher::{CommandEvent, CommandStream, StreamKind};
use posture_ui::ui::{self, QuakeCurtainCard, QuakeRow, QuakeStatus, SpatialStage, Viewfinder};

use crate::geometry::StageGeometry;

/// Earlier commands kept, in memory only: a command line can hold a secret.
const MAX_HISTORY: usize = 50;

/// Lines of output kept, so that fast output stays within a frame.
const MAX_BUFFER_LINES: i32 = 600;

/// The list of the line before stands this long while no answer comes.
const STALE: Duration = Duration::from_millis(150);

/// Tab goes on with the files when the program has said nothing for this long.
const PROGRAM: Duration = Duration::from_millis(150);

/// An answer that will say what its links lead to waits this long for that.
const LINKS: Duration = Duration::from_millis(40);

const FOLDER: &str = "󰉋";
const FILE: &str = "󰈔";
const VARIABLE: &str = "󰫧";
const EARLIER: &str = "󰋚";
const ARGUMENT: &str = "󰘍";

thread_local! {
    static HISTORY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Put `cmd` first among the earlier commands.
fn record_history(cmd: &str) {
    if cmd.is_empty() {
        return;
    }
    HISTORY.with_borrow_mut(|h| {
        h.retain(|earlier| earlier != cmd);
        h.insert(0, cmd.to_string());
        h.truncate(MAX_HISTORY);
    });
}

/// The earlier commands that go on from `line`, the last one first.
fn earlier(line: &str) -> Vec<String> {
    HISTORY.with_borrow(|h| {
        h.iter()
            .filter(|cmd| cmd.starts_with(line) && *cmd != line)
            .cloned()
            .collect()
    })
}

/// Where the command begins in the field's text: after the `>`.
fn command_at(text: &str) -> Option<usize> {
    let at = text.len() - text.trim_start().len();
    let rest = text[at..].strip_prefix('>')?;
    Some(text.len() - rest.trim_start().len())
}

/// The command of a line, without the spaces around it. One that is escaped
/// (`cat my\ `) is part of the last word.
fn command_of(line: &str) -> &str {
    let line = line.trim_start();
    let end = line.trim_end();
    let bars = end.len() - end.trim_end_matches('\\').len();
    if bars % 2 == 1 && end.len() < line.len() {
        &line[..end.len() + 1]
    } else {
        end
    }
}

/// What the rows are.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Rows {
    /// Earlier commands.
    Earlier(Vec<String>),
    /// The matches of the answer.
    Matches,
}

/// The line, without the `>`, and the cursor in it, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Line {
    text: String,
    cursor: usize,
}

struct QuakeInner {
    card: QuakeCurtainCard,
    stage: glib::WeakRef<SpatialStage>,
    entry: glib::WeakRef<gtk4::SearchEntry>,
    viewfinder: Viewfinder,
    on_hide: Rc<dyn Fn()>,
    visible: Cell<bool>,
    completer: Completer,
    /// The line the card is about.
    line: RefCell<Line>,
    /// The answer for it, when it is there.
    answer: RefCell<Option<Answer>>,
    stale: Timeout,
    rows: RefCell<Rows>,
    /// The widgets, of which the first [`QuakeInner::shown`] have a row.
    widgets: RefCell<Vec<QuakeRow>>,
    shown: Cell<usize>,
    /// The row that Enter takes.
    chosen: Cell<Option<usize>>,
    /// Tab came before the answer.
    tab_waits: Cell<bool>,
    /// The program of this line has been asked for its words.
    asked: Cell<bool>,
    /// Goes on with Tab when it does not answer.
    program: Timeout,
    /// Tab waits for the program.
    program_waits: Cell<bool>,
    /// Escape closed the list of this line.
    closed: Cell<bool>,
    /// The grey text, and whether it is an earlier command.
    ghost: RefCell<Option<(String, bool)>>,
    /// Which earlier command the arrows have put in the line.
    browsing: Cell<Option<usize>>,
    /// The line is being changed from here: it is read once, after.
    editing: Cell<bool>,
    /// A look at the line is due, for a cursor that moved.
    due: Cell<bool>,
    stream: RefCell<Option<CommandStream>>,
    stream_gen: Cell<u64>,
    has_output: Cell<bool>,
    /// The output stands in the place of the list.
    output: Cell<bool>,
}

/// Controller for `Phase::QuakeCurtain`.
#[derive(Clone)]
pub struct QuakeCurtain {
    inner: Rc<QuakeInner>,
}

impl QuakeCurtain {
    pub fn new(
        stage: &SpatialStage,
        entry: &gtk4::SearchEntry,
        viewfinder: Viewfinder,
        on_hide: Rc<dyn Fn()>,
    ) -> Self {
        let card = ui::quake_curtain();
        card.root.set_visible(false);

        let inner = Rc::new(QuakeInner {
            card: card.clone(),
            stage: stage.downgrade(),
            entry: entry.downgrade(),
            viewfinder,
            on_hide,
            visible: Cell::new(false),
            completer: Completer::default(),
            line: RefCell::default(),
            answer: RefCell::default(),
            stale: Timeout::new(),
            rows: RefCell::new(Rows::Matches),
            widgets: RefCell::default(),
            shown: Cell::new(0),
            chosen: Cell::new(None),
            tab_waits: Cell::new(false),
            asked: Cell::new(false),
            program: Timeout::new(),
            program_waits: Cell::new(false),
            closed: Cell::new(false),
            ghost: RefCell::default(),
            browsing: Cell::new(None),
            editing: Cell::new(false),
            due: Cell::new(false),
            stream: RefCell::default(),
            stream_gen: Cell::new(0),
            has_output: Cell::new(false),
            output: Cell::new(false),
        });

        let weak = Rc::downgrade(&inner);
        card.root.connect_map(move |_| {
            if let Some(inner) = weak.upgrade() {
                ui::refresh_quake_tag_colors(&inner.card);
            }
        });
        // The cursor can move without a change to the text.
        let weak = Rc::downgrade(&inner);
        entry.connect_cursor_position_notify(move |_| {
            let Some(inner) = weak.upgrade().filter(|i| i.visible.get()) else {
                return;
            };
            if inner.due.replace(true) {
                return;
            }
            let weak = Rc::downgrade(&inner);
            glib::idle_add_local_once(move || {
                if let Some(inner) = weak.upgrade()
                    && inner.due.replace(false)
                    && inner.visible.get()
                {
                    QuakeCurtain { inner }.follow();
                }
            });
        });

        Self { inner }
    }

    /// Mount the card BEFORE `#viewfinder`, so that the field stands over the
    /// card's header and gets the pointer.
    pub fn mount(&self, stage: &SpatialStage, initial: StageGeometry) {
        stage.add(&self.inner.card.root, initial.quake_curtain);
    }

    pub fn set_visible(&self, visible: bool, geom: StageGeometry, animate: bool) {
        let was_visible = self.inner.visible.replace(visible);
        if !visible {
            if !was_visible {
                return;
            }
            self.cancel_stream();
            self.clear();
            self.inner.card.root.set_visible(false);
            return;
        }

        let Some(stage) = self.inner.stage.upgrade() else {
            return;
        };
        self.inner.card.list.set_size_request(geom.quake_list_w, -1);
        ui::refresh_quake_tag_colors(&self.inner.card);
        self.inner.card.root.set_visible(true);
        if !was_visible {
            self.inner.completer.warm();
            self.look();
        }
        if animate {
            stage.animate_to(&self.inner.card.root, geom.quake_curtain);
        } else {
            stage.set_pose(&self.inner.card.root, geom.quake_curtain);
        }
    }

    /// Follow the field, whose text or cursor may have changed.
    pub fn follow(&self) {
        if self.inner.editing.get() || !self.inner.visible.get() {
            return;
        }
        let Some(line) = self.read_line() else { return };
        let changed = {
            let before = self.inner.line.borrow();
            if *before == line {
                return;
            }
            before.text != line.text
        };
        // Moving the cursor leaves a command and its output alone.
        if !changed && self.inner.output.get() {
            *self.inner.line.borrow_mut() = line;
            return;
        }
        if changed {
            self.cancel_stream();
        }
        self.look();
    }

    /// The line as the field has it now.
    fn read_line(&self) -> Option<Line> {
        let entry = self.inner.entry.upgrade()?;
        let text = entry.text();
        let at = command_at(&text)?;
        let position = usize::try_from(entry.position()).unwrap_or(0);
        let cursor = text
            .char_indices()
            .nth(position)
            .map_or(text.len(), |(byte, _)| byte);
        Some(Line {
            text: text[at..].to_string(),
            cursor: cursor.saturating_sub(at),
        })
    }

    /// Look at the line afresh, and ask what completes it.
    fn look(&self) {
        let inner = &self.inner;
        let line = self.read_line().unwrap_or_default();
        self.keep_ghost(&line);
        *inner.line.borrow_mut() = line.clone();
        *inner.answer.borrow_mut() = None;
        self.choose(None);
        inner.tab_waits.set(false);
        inner.asked.set(false);
        inner.program.cancel();
        inner.program_waits.set(false);
        inner.closed.set(false);
        inner.output.set(false);
        ui::show_quake_output(&inner.card, false);
        ui::set_quake_status(&inner.card, QuakeStatus::Idle, "");
        let still_browsing = inner.browsing.get().is_some_and(|i| {
            HISTORY.with_borrow(|h| h.get(i).is_some_and(|cmd| *cmd == line.text))
        });
        if !still_browsing {
            inner.browsing.set(None);
        }

        if line.text.trim().is_empty() {
            inner.completer.rest();
            inner.stale.cancel();
            self.show(Rows::Earlier(earlier("")));
            return;
        }
        self.sync_keys();
        {
            let weak = Rc::downgrade(inner);
            inner.stale.arm(STALE, move || {
                if let Some(inner) = weak.upgrade() {
                    QuakeCurtain { inner }.show_earlier();
                }
            });
        }
        let answers = inner.completer.ask(&line.text, line.cursor);
        let weak = Rc::downgrade(inner);
        glib::spawn_future_local(async move {
            while let Ok(mut answer) = answers.recv().await {
                if answer.more
                    && let Ok(Ok(whole)) = glib::future_with_timeout(LINKS, answers.recv()).await
                {
                    answer = whole;
                }
                let Some(inner) = weak.upgrade() else { return };
                if inner.line.borrow().text != answer.line
                    || inner.line.borrow().cursor != answer.cursor
                    || inner.output.get()
                {
                    return;
                }
                QuakeCurtain { inner }.take_answer(answer);
            }
        });
    }

    fn take_answer(&self, answer: Answer) {
        let inner = &self.inner;
        inner.stale.cancel();
        let chosen = inner.chosen.get();
        *inner.answer.borrow_mut() = Some(answer);
        if inner.tab_waits.take() {
            self.complete(true);
            return;
        }
        if inner.closed.get() {
            return;
        }
        let (none, quiet) = self.with_answer(|a| (a.list.is_empty(), a.quiet));
        if none || (quiet && chosen.is_none()) {
            self.show_earlier();
        } else {
            self.show(Rows::Matches);
        }
        // The same names again, with the links followed.
        self.choose(chosen);
    }

    fn with_answer<T: Default>(&self, f: impl FnOnce(&Answer) -> T) -> T {
        self.inner
            .answer
            .borrow()
            .as_ref()
            .map(f)
            .unwrap_or_default()
    }

    /// No list for the word: the earlier commands that begin as the line does.
    fn show_earlier(&self) {
        let line = self.inner.line.borrow().text.clone();
        self.show(Rows::Earlier(earlier(&line)));
    }

    /// Put `rows` in the list.
    fn show(&self, rows: Rows) {
        let inner = &self.inner;
        // (glyph, name, characters typed, kind, note)
        let items: Vec<(&str, String, usize, &str, String)> = match &rows {
            Rows::Earlier(cmds) => {
                let typed = inner.line.borrow().text.chars().count();
                cmds.iter()
                    .map(|cmd| {
                        (
                            EARLIER,
                            cmd.clone(),
                            typed,
                            "earlier command",
                            String::new(),
                        )
                    })
                    .collect()
            }
            Rows::Matches => self.with_answer(|a| {
                let item = |m: &posture_launcher::complete::Match| {
                    let (glyph, kind) = match m.kind {
                        Kind::Program => (ui::icons::TERMINAL, "command"),
                        Kind::Folder => (FOLDER, "folder"),
                        Kind::File => (FILE, "file"),
                        Kind::Variable => (VARIABLE, "variable"),
                        Kind::Argument if m.shown.starts_with('-') => (ARGUMENT, "option"),
                        Kind::Argument => (ARGUMENT, "argument"),
                    };
                    (glyph, m.shown.clone(), a.typed, kind, m.note.clone())
                };
                a.list.iter().map(item).collect()
            }),
        };
        let mut widgets = inner.widgets.borrow_mut();
        while widgets.len() < items.len() {
            let row = ui::quake_row(widgets.len() + 1);
            self.wire_click(&row, widgets.len());
            inner.card.list.append(&row.root);
            widgets.push(row);
        }
        for (i, widget) in widgets.iter().enumerate() {
            widget.root.set_visible(i < items.len());
        }
        for (widget, (glyph, name, typed, kind, note)) in widgets.iter().zip(&items) {
            ui::set_quake_row(widget, glyph, name, *typed, kind, note);
        }
        drop(widgets);
        inner.shown.set(items.len());
        *inner.rows.borrow_mut() = rows;
        self.choose(None);
        inner.card.list_scroller.vadjustment().set_value(0.0);
        let note = items.is_empty().then(|| {
            if inner.line.borrow().text.trim().is_empty() {
                "Type a command. It runs in your home folder."
            } else {
                ""
            }
        });
        ui::set_quake_note(&inner.card, note);
    }

    fn wire_click(&self, row: &QuakeRow, index: usize) {
        let click = gtk4::GestureClick::new();
        let weak = Rc::downgrade(&self.inner);
        click.connect_released(move |_, _, _, _| {
            if let Some(inner) = weak.upgrade() {
                QuakeCurtain { inner }.select_row(index);
            }
        });
        row.root.add_controller(click);
    }

    // ── Choosing ────────────────────────────────────────────────────────────

    /// Make row `index` the one that Enter takes.
    fn choose(&self, index: Option<usize>) {
        let inner = &self.inner;
        let index = index.filter(|i| *i < inner.shown.get());
        let before = inner.chosen.replace(index);
        let widgets = inner.widgets.borrow();
        if before != index {
            if let Some(row) = before.and_then(|i| widgets.get(i)) {
                ui::set_quake_row_chosen(row, false);
            }
            // The focus stays in the field; a screen reader follows the row.
            let field = inner.entry.upgrade().and_then(|e| e.delegate());
            let field = field.and_downcast::<gtk4::Text>();
            match (index.and_then(|i| widgets.get(i)), field) {
                (Some(row), Some(field)) => {
                    ui::set_quake_row_chosen(row, true);
                    field.update_relation(&[Relation::ActiveDescendant(row.root.upcast_ref())]);
                    self.scroll_to(row);
                }
                (None, Some(field)) => {
                    field.reset_relation(gtk4::AccessibleRelation::ActiveDescendant);
                }
                _ => {}
            }
        }
        drop(widgets);
        self.sync_ghost();
        self.sync_keys();
    }

    fn scroll_to(&self, row: &QuakeRow) {
        let card = &self.inner.card;
        let Some(bounds) = row.root.compute_bounds(&card.list) else {
            return;
        };
        let (top, height) = (f64::from(bounds.y()), f64::from(bounds.height()));
        // Clear of the fade at the list's edges.
        card.list_scroller
            .vadjustment()
            .clamp_page(top - height, top + 2.0 * height);
    }

    /// One row down or up. `around`: from the last to the first.
    fn step(&self, down: bool, around: bool) {
        let count = self.inner.shown.get();
        if count == 0 {
            return;
        }
        let next = match (self.inner.chosen.get(), down) {
            (None, true) => Some(0),
            (None, false) => around.then_some(count - 1),
            (Some(i), true) if i + 1 < count => Some(i + 1),
            (Some(_), true) => Some(if around { 0 } else { count - 1 }),
            (Some(0), false) => around.then_some(count - 1),
            (Some(i), false) => Some(i - 1),
        };
        self.choose(next);
    }

    /// Tab: write what the matches have in common, else go to the next one.
    /// Shift+Tab goes to the one before.
    pub fn complete(&self, forward: bool) {
        let inner = &self.inner;
        if inner.output.get() {
            // The list again, over what the command wrote.
            self.cancel_stream();
            self.look();
        }
        let empty = inner.line.borrow().text.trim().is_empty();
        if inner.chosen.get().is_some() || empty {
            self.step(forward, true);
            return;
        }
        if inner.answer.borrow().is_none() {
            inner.tab_waits.set(forward);
            return;
        }
        if inner.program_waits.get() || self.ask_program(forward) {
            return;
        }
        if forward && let Some(edit) = self.with_answer(|a| a.common.clone()) {
            self.apply(&edit);
            return;
        }
        self.open_list();
        self.step(forward, true);
    }

    /// Tab where the program may know the word: ask it, once for each line.
    /// Says whether Tab waits for that.
    fn ask_program(&self, forward: bool) -> bool {
        let inner = &self.inner;
        let line = inner.line.borrow().clone();
        // A path with matches is a path.
        let is_path = self.with_answer(|a| {
            let word = line.text[..line.cursor].rsplit(' ').next();
            !a.list.is_empty() && word.is_some_and(|w| w.contains('/'))
        });
        if is_path || !self.with_answer(|a| a.can_ask) || inner.asked.replace(true) {
            return false;
        }
        inner.program_waits.set(true);
        let weak = Rc::downgrade(inner);
        inner.program.arm(PROGRAM, move || {
            if let Some(inner) = weak.upgrade()
                && inner.program_waits.take()
            {
                QuakeCurtain { inner }.complete(forward);
            }
        });
        let answers = inner.completer.ask_program(&line.text, line.cursor);
        let weak = Rc::downgrade(inner);
        glib::spawn_future_local(async move {
            let answer = answers.recv().await;
            let Some(inner) = weak.upgrade() else { return };
            // Another line has asked, or will, for itself.
            if *inner.line.borrow() != line || !inner.asked.get() || inner.output.get() {
                return;
            }
            let quake = QuakeCurtain { inner };
            let inner = &quake.inner;
            inner.program.cancel();
            let waits = inner.program_waits.take();
            // Late, it does not take a row from under the keys.
            if let Ok(answer) = answer
                && !answer.list.is_empty()
                && inner.chosen.get().is_none()
                && (waits || !inner.closed.get())
            {
                *inner.answer.borrow_mut() = Some(answer);
                inner.closed.set(false);
                quake.show(Rows::Matches);
            }
            if waits {
                quake.complete(forward);
            }
        });
        true
    }

    /// Show the matches, also where they wait to be asked for.
    fn open_list(&self) {
        self.inner.closed.set(false);
        if !self.with_answer(|a| a.list.is_empty())
            && (*self.inner.rows.borrow() != Rows::Matches || self.inner.shown.get() == 0)
            && self.inner.answer.borrow().is_some()
        {
            self.show(Rows::Matches);
        }
    }

    /// Down and Up: along the list. On an empty line Up brings back the
    /// command before, as in a shell, and Down the one after it.
    pub fn arrow(&self, down: bool) {
        let inner = &self.inner;
        if inner.output.get() {
            return;
        }
        let empty = inner.line.borrow().text.is_empty();
        let next = match (inner.browsing.get(), down) {
            _ if inner.chosen.get().is_some() => None,
            (None, false) if empty => Some(Some(0)),
            (Some(i), false) => Some(Some(i + 1)),
            (Some(0), true) => Some(None),
            (Some(i), true) => Some(Some(i - 1)),
            _ => None,
        };
        let Some(next) = next else {
            self.step(down, false);
            return;
        };
        let command = match next {
            Some(i) => HISTORY.with_borrow(|h| h.get(i).cloned()),
            None => Some(String::new()),
        };
        if let Some(command) = command {
            inner.browsing.set(next);
            self.fill(&command);
        }
    }

    /// Enter on a chosen row: take it, and run nothing.
    pub fn take_chosen(&self) -> bool {
        let Some(index) = self.inner.chosen.get() else {
            return false;
        };
        self.select_row(index);
        true
    }

    /// Take row `index` (Enter, `Alt+1..9` or a click).
    pub fn select_row(&self, index: usize) -> bool {
        if index >= self.inner.shown.get() || self.inner.output.get() {
            return false;
        }
        let rows = self.inner.rows.borrow().clone();
        match rows {
            Rows::Earlier(cmds) => {
                let Some(cmd) = cmds.get(index) else {
                    return false;
                };
                self.fill(cmd);
            }
            Rows::Matches => {
                let Some(edit) = self.with_answer(|a| a.take(index)) else {
                    return false;
                };
                self.apply(&edit);
            }
        }
        true
    }

    /// Escape, while a row is chosen: the list goes, the line stays.
    pub fn close_list(&self) -> bool {
        if self.inner.chosen.get().is_none() {
            return false;
        }
        if self.inner.line.borrow().text.trim().is_empty() {
            self.choose(None);
            return true;
        }
        self.inner.closed.set(true);
        self.show(Rows::Earlier(Vec::new()));
        true
    }

    // ── The line ────────────────────────────────────────────────────────────

    /// Change the part of the line that `edit` names, and nothing around it:
    /// emptying the field on the way would close this card.
    fn apply(&self, edit: &Edit) {
        let Some(entry) = self.inner.entry.upgrade() else {
            return;
        };
        let text = entry.text();
        let Some(at) = command_at(&text) else { return };
        if text[at..] != self.inner.line.borrow().text {
            return;
        }
        let chars = |bytes: usize| text[..at + bytes].chars().count() as i32;
        let (from, to) = (chars(edit.from), chars(edit.to));
        let after = edit.apply(&text[at..]);
        let cursor = (text[..at].chars().count() + after[..edit.cursor].chars().count()) as i32;
        self.inner.editing.set(true);
        if to > from {
            entry.delete_text(from, to);
        }
        let mut position = from;
        entry.insert_text(&edit.text, &mut position);
        entry.set_position(cursor);
        self.inner.editing.set(false);
        self.follow();
    }

    /// Put `command` in place of the whole line.
    fn fill(&self, command: &str) {
        let length = self.inner.line.borrow().text.len();
        self.apply(&Edit {
            from: 0,
            to: length,
            text: command.to_string(),
            cursor: command.len(),
        });
    }

    /// The grey text for the line: the rest of the chosen row, of an earlier
    /// command, or what Tab adds.
    fn sync_ghost(&self) {
        let inner = &self.inner;
        let line = inner.line.borrow().clone();
        let at_end = line.cursor == line.text.len() && !line.text.trim().is_empty();
        let ghost = if !at_end || inner.output.get() {
            None
        } else if let Some(i) = inner.chosen.get() {
            let edit = match &*inner.rows.borrow() {
                Rows::Matches => self.with_answer(|a| a.take(i)),
                Rows::Earlier(_) => None,
            };
            edit.filter(|e| e.from == line.cursor)
                .map(|e| (e.text.trim_end().to_string(), false))
        } else if let Some(cmd) = earlier(&line.text).first() {
            Some((cmd[line.text.len()..].to_string(), true))
        } else if inner.answer.borrow().is_some() {
            self.with_answer(|a| a.hint.clone()).map(|h| (h, false))
        } else {
            // Until the answer is there, what was kept of the one before.
            inner.ghost.borrow().clone()
        };
        let text = ghost.as_ref().map(|(text, _)| text.as_str());
        ui::set_viewfinder_ghost(&inner.viewfinder, text.filter(|_| inner.visible.get()));
        *inner.ghost.borrow_mut() = ghost;
    }

    /// Typing along the grey text leaves the rest of it, with no gap until
    /// the next answer.
    fn keep_ghost(&self, line: &Line) {
        let kept = {
            let before = self.inner.line.borrow();
            let ghost = self.inner.ghost.borrow();
            ghost.as_ref().and_then(|(text, earlier)| {
                let typed = line.text.strip_prefix(before.text.as_str())?;
                let rest = text.strip_prefix(typed).filter(|r| !r.is_empty())?;
                (!typed.is_empty()).then(|| (rest.to_string(), *earlier))
            })
        };
        *self.inner.ghost.borrow_mut() = kept;
    }

    /// Right, at the end of the line: take the grey text.
    pub fn take_ghost(&self) -> bool {
        if self.take_chosen() {
            return true;
        }
        let Some((text, earlier)) = self.inner.ghost.borrow().clone() else {
            return false;
        };
        let common = self.with_answer(|a| a.common.clone());
        match common.filter(|_| !earlier) {
            Some(edit) => self.apply(&edit),
            None => {
                let end = self.inner.line.borrow().text.len();
                self.apply(&Edit {
                    from: end,
                    to: end,
                    cursor: end + text.len(),
                    text,
                });
            }
        }
        true
    }

    // ── Running ─────────────────────────────────────────────────────────────

    /// The command as it would run now.
    fn command(&self) -> String {
        let line = self.read_line().unwrap_or_default();
        command_of(&line.text).to_string()
    }

    /// Run the command here, and show what it writes (`Ctrl+Enter`).
    pub fn run_stream(&self) -> bool {
        let cmd = self.command();
        if cmd.is_empty() {
            return false;
        }
        let inner = &self.inner;
        self.cancel_stream();
        record_history(&cmd);
        inner.completer.rest();
        inner.stale.cancel();
        inner.has_output.set(false);
        inner.output.set(true);
        self.choose(None);
        inner.card.buffer.set_text("");
        ui::refresh_quake_tag_colors(&inner.card);
        ui::show_quake_output(&inner.card, true);

        let generation = inner.stream_gen.get().wrapping_add(1);
        inner.stream_gen.set(generation);
        let stream = CommandStream::spawn_in_user_shell(&cmd);
        let rx = stream.receiver();
        *inner.stream.borrow_mut() = Some(stream);
        self.say(QuakeStatus::Running, "Running…");

        let weak = Rc::downgrade(inner);
        glib::spawn_future_local(async move {
            while let Ok(event) = rx.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                if inner.stream_gen.get() != generation {
                    break;
                }
                if (QuakeCurtain { inner }).take_event(event) {
                    break;
                }
            }
        });
        true
    }

    /// Show what the command did. Says whether it has ended.
    fn take_event(&self, event: CommandEvent) -> bool {
        match event {
            CommandEvent::Output { kind, text } => {
                self.append_stream_text(kind, &text);
                return false;
            }
            CommandEvent::Truncated => {
                self.append_meta("\n[only the first 256 KB are shown]\n");
                self.say(QuakeStatus::Stopped, "Stopped: too much output");
                return false;
            }
            CommandEvent::Exited { code, .. } => {
                *self.inner.stream.borrow_mut() = None;
                match code {
                    Some(0) => {
                        if !self.inner.has_output.get() {
                            self.append_meta("The command wrote nothing.\n");
                        }
                        self.say(QuakeStatus::Success, "Done");
                    }
                    Some(n) => self.say(QuakeStatus::Failed, &format!("Failed ({n})")),
                    None => self.say(QuakeStatus::Stopped, "Stopped"),
                }
            }
            CommandEvent::SpawnError(err) => {
                *self.inner.stream.borrow_mut() = None;
                self.append_stream_text(StreamKind::Stderr, &format!("{err}\n"));
                self.say(QuakeStatus::Failed, "Could not start");
            }
        }
        true
    }

    fn say(&self, status: QuakeStatus, label: &str) {
        ui::set_quake_status(&self.inner.card, status, label);
        self.sync_keys();
    }

    /// Hand the command to the compositor and close the Helm (`Enter`).
    pub fn exec_and_hide(&self) -> bool {
        let cmd = self.command();
        if cmd.is_empty() {
            return false;
        }
        self.cancel_stream();
        record_history(&cmd);
        posture_launcher::exec_in_sway(&cmd);
        (self.inner.on_hide)();
        true
    }

    /// `Ctrl+C`: end the command that runs here, and leave what it wrote.
    pub fn stop_stream(&self) -> bool {
        if !self.is_streaming() {
            return false;
        }
        self.cancel_stream();
        self.say(QuakeStatus::Stopped, "Stopped");
        true
    }

    /// Kill the command that runs here, with everything it started.
    pub fn cancel_stream(&self) {
        self.inner
            .stream_gen
            .set(self.inner.stream_gen.get().wrapping_add(1));
        if let Some(stream) = self.inner.stream.borrow_mut().take() {
            stream.cancel();
        }
    }

    pub fn is_streaming(&self) -> bool {
        self.inner
            .stream
            .borrow()
            .as_ref()
            .is_some_and(CommandStream::is_running)
    }

    /// Show the rows' numbers while `Alt` is held.
    pub fn set_alt_hints(&self, held: bool) {
        ui::set_alt_hints(&self.inner.card.root, held);
    }

    /// As new, for the next time the Helm opens.
    pub fn reset(&self) {
        self.cancel_stream();
        self.clear();
        self.set_alt_hints(false);
    }

    /// Forget the line, and what was found for it.
    fn clear(&self) {
        let inner = &self.inner;
        inner.completer.rest();
        inner.stale.cancel();
        *inner.line.borrow_mut() = Line::default();
        *inner.answer.borrow_mut() = None;
        *inner.ghost.borrow_mut() = None;
        inner.browsing.set(None);
        inner.output.set(false);
        inner.card.buffer.set_text("");
        ui::show_quake_output(&inner.card, false);
        ui::set_quake_status(&inner.card, QuakeStatus::Idle, "");
        self.show(Rows::Earlier(Vec::new()));
    }

    /// What the keys do now.
    fn sync_keys(&self) {
        let inner = &self.inner;
        let mut hints: Vec<(&str, &str)> = Vec::new();
        let mut count = String::new();
        if inner.output.get() {
            if self.is_streaming() {
                hints.push(("Ctrl+C", "Stop"));
            } else {
                hints.push(("Ctrl+↵", "Run again"));
            }
        } else if inner.chosen.get().is_some() {
            hints.extend([
                ("↵", "Use this"),
                ("Tab", "Next"),
                ("Esc", "Close the list"),
            ]);
        } else if inner.line.borrow().text.trim().is_empty() {
            if inner.shown.get() > 0 {
                hints.push(("↑", "Last command"));
            }
        } else {
            if self.with_answer(|a| a.can_ask || !a.list.is_empty() || a.common.is_some()) {
                hints.push(("Tab", "Complete"));
            }
            hints.extend([("↵", "Run"), ("Ctrl+↵", "Run and show the output here")]);
        }
        if !inner.output.get() && *inner.rows.borrow() == Rows::Matches {
            let (shown, total) = (inner.shown.get(), self.with_answer(|a| a.total));
            if shown > 0 && total > shown {
                count = format!("First {shown} of {total}");
            }
        }
        ui::set_hint_line(&inner.card.keys, &hints, &count);
    }

    fn append_stream_text(&self, kind: StreamKind, text: &str) {
        self.inner.has_output.set(true);
        let buf = &self.inner.card.buffer;
        let mut end = buf.end_iter();
        match kind {
            StreamKind::Stdout => buf.insert(&mut end, text),
            StreamKind::Stderr => {
                buf.insert_with_tags(&mut end, text, &[&self.inner.card.stderr_tag])
            }
        }
        self.trim_and_scroll();
    }

    fn append_meta(&self, text: &str) {
        let buf = &self.inner.card.buffer;
        let mut end = buf.end_iter();
        buf.insert_with_tags(&mut end, text, &[&self.inner.card.meta_tag]);
        self.trim_and_scroll();
    }

    fn trim_and_scroll(&self) {
        let buf = &self.inner.card.buffer;
        let lines = buf.line_count();
        if lines > MAX_BUFFER_LINES {
            let mut start = buf.start_iter();
            if let Some(mut cut) = buf.iter_at_line(lines - MAX_BUFFER_LINES) {
                buf.delete(&mut start, &mut cut);
            }
        }
        let adj = self.inner.card.output.vadjustment();
        adj.set_value((adj.upper() - adj.page_size()).max(0.0));
    }
}

#[cfg(test)]
impl QuakeCurtain {
    pub fn buffer_text_for_test(&self) -> String {
        let buf = &self.inner.card.buffer;
        buf.text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string()
    }

    pub fn command_for_test(&self) -> String {
        command_of(&self.inner.line.borrow().text).to_string()
    }

    pub fn ghost_for_test(&self) -> Option<String> {
        self.inner.ghost.borrow().as_ref().map(|(g, _)| g.clone())
    }

    pub fn has_answer_for_test(&self) -> bool {
        self.inner.answer.borrow().is_some()
    }

    pub fn rows_for_test(&self) -> (usize, Option<usize>) {
        (self.inner.shown.get(), self.inner.chosen.get())
    }

    pub fn stream_pid_for_test(&self) -> Option<u32> {
        self.inner
            .stream
            .borrow()
            .as_ref()
            .and_then(CommandStream::pid)
    }

    pub fn glass_radius_for_test(&self) -> Option<[f64; 4]> {
        ui::card::glass_radius(&self.inner.card.root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_what_stands_after_the_prefix() {
        let line = |text: &str| command_at(text).map(|at| text[at..].to_string());
        assert_eq!(line(">git status").as_deref(), Some("git status"));
        assert_eq!(line(" >  ls my").as_deref(), Some("ls my"));
        assert_eq!(line(">").as_deref(), Some(""));
        assert_eq!(line("plain"), None);
        assert_eq!(command_of("ls  "), "ls");
        assert_eq!(command_of(r"cat my\  "), r"cat my\ ");
        assert_eq!(command_of(r"cat my\\  "), r"cat my\\");
    }

    #[test]
    fn earlier_commands_come_last_first_and_once() {
        for cmd in ["ls", "git status", "ls -l", "ls", ""] {
            record_history(cmd);
        }
        assert_eq!(earlier(""), ["ls", "ls -l", "git status"]);
        assert_eq!(earlier("ls"), ["ls -l"]);
        assert!(earlier("make").is_empty());
    }
}
