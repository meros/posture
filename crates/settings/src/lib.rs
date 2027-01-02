//! Settings: a surface of its own (`window.rs`), a sidebar of panes and the
//! chosen pane at full height beside it.
//!
//! Settings used to be a deck page in the Helm card, reached from a button
//! among 25 others and read through a 420 px scroller under ten tab chips.
//! The Helm is for what is done now; this is for what is configured once,
//! and it gets the room for it. It wears the Helm's glass (the same layer
//! namespace), so the Glass pane still changes the surface it is drawn on,
//! live.
//!
//! The panes (`panes/`) are in four groups, in the order people look for them
//! (`table.rs`): Connections, Look, Desktop, This computer. Most edit
//! `posture_model::store::Settings`, one file with one to three sections each
//! (Glass keeps its own file, `panes/glass.rs`; Displays keeps its profiles
//! in the `displays` section, `panes/displays.rs`). System shows the
//! computer's facts (`panes/system.rs`), and Troubleshooting the reports and
//! crashes on it (`panes/quality.rs`); they edit nothing. The page to open
//! first is the one that was open last (`last.rs`). Every settings pane applies live
//! and saves after the fact, and each has one Reset that puts the defaults
//! back and removes its sections from the file, so there is always a way
//! out of a setting that turned out to be wrong.
//!
//! What is deliberately not here: the bar's position and height (a layout
//! the whole stylesheet is built around), and anything done now rather than
//! configured, which is the Helm's. A setting earns a row when it is a
//! matter of taste that a rebuild is too slow a loop for.

#[cfg(test)]
mod index_tests;
mod last;
mod marks;
mod panes;
mod reveal;
mod search;
mod sidebar;
mod table;
#[cfg(test)]
mod tests;
pub mod window;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use panes::{Demo, View};

use marks::Mark;
use sidebar::{fill, first_selectable, keep_gutter, keep_selected_in_view, sidebar_scroller};
use table::PANES;
pub use table::{Services, install_search, pane_prefixes, prefixes};

/// What to open settings on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    /// Wherever it was last.
    Last,
    /// A pane, by its stack name.
    Pane(&'static str),
    /// A row of the search index, by its identifier (`posture_settings_kit::search::Target::id`).
    Row(String),
    /// The search, with this typed into it.
    Search(String),
}

/// Whether `id` names a row that the settings have ([`Open::Row`]).
pub fn has_row(id: &str) -> bool {
    install_search();
    posture_settings_kit::search::Target::from_id(id).is_some()
}

type OnPage = Rc<RefCell<Option<Box<dyn Fn(&str)>>>>;

pub struct SettingsSection {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    nav: gtk4::ListBox,
    results: gtk4::ListBox,
    /// Each hit's target (`posture_settings_kit::search::Target::id`), by its row's index.
    hits: RefCell<Vec<String>>,
    nav_scroller: gtk4::ScrolledWindow,
    results_scroller: gtk4::ScrolledWindow,
    /// The sidebar row of each pane, by stack name.
    rows: Vec<(&'static str, gtk4::ListBoxRow)>,
    stack: gtk4::Stack,
    /// The pane's scroller, one for every pane: back to the top when the
    /// pane changes.
    pane_scroller: gtk4::ScrolledWindow,
    title: gtk4::Label,
    /// What a Helm page among the search hits opens: the Helm, on it.
    on_page: OnPage,
    /// Every row that edits the settings file, with its keys and the way
    /// back it shows while the file changes it from the system's
    /// (`mark_changed`).
    marks: RefCell<Vec<Mark>>,
    /// The line at the foot of each pane that says what the mark is, by the
    /// pane's stack name.
    legends: RefCell<Vec<(&'static str, gtk4::Label)>>,
    /// Itself, for the handlers a pane gets when it is built.
    me: std::rc::Weak<SettingsSection>,
    services: Services,
    // Each pane is built the first time it is shown: all of them at once were
    // about 4 000 widgets, kept for the life of the process, for a surface
    // that is open a few minutes a week and on one pane at a time.
    built: RefCell<Vec<(&'static str, Rc<dyn View>)>>,
    /// Counts the rest of the arrows on a page's name.
    rest: posture_base_core::spawn::Timeout,
}

/// The pane settings open on before any other was open.
const FIRST: &str = "look";

/// How long the arrows rest on a page's name before it opens.
const REST: std::time::Duration = std::time::Duration::from_millis(200);

impl SettingsSection {
    /// Settings on Appearance, whose panes read `services`.
    pub fn new(services: &Services) -> Rc<Self> {
        Self::on(FIRST, services)
    }

    /// Settings on the pane `first`, or on Appearance when this computer has
    /// no such pane.
    fn on(first: &str, services: &Services) -> Rc<Self> {
        install_search();

        let stack = posture_ui::ui::page_stack(
            gtk4::StackTransitionType::Crossfade,
            posture_tokens::motion::EXPAND,
        );
        stack.set_vhomogeneous(false);
        stack.set_hexpand(true);

        // ── The sidebar: search over the panes' rows, then the panes ─────────
        let search = gtk4::SearchEntry::new();
        posture_ui::ui::entry::adopt(&search, posture_ui::ui::FieldSize::Normal);
        search.set_placeholder_text(Some("Search settings"));
        posture_ui::ui::a11y::name(&search, "Search settings");
        search.add_css_class("settings-search");

        let nav = posture_ui::ui::list("Settings pages");
        nav.set_selection_mode(gtk4::SelectionMode::Single);
        let host = posture_host::Host::here();
        let rows = fill(&nav, PANES.iter().filter(|p| p.is_on(host)));
        let nav_scroller = sidebar_scroller(&nav);
        keep_selected_in_view(&nav_scroller, &nav);

        let results = posture_ui::ui::list("Settings found");
        results.set_selection_mode(gtk4::SelectionMode::Browse);
        results.add_css_class("settings-hits");
        let results_scroller = sidebar_scroller(&results);
        results_scroller.set_visible(false);

        let sidebar = posture_ui::ui::vbox(3);
        sidebar.add_css_class("settings-sidebar");
        sidebar.append(&search);
        sidebar.append(&nav_scroller);
        sidebar.append(&results_scroller);

        // ── The pane: its title, and the pane at the surface's full height ──
        let title = posture_ui::ui::text("", posture_ui::ui::Text::Title, posture_ui::ui::Tone::Fg);
        title.set_halign(gtk4::Align::Start);
        title.add_css_class("settings-title");
        title.set_xalign(0.0);
        // Horizontal External keeps a wide row from widening the card; the
        // pane scrolls on its own, whatever the sidebar does.
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_width(false)
            .hexpand(true)
            .vexpand(true)
            .child(&stack)
            .build();
        keep_gutter(&scroller, &stack);
        let content = posture_ui::ui::vbox(3);
        content.set_hexpand(true);
        content.append(&title);
        content.append(&scroller);

        let root = posture_ui::ui::hbox(0);
        root.add_css_class("settings-pane");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.append(&sidebar);
        root.append(&posture_ui::ui::separator(gtk4::Orientation::Vertical));
        root.append(&content);

        let this = Rc::new_cyclic(|me| SettingsSection {
            root,
            search,
            nav,
            results,
            hits: RefCell::default(),
            nav_scroller,
            results_scroller,
            rows,
            stack,
            pane_scroller: scroller,
            title,
            on_page: OnPage::default(),
            marks: RefCell::default(),
            legends: RefCell::default(),
            me: me.clone(),
            services: services.clone(),
            built: RefCell::default(),
            rest: posture_base_core::spawn::Timeout::new(),
        });
        this.wire();
        this.install_marks();
        let first = this.rows.iter().find(|(name, _)| *name == first);
        this.show(first.map_or(FIRST, |(name, _)| name));
        this
    }

    /// Build the pane `name` if it is not yet, and say whether there is
    /// such a pane.
    fn ensure_pane(&self, name: &str) -> bool {
        if self.stack.child_by_name(name).is_some() {
            return true;
        }
        let Some(pane) = PANES.iter().find(|p| p.name == name) else {
            return false;
        };
        let view = (pane.build)(&self.services);
        self.stack.add_named(view.widget(), Some(name));
        self.built.borrow_mut().push((pane.name, view));
        self.mark_pane(name);
        true
    }

    fn wire(self: &Rc<Self>) {
        {
            // The arrows select each page they pass: it opens once they rest
            // on it, so that what it starts (a search for devices) starts
            // for the page that was meant. A click and Enter open it at once.
            let weak = Rc::downgrade(self);
            self.nav.connect_row_selected(move |_, _| {
                let Some(this) = weak.upgrade() else { return };
                let weak = weak.clone();
                this.rest.arm(REST, move || {
                    if let Some(this) = weak.upgrade() {
                        this.open_selected();
                    }
                });
            });
            let weak = Rc::downgrade(self);
            self.nav.connect_row_activated(move |_, _| {
                if let Some(this) = weak.upgrade() {
                    this.open_selected();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.search.connect_search_changed(move |entry| {
                if let Some(this) = weak.upgrade() {
                    this.search_for(entry.text().trim());
                }
            });
        }
        {
            // Enter takes the first hit; Down walks into the hits.
            let weak = Rc::downgrade(self);
            self.search.connect_activate(move |entry| {
                let Some(this) = weak.upgrade() else {
                    return;
                };
                // The entry says `search-changed` a moment after the last
                // key, so an Enter typed straight after the query found the
                // hits of the query before it, or none. Search for what is
                // in the field now, then take the first hit.
                this.search_for(entry.text().trim());
                if let Some(row) = this.results.row_at_index(0) {
                    this.open_hit(&row);
                }
            });
            let keys = gtk4::EventControllerKey::new();
            let weak = Rc::downgrade(self);
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(this) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                if key != gtk4::gdk::Key::Down {
                    return glib::Propagation::Proceed;
                }
                let list = if this.results_scroller.is_visible() {
                    &this.results
                } else {
                    &this.nav
                };
                match list.selected_row().or_else(|| first_selectable(list)) {
                    Some(row) => {
                        row.grab_focus();
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                }
            });
            self.search.add_controller(keys);
        }
        // Tab leaves a list for the pane, Shift+Tab goes back to the
        // search: the arrows walk the rows. Left to GTK, Tab stepped to the
        // next row and, the row being the selection, to the next pane, so
        // the pane's controls were reached only past every pane in turn.
        for list in [&self.nav, &self.results] {
            let keys = gtk4::EventControllerKey::new();
            keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak = Rc::downgrade(self);
            keys.connect_key_pressed(move |_, key, _, _| {
                use gtk4::gdk::Key;
                let Some(this) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                match key {
                    Key::Tab => {
                        this.focus_pane();
                        glib::Propagation::Stop
                    }
                    Key::ISO_Left_Tab => {
                        this.search.grab_focus();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            list.add_controller(keys);
        }
        {
            let weak = Rc::downgrade(self);
            self.results.connect_row_activated(move |_, row| {
                if let Some(this) = weak.upgrade() {
                    this.open_hit(row);
                }
            });
        }
    }

    /// Open the page that is selected in the list.
    fn open_selected(&self) {
        self.rest.cancel();
        let Some(row) = self.nav.selected_row() else {
            return;
        };
        let Some((name, _)) = self.rows.iter().find(|(_, r)| *r == row) else {
            return;
        };
        self.ensure_pane(name);
        // A pane opens at its top. The scroller is shared, so the next pane
        // opened where the last was left, its first group out of view. A
        // search hit scrolls to its row after this, once the row is laid out.
        if self.stack.visible_child_name().as_deref() != Some(*name) {
            self.pane_scroller.vadjustment().set_value(0.0);
        }
        self.stack.set_visible_child_name(name);
        if let Some(pane) = PANES.iter().find(|p| p.name == *name) {
            self.title.set_label(pane.title);
        }
    }

    /// What a Helm page among the search hits opens (`:wifi` and the rest).
    pub fn set_on_page(&self, f: impl Fn(&str) + 'static) {
        *self.on_page.borrow_mut() = Some(Box::new(f));
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Put the keyboard on the first control of the pane on screen.
    fn focus_pane(&self) {
        self.open_selected();
        if let Some(page) = self.stack.visible_child() {
            page.child_focus(gtk4::DirectionType::TabForward);
        }
    }

    /// Open `what`.
    pub fn open(&self, what: &Open) {
        match what {
            Open::Last => {}
            Open::Pane(name) => self.show(name),
            Open::Row(id) => {
                self.reveal(id);
            }
            Open::Search(text) => {
                self.search.set_text(text);
                self.search.grab_focus();
                self.search.set_position(-1);
            }
        }
    }

    /// Switch to a pane by its stack name. Unknown names are ignored.
    pub fn show(&self, name: &str) {
        if let Some((_, row)) = self.rows.iter().find(|(n, _)| *n == name) {
            self.ensure_pane(name);
            // The selection says which page is on the screen, so the sidebar
            // and the pane cannot disagree.
            self.nav.select_row(Some(row));
            self.open_selected();
        } else {
            log::warn!("settings: no pane named {name}");
        }
    }

    /// Note the page on the screen as the one to open next time.
    fn remember(&self) {
        if let Some(name) = self.stack.visible_child_name() {
            last::keep(&name);
        }
    }

    /// The Displays pane's apply, for the render harness.
    pub fn demo_displays(&self) {
        self.demo(Demo::Apply);
    }

    /// Every Displays dropdown choice in turn, for the stall script.
    pub fn demo_displays_cycle(&self) {
        self.demo(Demo::Cycle);
    }

    fn demo(&self, demo: Demo) {
        self.ensure_pane("displays");
        if let Some(displays) = self.view("displays") {
            displays.demo(demo);
        }
    }

    fn view(&self, name: &str) -> Option<Rc<dyn View>> {
        let built = self.built.borrow();
        built
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, view)| view.clone())
    }

    /// Re-read one pane from what it edits, by its stack name, if it is
    /// built (one that is not reads it when it is).
    fn refresh_pane(&self, name: &str) {
        if let Some(view) = self.view(name) {
            view.refresh();
        }
    }

    /// Re-read every built pane from what it edits. Settings refreshes
    /// them when it opens.
    pub fn refresh(&self) {
        for pane in &PANES {
            self.refresh_pane(pane.name);
        }
    }
}
