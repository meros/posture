//! The Apps page: which app opens links, folders and files, and which ones
//! open at login ([`login`]).
//!
//! What opens what is `posture_system::apps::defaults`: it reads and writes
//! the lists that every program goes by. None of it is in the settings file,
//! so the foot of the page has a reset of its own.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;

use posture_base_core::spawn::spawn_work;
use posture_base_core::{paths, watch};
use posture_host::Host;
use posture_settings_kit::form;
use posture_settings_kit::search::{Entry, row};
use posture_system::apps::defaults::{self, Kind, Lock, State as Defaults, Undo};
use posture_ui::ui::{self, Tone, dropdown};

use super::View;

mod login;

/// A row of the group.
struct Words {
    kind: Kind,
    label: &'static str,
    hint: &'static str,
    /// What some of which can open in another app.
    some: &'static str,
}

const ROWS: [Words; 9] = [
    Words {
        kind: Kind::Web,
        label: "Web",
        hint: "Links in other apps, and web pages saved as files.",
        some: "links or pages",
    },
    Words {
        kind: Kind::Email,
        label: "Email",
        hint: "Email addresses that you press.",
        some: "addresses",
    },
    Words {
        kind: Kind::Folders,
        label: "Folders",
        hint: "Folders that another app shows.",
        some: "folders",
    },
    Words {
        kind: Kind::Pictures,
        label: "Pictures",
        hint: "Every kind of picture that the app says it can open.",
        some: "pictures",
    },
    Words {
        kind: Kind::Videos,
        label: "Videos",
        hint: "Every kind of video that the app says it can open.",
        some: "videos",
    },
    Words {
        kind: Kind::Music,
        label: "Music",
        hint: "Every kind of sound file that the app says it can open.",
        some: "sound files",
    },
    Words {
        kind: Kind::Pdf,
        label: "PDF",
        hint: "PDF documents.",
        some: "documents",
    },
    Words {
        kind: Kind::Text,
        label: "Text",
        hint: "Plain text, and other text that no app has claimed.",
        some: "text files",
    },
    Words {
        kind: Kind::Terminal,
        label: "Terminal",
        hint: "Where programs without a window of their own run, also from the launcher.",
        some: "programs",
    },
];

/// Shown for a kind that nothing opens yet.
const UNSET: &str = "Not chosen";
const MANAGED: &str = "Set in your Home Manager configuration";

struct Line {
    words: &'static Words,
    root: gtk4::Box,
    apps: dropdown::Icons,
    none: gtk4::Label,
    /// Under the name: which list decides, or that some open elsewhere.
    note: gtk4::Label,
    /// The ids of what the menu offers, `None` for [`UNSET`].
    ids: RefCell<Vec<Option<String>>>,
}

impl Line {
    fn new(words: &'static Words) -> Line {
        let apps = dropdown::Icons::default();
        let root = form::kind_row(words.label, &apps.root);
        root.set_tooltip_text(Some(words.hint));
        ui::a11y::describe_in_words(&apps.root, words.hint);
        let note = form::subtitle_later(&root);
        ui::a11y::describe(&apps.root, &note);
        let none = form::words_label();
        none.set_text("None installed");
        none.set_visible(false);
        root.append(&none);
        Line {
            words,
            root,
            apps,
            none,
            note,
            ids: RefCell::default(),
        }
    }

    /// `managed`: the group says why nothing can be changed.
    fn show(&self, now: Option<&defaults::Row>, managed: Option<&Lock>) {
        self.root.set_visible(now.is_some());
        let Some(now) = now else { return };
        let mut ids: Vec<Option<String>> = now.apps.iter().map(|a| Some(a.id.clone())).collect();
        let mut choices: Vec<(String, Option<String>)> = now
            .apps
            .iter()
            .map(|a| (a.name.clone(), Some(a.icon.clone())))
            .collect();
        if now.now.is_none() {
            ids.insert(0, None);
            choices.insert(0, (UNSET.into(), None));
        }
        let some = !now.apps.is_empty();
        self.apps.root.set_visible(some);
        self.none.set_visible(!some);
        self.apps.set(choices);
        self.ids.replace(ids);
        self.apps
            .root
            .set_selected(now.now.unwrap_or_default() as u32);
        self.apps.root.set_sensitive(now.lock.is_none());

        let note = match (&now.lock, &now.partly) {
            (Some(lock), _) if some && Some(lock) != managed => Some(why(lock)),
            (_, Some(other)) => Some(format!("Some {} open in {other}", self.words.some)),
            _ => None,
        };
        form::set_subtitle(&self.root, &self.note, note.as_deref());
    }
}

/// Why a row, or all of them, cannot be changed.
fn why(lock: &Lock) -> String {
    match lock {
        Lock::Store => MANAGED.into(),
        Lock::Wins(path) => format!("Decided by {}", paths::shown(path)),
        Lock::Closed(path) => format!("{} cannot be written", paths::shown(path)),
        Lock::Broken(path) => format!(
            "{} has a line that programs cannot read, so none of it counts",
            paths::shown(path)
        ),
    }
}

struct State {
    lines: Vec<Line>,
    /// Over the rows: why none of them can be changed.
    managed: gtk4::Label,
    reset: gtk4::Button,
    undo: gtk4::Button,
    copy: gtk4::Button,
    status: gtk4::Label,
    nix: Rc<RefCell<String>>,
    taken: RefCell<Option<Undo>>,
    guard: form::Sync,
    /// The newest reading that was asked for: an older one is not shown.
    asked: Cell<u32>,
    _lists: RefCell<Option<watch::Monitors>>,
}

impl State {
    /// Do `work` off the thread, then show what opens what. `said` hears how
    /// it went, once the page is right.
    fn after<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        said: impl FnOnce(&Rc<Self>, T, &Defaults) + 'static,
    ) {
        let asked = self.asked.get().wrapping_add(1);
        self.asked.set(asked);
        let weak = Rc::downgrade(self);
        spawn_work(
            move || (work(), defaults::read()),
            move |(done, now)| {
                let Some(state) = weak.upgrade() else { return };
                if state.asked.get() == asked {
                    state.show(&now);
                }
                said(&state, done, &now);
            },
        );
    }

    fn read(self: &Rc<Self>) {
        self.after(|| (), |_, (), _| {});
    }

    fn show(&self, now: &Defaults) {
        self.guard.writing(|| {
            // The first row stands for the list that all but the terminal's
            // are in.
            let lock = now.rows.first().and_then(|r| r.lock.as_ref());
            let managed = lock.filter(|l| !matches!(l, Lock::Wins(_)));
            self.managed.set_visible(managed.is_some());
            self.managed.set_text(&managed.map(why).unwrap_or_default());
            for line in &self.lines {
                let row = now.rows.iter().find(|r| r.kind == line.words.kind);
                line.show(row, managed);
            }
        });
        self.reset.set_sensitive(now.chosen);
        if now.chosen {
            // Something was chosen after the reset.
            self.taken.take();
            self.undo.set_visible(false);
        }
        let store = now.rows.iter().any(|r| r.lock == Some(Lock::Store));
        self.copy.set_visible(store || Host::here().nixos);
        self.nix.replace(now.nix.clone());
    }

    fn say(&self, words: &str) {
        self.status.set_text(words);
        ui::a11y::say(&self.status, words);
    }

    fn choose(self: &Rc<Self>, at: usize) {
        let line = &self.lines[at];
        if self.guard.busy() {
            return;
        }
        let picked = line.apps.root.selected() as usize;
        let Some(Some(id)) = line.ids.borrow().get(picked).cloned() else {
            return;
        };
        let words = line.words;
        let kind = words.kind;
        let chosen = id.clone();
        self.after(
            move || defaults::choose(kind, &id),
            move |state, done, now| {
                if let Err(e) = done {
                    return state.say(&e);
                }
                // What really opens it, whatever was written.
                let row = now.rows.iter().find(|r| r.kind == kind);
                let opens = row.and_then(|r| r.apps.get(r.now?));
                match opens {
                    Some(app) if app.id == chosen => state.status.set_text(""),
                    Some(app) => state.say(&format!(
                        "{} still opens in {}: another list decides",
                        words.label, app.name
                    )),
                    None => state.say(&format!("{}: nothing opens it yet", words.label)),
                }
            },
        );
    }

    fn reset(self: &Rc<Self>) {
        self.after(defaults::reset, |state, done, _| match done {
            Ok(taken) => {
                let left = taken.left.clone();
                state.taken.replace(Some(taken));
                state.undo.set_visible(true);
                // Reset has nothing left to do, and the focus must not go
                // with it.
                state.undo.grab_focus();
                state.say(
                    left.as_deref()
                        .unwrap_or("What you chose here is taken back."),
                );
            }
            Err(e) => state.say(&e),
        });
    }

    fn undo(self: &Rc<Self>) {
        let Some(taken) = self.taken.take() else {
            return;
        };
        self.after(
            move || defaults::undo(&taken),
            |state, done, _| {
                match done {
                    Ok(()) => state.say("Your choices are back."),
                    Err(e) => state.say(&e),
                }
                let focused = state.undo.has_focus();
                state.undo.set_visible(false);
                if focused {
                    state.reset.grab_focus();
                }
            },
        );
    }
}

pub struct AppsPane {
    root: gtk4::Box,
    state: Rc<State>,
    login: login::Login,
}

impl AppsPane {
    pub fn new() -> Self {
        let root = form::pane();
        let group = form::section_box(
            "Default apps",
            "The app that opens when another app shows you a link, a folder or a file.",
        );
        let managed = form::note("", Tone::Muted);
        managed.set_visible(false);
        group.append(&managed);
        let lines: Vec<Line> = ROWS.iter().map(Line::new).collect();
        for line in &lines {
            group.append(&line.root);
        }
        root.append(&group);

        let reset = form::action_button(
            "Reset default apps",
            "Take back what was chosen on this page. Choices made elsewhere stay.",
        );
        reset.set_sensitive(false);
        let undo = form::action_button("Undo reset", "Put back what the reset took away.");
        undo.set_visible(false);
        let (footer, status) = form::footer(&[&reset, &undo]);
        let nix: Rc<RefCell<String>> = Rc::default();
        let copy = form::copy_button(
            &status,
            "All default apps as Home Manager options.",
            {
                let nix = nix.clone();
                move || Some(nix.borrow().clone())
            },
            || {
                "Paste it into your Home Manager configuration. It then keeps these lists, and they are changed there.".into()
            },
        );
        if let Some(row) = reset.parent().and_downcast::<gtk4::Box>() {
            row.append(&copy);
        }
        let login = login::Login::new();
        root.append(&login.group);
        root.append(&footer);

        let state = Rc::new(State {
            lines,
            managed,
            reset,
            undo,
            copy,
            status,
            nix,
            taken: RefCell::default(),
            guard: form::Sync::default(),
            asked: Cell::new(0),
            _lists: RefCell::default(),
        });
        for (at, line) in state.lines.iter().enumerate() {
            let weak = Rc::downgrade(&state);
            line.apps.root.connect_selected_notify(move |_| {
                if let Some(state) = weak.upgrade() {
                    state.choose(at);
                }
            });
        }
        let weak = Rc::downgrade(&state);
        state.reset.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.reset();
            }
        });
        let weak = Rc::downgrade(&state);
        state.undo.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.undo();
            }
        });
        // Another program can make itself the default while the page is open.
        let weak = Rc::downgrade(&state);
        let lists = watch::files(&defaults::watched(), move || {
            if let Some(state) = weak.upgrade() {
                state.read();
            }
        });
        state._lists.replace(Some(lists));
        state.read();
        AppsPane { root, state, login }
    }
}

impl View for AppsPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn refresh(&self) {
        self.state.read();
        self.login.refresh();
    }
}

// ── Search ──────────────────────────────────────────────────────────────

/// Without the chooser of terminals there is no such row.
pub fn search(host: Host) -> &'static [Entry] {
    static WITHOUT: std::sync::OnceLock<Vec<Entry>> = std::sync::OnceLock::new();
    if host.terminal_choice {
        return SEARCH;
    }
    WITHOUT.get_or_init(|| {
        let rows = SEARCH.iter().copied();
        rows.filter(|e| e.title != "Terminal").collect()
    })
}

#[rustfmt::skip]
pub const SEARCH: &[Entry] = &[
    row("Default apps", "", "Which app opens links and files", &["open with", "default applications", "file types", "mime", "opens in"]),
    row("Default apps", "Web", "The browser that opens links", &["browser", "default browser", "links", "web browser", "http", "html"]),
    row("Default apps", "Email", "The app that opens email addresses", &["mail", "default email", "mailto", "mail app"]),
    row("Default apps", "Folders", "The app that opens folders", &["file manager", "files app", "default file manager"]),
    row("Default apps", "Pictures", "The app that opens pictures", &["image viewer", "photos", "images", "picture viewer"]),
    row("Default apps", "Videos", "The app that opens videos", &["video player", "movies", "films"]),
    row("Default apps", "Music", "The app that opens sound files", &["music player", "audio player", "songs"]),
    row("Default apps", "PDF", "The app that opens PDF documents", &["pdf viewer", "pdf reader", "documents"]),
    row("Default apps", "Text", "The app that opens text files", &["text editor", "editor", "notes"]),
    row("Default apps", "Terminal", "The terminal that programs run in", &["default terminal", "terminal emulator", "console"]),
    row("Open at login", "", "Which apps open when you log in", &["startup", "autostart", "startup apps", "login items", "start automatically", "launch at login"]),
    row("Open at login", "Open apps at login", "All of them, or none", &["startup", "autostart", "start apps"]).keys(&["startup.apps"]),
];
