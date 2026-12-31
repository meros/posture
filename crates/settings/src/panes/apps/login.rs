//! The group "Open at login": which apps do, turning one off, adding one.
//!
//! The files, and the rules for touching them, are
//! `posture_system::autostart::choice`. The switch for all of them is a
//! setting, `startup.apps`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;

use posture_base_core::spawn::spawn_work;
use posture_base_core::{paths, watch};
use posture_model::store::{self, Startup};
use posture_settings_kit::form;
use posture_system::apps::defaults::App;
use posture_system::autostart::choice::{self, Fixed, Removed, Row, State as Entries, Who};
use posture_system::autostart::{Starts, own_folder};
use posture_ui::ui::{self, Tone, place::Place};

/// How many apps the list to add from shows; the search finds the others.
const FOUND: usize = 30;

pub(super) struct Login {
    pub(super) group: gtk4::Box,
    state: Rc<State>,
}

struct State {
    /// The session starts the apps itself, or nothing here can.
    starts: gtk4::Label,
    all: gtk4::Box,
    all_on: gtk4::Switch,
    /// Why nothing in the folder can be changed.
    fixed: gtk4::Label,
    empty: gtk4::Label,
    rows: gtk4::Box,
    /// The switches in `rows`, by the name of the file.
    switches: RefCell<Vec<(String, gtk4::Switch)>>,
    buttons: gtk4::Box,
    add: gtk4::Button,
    undo: gtk4::Button,
    picker: gtk4::Revealer,
    search: gtk4::SearchEntry,
    found: gtk4::ListBox,
    found_ids: RefCell<Vec<String>>,
    status: gtk4::Label,
    shown: RefCell<Entries>,
    removed: RefCell<Option<Removed>>,
    guard: form::Sync,
    /// The newest reading that was asked for: an older one is not shown.
    asked: Cell<u32>,
    _folder: RefCell<Option<watch::Folder>>,
}

/// Whether the two differ in nothing but what is on.
fn same_rows(a: &[Row], b: &[Row]) -> bool {
    let same = |(a, b): (&Row, &Row)| {
        let on = a.on;
        *a == Row { on, ..b.clone() }
    };
    a.len() == b.len() && a.iter().zip(b).all(same)
}

fn why(fixed: &Fixed) -> String {
    match fixed {
        Fixed::Store => super::MANAGED.into(),
        Fixed::Closed(path) => format!("{} cannot be written", paths::shown(path)),
        Fixed::Link => "A link to the app itself: remove the link to turn it off".into(),
    }
}

/// The apps whose name has a word that starts with each word of `query`.
fn find<'a>(apps: &'a [App], query: &str) -> impl Iterator<Item = &'a App> {
    let query = query.to_lowercase();
    let words: Vec<String> = query.split_whitespace().map(str::to_string).collect();
    apps.iter().filter(move |app| {
        let name = app.name.to_lowercase();
        words.iter().all(|word| {
            name.split(|c: char| !c.is_alphanumeric())
                .any(|part| part.starts_with(word))
                || name.starts_with(word)
        })
    })
}

fn icon(name: &str) -> gtk4::Image {
    let icon = gtk4::Image::new();
    icon.set_pixel_size(16);
    ui::set_app_icon(&icon, name);
    ui::a11y::unspoken(&icon);
    icon
}

impl State {
    /// Do `work` off the thread, then show what opens. `said` hears how it
    /// went, once the group is right.
    fn after<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        said: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let asked = self.asked.get().wrapping_add(1);
        self.asked.set(asked);
        let weak = Rc::downgrade(self);
        spawn_work(
            move || (work(), choice::state()),
            move |(done, now)| {
                let Some(state) = weak.upgrade() else { return };
                if state.asked.get() == asked {
                    state.show(now);
                }
                said(&state, done);
            },
        );
    }

    fn read(self: &Rc<Self>) {
        self.after(|| (), |_, ()| {});
    }

    fn say(&self, words: &str) {
        self.status.set_text(words);
        self.status.set_visible(!words.is_empty());
        if !words.is_empty() {
            ui::a11y::say(&self.status, words);
        }
    }

    fn sync_all(&self) {
        let on = store::with(|s| s.startup().apps) == Some(true);
        self.guard.writing(|| self.all_on.set_active(on));
    }

    fn show(self: &Rc<Self>, now: Entries) {
        self.sync_all();
        let note = match now.starts {
            Starts::Posture => None,
            Starts::Session => Some("Your session starts these itself."),
            Starts::Nobody => Some(
                "Nothing here starts these: this computer does not have posture-autostart.target.",
            ),
        };
        self.starts.set_visible(note.is_some());
        self.starts.set_text(note.unwrap_or_default());
        self.all.set_visible(note.is_none());
        self.fixed.set_visible(now.fixed.is_some());
        self.fixed
            .set_text(&now.fixed.as_ref().map(why).unwrap_or_default());
        self.empty.set_visible(now.rows.is_empty());
        self.buttons.set_visible(now.fixed.is_none());
        if now.fixed.is_some() {
            self.show_picker(false);
        }

        let same = same_rows(&self.shown.borrow().rows, &now.rows);
        if same {
            self.guard.writing(|| {
                for (row, (_, switch)) in now.rows.iter().zip(self.switches.borrow().iter()) {
                    switch.set_active(row.on);
                }
            });
        } else {
            let place = Place::of(&self.rows);
            self.draw_rows(&now);
            if let Some(place) = place {
                place.back(Some(self.add.upcast_ref()));
            }
        }
        self.shown.replace(now);
        if self.picker.reveals_child() {
            self.draw_found();
        }
    }

    fn draw_rows(self: &Rc<Self>, now: &Entries) {
        ui::clear_children(&self.rows);
        let mut switches = Vec::new();
        for entry in &now.rows {
            let row = form::row();
            let name = form::row_label(&entry.name);
            name.set_hexpand(true);
            name.set_xalign(0.0);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            row.append(&name);
            if entry.added && now.fixed.is_none() {
                let remove =
                    ui::button_with(ui::Face::Label("Remove"), ui::Kind::Flat, ui::Size::Small);
                remove.set_valign(gtk4::Align::Center);
                ui::a11y::name(&remove, &format!("Remove {}", entry.name));
                let weak = Rc::downgrade(self);
                let (file, name) = (entry.file.clone(), entry.name.clone());
                remove.connect_clicked(move |_| {
                    if let Some(state) = weak.upgrade() {
                        state.remove(&file, &name);
                    }
                });
                row.append(&remove);
            }
            let switch = (entry.fixed.is_none()).then(|| {
                let switch = ui::switch();
                switch.set_active(entry.on);
                ui::a11y::label(&switch, &name);
                let weak = Rc::downgrade(self);
                let (file, name) = (entry.file.clone(), entry.name.clone());
                switch.connect_active_notify(move |switch| {
                    if let Some(state) = weak.upgrade() {
                        state.switch(&file, &name, switch.is_active());
                    }
                });
                row.append(&switch);
                switch
            });
            let who = match entry.who {
                Who::App => "Added by the app",
                Who::You => "Added by you",
                Who::System => "Part of the system",
            };
            let own = entry.fixed.as_ref().filter(|_| now.fixed.is_none());
            let words = match own {
                Some(fixed) => format!("{who}. {}", why(fixed)),
                None => who.to_string(),
            };
            form::subtitle(&row, &words);
            row.prepend(&icon(&entry.icon));
            if switch.is_none() && !entry.on {
                let off = form::words_label();
                off.set_text("Off");
                row.append(&off);
            }
            switches.push((entry.file.clone(), switch.unwrap_or_default()));
            self.rows.append(&row);
        }
        self.switches.replace(switches);
    }

    fn switch(self: &Rc<Self>, file: &str, name: &str, on: bool) {
        if self.guard.busy() {
            return;
        }
        let (file, name) = (file.to_string(), name.to_string());
        self.after(
            move || choice::set(&file, on),
            move |state, done| match done {
                Ok(()) => state.say(""),
                Err(e) => state.say(&format!("{name}: {e}")),
            },
        );
    }

    fn remove(self: &Rc<Self>, file: &str, name: &str) {
        let (file, name) = (file.to_string(), name.to_string());
        self.after(
            move || choice::remove(&file),
            move |state, done| match done {
                Ok(removed) => {
                    state.removed.replace(Some(removed));
                    state.undo.set_visible(true);
                    state.say(&format!("{name} no longer opens at login."));
                }
                Err(e) => state.say(&e),
            },
        );
    }

    fn undo(self: &Rc<Self>) {
        let Some(removed) = self.removed.take() else {
            return;
        };
        self.after(
            move || choice::undo_remove(&removed),
            |state, done| {
                match done {
                    Ok(()) => state.say("It is back."),
                    Err(e) => state.say(&e),
                }
                state.no_undo();
            },
        );
    }

    fn no_undo(&self) {
        self.removed.take();
        let focused = self.undo.has_focus();
        self.undo.set_visible(false);
        if focused {
            self.add.grab_focus();
        }
    }

    fn add(self: &Rc<Self>, app: &App) {
        self.show_picker(false);
        let (id, name) = (app.id.clone(), app.name.clone());
        self.after(
            move || choice::add(&id),
            move |state, done| {
                if let Err(e) = done {
                    return state.say(&e);
                }
                state.no_undo();
                if state.shown.borrow().starts != Starts::Posture {
                    return state.say(&format!("{name} is added."));
                }
                // Whoever adds an app has answered whether apps may open.
                if store::with(|s| s.startup().apps).is_none() {
                    store::edit::<Startup>(|s| s.apps = Some(true));
                    state.sync_all();
                }
                state.say(&if state.all_on.is_active() {
                    format!("{name} opens from your next login.")
                } else {
                    format!(
                        "{name} is added. It opens once \u{201c}Open apps at login\u{201d} is on."
                    )
                });
            },
        );
    }

    /// Open the list to add from, or close it with the focus back on its
    /// button.
    fn show_picker(&self, open: bool) {
        let had_focus = self.picker.focus_child().is_some();
        self.picker.set_reveal_child(open);
        self.add
            .set_label(if open { "Done" } else { "Add an app…" });
        if open {
            self.draw_found();
            self.search.grab_focus();
        } else {
            self.search.set_text("");
            if had_focus {
                self.add.grab_focus();
            }
        }
    }

    fn draw_found(&self) {
        ui::clear_children(&self.found);
        let shown = self.shown.borrow();
        let query = self.search.text();
        let found: Vec<&App> = find(&shown.more, &query).take(FOUND).collect();
        for app in &found {
            let line = ui::hbox(3);
            line.append(&icon(&app.icon));
            let name = ui::text(&app.name, ui::Text::Body, Tone::Fg);
            name.set_xalign(0.0);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            line.append(&name);
            self.found.append(&ui::list_row(&line));
        }
        let ids = found.iter().map(|a| a.id.clone()).collect();
        self.found_ids.replace(ids);
    }

    /// Add the app in the row `at` of the list.
    fn pick(self: &Rc<Self>, at: usize) {
        let id = self.found_ids.borrow().get(at).cloned();
        let app = id.and_then(|id| {
            let shown = self.shown.borrow();
            shown.more.iter().find(|a| a.id == id).cloned()
        });
        if let Some(app) = app {
            self.add(&app);
        }
    }
}

impl Login {
    pub(super) fn new() -> Login {
        let group = form::section_box("Open at login", "Changes count from your next login.");
        let hidden_note = |tone| {
            let note = form::note("", tone);
            note.set_visible(false);
            group.append(&note);
            note
        };
        let starts = hidden_note(Tone::Muted);
        let (all, all_on) = form::switch_row(
            "Open apps at login",
            "All of the apps below that are on. The apps of the system are among them.",
            false,
        );
        group.append(&all);
        let fixed = hidden_note(Tone::Muted);
        let empty = hidden_note(Tone::Muted);
        empty.set_text("No app opens at login");
        let rows = ui::vbox(1);
        group.append(&rows);

        let add = form::action_button(
            "Add an app…",
            "Choose an installed app that opens at login.",
        );
        let undo = form::action_button("Undo remove", "Put back the app that you removed.");
        undo.set_visible(false);
        let buttons = form::row();
        buttons.set_halign(gtk4::Align::Start);
        buttons.append(&add);
        buttons.append(&undo);
        group.append(&buttons);

        let search = gtk4::SearchEntry::builder()
            .placeholder_text("Name of an app")
            .hexpand(true)
            .build();
        ui::entry::adopt(&search, ui::FieldSize::Normal);
        ui::a11y::name(&search, "Find an app");
        let found = ui::list("Apps found");
        found.add_css_class("settings-picker");
        let none = form::note("No other app by that name", Tone::Muted);
        found.set_placeholder(Some(&none));
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .max_content_height(200)
            .propagate_natural_height(true)
            .child(&found)
            .build();
        let body = ui::vbox(2);
        body.add_css_class("settings-picker-box");
        body.append(&search);
        body.append(&scroll);
        let picker = ui::revealer(
            gtk4::RevealerTransitionType::SlideDown,
            posture_tokens::motion::EXPAND,
        );
        picker.set_child(Some(&body));
        group.append(&picker);

        let status = form::note("", Tone::Muted);
        status.set_visible(false);
        group.append(&status);
        group.append(&form::note(
            "Apps that your compositor's config starts cannot be seen here.",
            Tone::Faint,
        ));

        let state = Rc::new(State {
            starts,
            all,
            all_on,
            fixed,
            empty,
            rows,
            switches: RefCell::default(),
            buttons,
            add,
            undo,
            picker,
            search,
            found,
            found_ids: RefCell::default(),
            status,
            shown: RefCell::default(),
            removed: RefCell::default(),
            guard: form::Sync::default(),
            asked: Cell::new(0),
            _folder: RefCell::default(),
        });
        state.connect();
        state.sync_all();
        state.read();
        Login { group, state }
    }

    pub(super) fn refresh(&self) {
        self.state.read();
    }
}

impl State {
    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.all_on.connect_active_notify(move |switch| {
            if let Some(state) = weak.upgrade() {
                let on = switch.is_active();
                state
                    .guard
                    .edit::<Startup>(|s| s.apps = Some(on), || state.sync_all());
            }
        });
        let weak = Rc::downgrade(self);
        self.add.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.show_picker(!state.picker.reveals_child());
            }
        });
        let weak = Rc::downgrade(self);
        self.undo.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.undo();
            }
        });
        let weak = Rc::downgrade(self);
        ui::escape::on(&self.picker, move || {
            weak.upgrade().is_some_and(|state| {
                let open = state.picker.reveals_child();
                if open {
                    state.show_picker(false);
                }
                open
            })
        });
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |_| {
            if let Some(state) = weak.upgrade() {
                state.draw_found();
            }
        });
        // Enter takes the first one found.
        let weak = Rc::downgrade(self);
        self.search.connect_activate(move |_| {
            if let Some(state) = weak.upgrade() {
                // The list follows the text a moment later.
                state.draw_found();
                state.pick(0);
            }
        });
        let weak = Rc::downgrade(self);
        self.found.connect_row_activated(move |_, row| {
            if let Some(state) = weak.upgrade() {
                state.pick(row.index().max(0) as usize);
            }
        });
        // An app's own switch writes there while the page is open.
        if let Some(dir) = own_folder() {
            let weak = Rc::downgrade(self);
            let folder = watch::folder(&dir, move || {
                if let Some(state) = weak.upgrade() {
                    state.read();
                }
            });
            self._folder.replace(Some(folder));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, who: Who) -> Row {
        Row {
            file: format!("{name}.desktop"),
            name: name.into(),
            icon: String::new(),
            who,
            on: true,
            added: who == Who::You,
            fixed: None,
        }
    }

    fn app(name: &str) -> App {
        App {
            id: format!("{name}.desktop"),
            name: name.into(),
            icon: String::new(),
        }
    }

    fn texts(root: &impl IsA<gtk4::Widget>) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = root.as_ref().first_child();
        while let Some(w) = next {
            if w.get_visible() {
                if let Some(label) = w.downcast_ref::<gtk4::Label>() {
                    out.push(label.text().to_string());
                }
                out.extend(texts(&w));
            }
            next = w.next_sibling();
        }
        out
    }

    /// Every state of the page's table.
    #[test]
    fn each_state_says_what_it_is() {
        posture_ui::gtk_test::run("login apps states", || {
            let login = Login::new();
            // What the reading of this test's home finds is not shown.
            login.state.asked.set(100);
            let show = |now: Entries| {
                login.state.show(now);
                (texts(&login.group), login.state.switches.borrow().clone())
            };
            let has = |texts: &[String], words: &str| texts.iter().any(|t| t == words);

            let (texts_, _) = show(Entries::default());
            assert!(has(&texts_, "No app opens at login"));
            assert!(has(&texts_, "Add an app…"));
            assert!(has(&texts_, "Open apps at login"));

            let rows = vec![
                row("Chat", Who::App),
                row("Notes", Who::You),
                row("Keyring", Who::System),
            ];
            let entries = Entries {
                rows,
                more: vec![app("Music")],
                ..Entries::default()
            };
            let (texts_, switches) = show(entries.clone());
            for words in ["Added by the app", "Added by you", "Part of the system"] {
                assert!(has(&texts_, words), "{words}");
            }
            assert_eq!(texts_.iter().filter(|t| *t == "Remove").count(), 1);
            assert!(!has(&texts_, "No app opens at login"));
            assert!(switches.iter().all(|(_, s)| s.parent().is_some()));

            // A row turned off keeps its switch, and so its focus.
            let mut off = entries.clone();
            off.rows[0].on = false;
            let (_, after) = show(off);
            assert_eq!(after, switches);
            assert!(!after[0].1.is_active());

            let (texts_, switches) = show(Entries {
                starts: Starts::Session,
                ..entries.clone()
            });
            assert!(has(&texts_, "Your session starts these itself."));
            assert!(!has(&texts_, "Open apps at login"));
            assert!(switches.iter().all(|(_, s)| s.parent().is_some()));

            let mut held = entries;
            held.fixed = Some(Fixed::Store);
            for row in &mut held.rows {
                row.fixed = Some(Fixed::Store);
            }
            let (texts_, switches) = show(held);
            assert!(has(&texts_, "Set in your Home Manager configuration"));
            assert!(has(&texts_, "Chat"));
            assert!(switches.iter().all(|(_, s)| s.parent().is_none()));
            assert!(!has(&texts_, "Add an app…") && !has(&texts_, "Remove"));
        });
    }

    #[test]
    fn an_app_is_found_by_the_start_of_a_word() {
        let apps = [app("Text Editor"), app("GIMP"), app("Files (Beta)")];
        let names = |q: &str| -> Vec<&str> { find(&apps, q).map(|a| a.name.as_str()).collect() };
        assert_eq!(names("edi"), ["Text Editor"]);
        assert_eq!(names("ed te"), ["Text Editor"]);
        assert_eq!(names("beta"), ["Files (Beta)"]);
        assert_eq!(names("dit"), [""; 0]);
        assert_eq!(names(" ").len(), 3);
    }
}
