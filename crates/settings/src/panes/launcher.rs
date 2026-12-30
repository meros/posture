//! The Launcher tab: what the launcher's results include, and whether it
//! learns from what you launch.
//!
//! One `launcher` section. The launcher reads it on every query
//! (`launcher::sources`), so a switch here applies to the next keystroke;
//! nothing is rebuilt.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::{store, store::Launcher};
use posture_settings_kit::{
    form,
    form::{Toggle, section_box, switch_row},
};

use super::View;

/// The kinds of result, in the order the list tends to show them.
static SOURCES: &[Toggle<Launcher>] = &[
    Toggle {
        label: "Applications",
        hint: "Installed apps.",
        line: None,
        get: |l| l.apps,
        set: |l, v| l.apps = v,
    },
    Toggle {
        label: "Open windows",
        hint: "\u{201c}Go to\u{201d} rows above an app that is already open, and Tab on an app for all of its windows.",
        line: None,
        get: |l| l.windows,
        set: |l, v| l.windows = v,
    },
    Toggle {
        label: "Calculator",
        hint: "Arithmetic as you type it, or after =. Enter copies the result.",
        line: None,
        get: |l| l.calculator,
        set: |l, v| l.calculator = v,
    },
    Toggle {
        label: "Commands",
        hint: "> runs the rest in your shell; commands on your PATH show as results.",
        line: Some("Type > to run a command"),
        get: |l| l.commands,
        set: |l, v| l.commands = v,
    },
    Toggle {
        label: "Pages and settings",
        hint: "Pages such as Wi-Fi, and these settings, by name.",
        line: Some("Pages such as Wi-Fi, and these settings"),
        get: |l| l.settings,
        set: |l, v| l.settings = v,
    },
    Toggle {
        label: "Clipboard",
        hint: "Entries from the clipboard history that match.",
        line: None,
        get: |l| l.clipboard,
        set: |l, v| l.clipboard = v,
    },
    Toggle {
        label: "App actions",
        hint: "Actions and menus that apps publish, such as a new private window.",
        line: Some("Such as a new private window"),
        get: |l| l.menus,
        set: |l, v| l.menus = v,
    },
    Toggle {
        label: "Web search",
        hint: "A row that searches the web for what you typed.",
        line: None,
        get: |l| l.web_search,
        set: |l, v| l.web_search = v,
    },
    Toggle {
        label: "Files",
        hint: "Files by name. A large home folder makes the list slower to fill.",
        line: None,
        get: |l| l.files,
        set: |l, v| l.files = v,
    },
    Toggle {
        label: "Bookmarks",
        hint: "Browser bookmarks.",
        line: None,
        get: |l| l.bookmarks,
        set: |l, v| l.bookmarks = v,
    },
    Toggle {
        label: "Emoji and symbols",
        hint: "Emoji and Unicode characters by name.",
        line: None,
        get: |l| l.symbols,
        set: |l, v| l.symbols = v,
    },
];

fn describe(l: &Launcher) -> String {
    let on: Vec<&str> = SOURCES
        .iter()
        .filter(|s| (s.get)(l))
        .map(|s| s.label)
        .collect();
    format!(
        "System default: {}; learning {}",
        on.join(", ").to_lowercase(),
        if l.frecency { "on" } else { "off" }
    )
}

struct State {
    switches: Vec<(gtk4::Switch, &'static Toggle<Launcher>)>,
    frecency: gtk4::Switch,
    status: gtk4::Label,
    guard: form::Sync,
}

impl State {
    fn edit(&self, f: impl FnOnce(&mut Launcher)) {
        self.guard.edit(f, || self.sync());
    }

    fn sync(&self) {
        self.guard.writing(|| self.draw());
    }

    fn draw(&self) {
        let settings = store::current();
        let l = settings.launcher();
        for (w, s) in &self.switches {
            w.set_active((s.get)(&l));
        }
        self.frecency.set_active(l.frecency);
        form::set_source(&self.status, settings.launcher.is_some(), &describe(&l));
    }
}

pub struct LauncherPane {
    root: gtk4::Box,
    state: Rc<State>,
}

impl LauncherPane {
    pub fn new() -> Self {
        let root = form::pane();
        let l = store::current().launcher();

        let results = section_box(
            "Results",
            "What a search lists. A switch applies to the next key you type.",
        );
        let mut switches = Vec::new();
        for s in SOURCES {
            let (row, w) = s.row(&l);
            results.append(&row);
            switches.push((w, s));
        }

        let learning = section_box(
            "Learning",
            "What you launch rises in the results and opens the list when nothing is typed. The history stays on this machine.",
        );
        let (row_frecency, frecency) = switch_row(
            "Rank by use",
            "Off, results come in the order the search gives them.",
            l.frecency,
        );
        form::subtitle(&row_frecency, "What you open often comes first");
        learning.append(&row_frecency);
        let forget = form::action_button(
            "Forget history",
            "Clear what the launcher has learned. Your settings stay.",
        );
        learning.append(&form::kind_row("History", &forget));

        let reset = form::ResetButtons::new(
            "Put the system's choices back and drop the launcher section from the settings file.",
        );
        let (footer, status) = form::reset_footer(
            &reset,
            "The launcher settings as a NixOS option, to make them the defaults of this computer.",
            &["launcher"],
        );

        let state = Rc::new(State {
            switches,
            frecency: frecency.clone(),
            status,
            guard: form::Sync::default(),
        });

        for (w, s) in &state.switches {
            let state_c = state.clone();
            let set = s.set;
            w.connect_active_notify(move |w| {
                let on = w.is_active();
                state_c.edit(|l| set(l, on));
            });
        }
        {
            let state = state.clone();
            frecency.connect_active_notify(move |w| {
                let on = w.is_active();
                state.edit(|l| l.frecency = on);
            });
        }
        {
            // Asks first: what was learned cannot be put back.
            let status = state.status.clone();
            posture_ui::ui::arm(&forget, "Forget all of it?", move |_| {
                posture_launcher::frecency::forget();
                status.set_text("History forgotten: results start from scratch.");
                form::mark_source(&status, false);
            });
        }
        {
            let state = state.clone();
            let undone = state.clone();
            reset.connect(
                move || {
                    store::reset::<Launcher>();
                    state.sync();
                },
                move || undone.sync(),
            );
        }

        root.append(&results);
        root.append(&learning);
        root.append(&footer);
        state.sync();

        LauncherPane { root, state }
    }
}

impl View for LauncherPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn refresh(&self) {
        self.state.sync();
    }
}

// ── Search ──────────────────────────────────────────────────────────────

use posture_settings_kit::search::{Entry, row};

/// This tab's rows as the launcher finds them (`search.rs`). A row added
/// to the tab gets a line here; the test there fails until it does.
#[rustfmt::skip]
pub const SEARCH: &[Entry] = &[
    row("Results", "Applications", "Installed apps in a search", &["apps", "programs", "desktop"]).keys(&["launcher.apps"]).toggle("launcher.apps"),
    row("Results", "Open windows", "Windows already open in a search", &["windows", "switch", "go to"]).keys(&["launcher.windows"]).toggle("launcher.windows"),
    row("Results", "Calculator", "Arithmetic as you type it", &["calc", "math", "maths", "qalc"]).keys(&["launcher.calculator"]).toggle("launcher.calculator"),
    row("Results", "Commands", "> runs a line in your shell", &["shell", "run", "terminal", "command"]).keys(&["launcher.commands"]).toggle("launcher.commands"),
    row("Results", "Pages and settings", "Pages such as Wi-Fi, and these settings, in a search", &["settings search", "pages", "helm"]).keys(&["launcher.settings"]).toggle("launcher.settings"),
    row("Results", "Clipboard", "Clipboard history in a search", &["clipboard history", "paste", "copied"]).keys(&["launcher.clipboard"]).toggle("launcher.clipboard"),
    row("Results", "App actions", "What apps publish, such as a private window", &["actions", "menus", "desktop actions"]).keys(&["launcher.menus"]).toggle("launcher.menus"),
    row("Results", "Web search", "Search the web for what you typed", &["google", "duckduckgo", "browser"]).keys(&["launcher.web_search"]).toggle("launcher.web_search"),
    row("Results", "Files", "Files by name", &["documents", "find files"]).keys(&["launcher.files"]).toggle("launcher.files"),
    row("Results", "Bookmarks", "Browser bookmarks", &["browser", "favourites", "favorites"]).keys(&["launcher.bookmarks"]).toggle("launcher.bookmarks"),
    row("Results", "Emoji and symbols", "Emoji and Unicode characters by name", &["emoji", "unicode", "characters", "symbols", "emoticons"]).keys(&["launcher.symbols"]).toggle("launcher.symbols"),
    row("Learning", "Rank by use", "What you launch rises in the results", &["frecency", "history", "ranking", "recent"]).keys(&["launcher.frecency"]).toggle("launcher.frecency"),
    row("Learning", "History", "Forget what you launched", &["forget", "clear history", "privacy", "frecency"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every switch moves its own field and only that one.
    #[test]
    fn each_switch_owns_one_field() {
        let mut moved = form::fields_moved(SOURCES, |l| serde_json::to_value(l).unwrap());
        moved.sort_unstable();
        moved.dedup();
        assert_eq!(moved.len(), SOURCES.len());
    }
}
