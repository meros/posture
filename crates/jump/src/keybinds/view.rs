//! The sheet on the screen: one card on the output in use, with the keyboard,
//! so that typing searches it and Escape puts it away.
//!
//! The groups stand at the left, the keys of the chosen one at the right. The
//! card is as large as its largest group and keeps that size, whichever group
//! or search is in it. The search field has the focus all the time: the
//! arrows choose the group from there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::KeyboardMode;

use posture_base_core::spawn::Timeout;
use posture_base_core::sway::ipc;
use posture_ui::shell::{Namespace, Surface};
use posture_ui::ui::{self, Text, Tone};

use super::{Row, Sheet, foot, matching, parse, sheet};

/// How long Super must be down before `show` brings the sheet.
///
/// `show` and `hide` are for a key that is held, and Super is also the
/// modifier on every binding: without the wait the sheet would flash at the
/// leading edge of `⌘ b`. A key of its own uses `toggle`, which does not wait.
const HOLD: Duration = Duration::from_millis(1000);

/// What the card leaves free of its output's height, for the bar and air.
const MARGIN: i32 = 120;

/// The page of the stack that has what a search found.
const FOUND: &str = "found";

/// The two ways to print the keys the config has.
#[derive(Default, PartialEq)]
struct Sheets {
    /// Families on one row: what an empty search shows.
    short: Sheet,
    /// Every key that goes somewhere of its own on its own row: what a search
    /// looks in.
    long: Sheet,
    foot: String,
}

pub struct Keybinds {
    surface: Surface,
    search: gtk4::SearchEntry,
    book: Book,
    foot: gtk4::Label,
    sheets: RefCell<Sheets>,
    /// The sheet is still wanted. Cleared by a hide, so a config that arrives
    /// after it opens nothing.
    wanted: Cell<bool>,
    hold: Timeout,
}

impl Keybinds {
    pub fn new(app: &gtk4::Application) -> Rc<Self> {
        let surface = Surface::builder(app, Namespace::Keybinds)
            .fill()
            .keyboard(KeyboardMode::Exclusive)
            .card(ui::Card::Floating)
            .build();
        let card = surface.card().clone();
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Center);
        card.set_vexpand(true);
        card.add_css_class("keybinds-card");

        let search = gtk4::SearchEntry::builder()
            .placeholder_text("Search for a key or what it does")
            .search_delay(0)
            .build();
        ui::entry::adopt(&search, ui::FieldSize::Normal);
        let book = Book::new();
        let foot = ui::text("", Text::Label, Tone::Faint);
        foot.set_halign(gtk4::Align::Center);

        let content = ui::vbox(5);
        content.append(&search);
        content.append(&book.root);
        content.append(&foot);
        card.append(&content);
        surface.set_content(&content);

        let this = Rc::new(Keybinds {
            surface,
            search,
            book,
            foot,
            sheets: RefCell::default(),
            wanted: Cell::new(false),
            hold: Timeout::default(),
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.find();
            }
        });
        let weak = Rc::downgrade(self);
        self.book.groups.connect_row_selected(move |_, row| {
            if let (Some(this), Some(row)) = (weak.upgrade(), row) {
                // A group clicked during a search ends the search.
                this.search.set_text("");
                this.book.open(row.index());
            }
        });
        let weak = Rc::downgrade(self);
        self.surface.connect_backdrop_click(move || {
            if let Some(this) = weak.upgrade() {
                this.hide();
            }
        });
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| match weak.upgrade() {
            Some(this) if this.pressed(key) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        self.surface.window().add_controller(keys);
    }

    /// The keys that are not for the search field. Says whether `key` was one.
    fn pressed(&self, key: gtk4::gdk::Key) -> bool {
        use gtk4::gdk::Key;
        match key {
            Key::Escape if !self.search.text().is_empty() => self.search.set_text(""),
            Key::Escape => self.hide(),
            Key::Down | Key::Up if self.search.text().trim().is_empty() => {
                self.book.step(if key == Key::Down { 1 } else { -1 });
            }
            Key::Down => self.book.scroll(|at| at.step_increment()),
            Key::Up => self.book.scroll(|at| -at.step_increment()),
            Key::Page_Down => self.book.scroll(|at| at.page_increment()),
            Key::Page_Up => self.book.scroll(|at| -at.page_increment()),
            _ => return false,
        }
        true
    }

    /// A key that is held went down: open once it has been down for [`HOLD`].
    pub fn show(self: &Rc<Self>) {
        if self.surface.is_shown() || self.hold.is_armed() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.hold.arm(HOLD, move || {
            if let Some(this) = weak.upgrade() {
                this.open();
            }
        });
    }

    /// Put the sheet away, or stop one that is on its way.
    pub fn hide(&self) {
        self.wanted.set(false);
        self.hold.cancel();
        if self.surface.is_shown() {
            self.surface.hide();
        }
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.wanted.get() {
            self.hide();
        } else {
            self.open();
        }
    }

    /// Read the config the compositor has now, and show its keys.
    fn open(self: &Rc<Self>) {
        self.wanted.set(true);
        let weak = Rc::downgrade(self);
        posture_base_core::spawn::spawn_work(ipc::config_text, move |config| {
            let Some(this) = weak.upgrade() else { return };
            if !this.wanted.get() {
                return;
            }
            match config {
                Ok(config) => this.reveal(&config),
                Err(e) => {
                    this.wanted.set(false);
                    log::warn!("keybinds: {e}");
                }
            }
        });
    }

    fn reveal(&self, config: &str) {
        let bindings = parse(config);
        let names = posture_model::store::with(|s| s.names());
        let sheets = Sheets {
            short: sheet(&bindings, &names, false),
            long: sheet(&bindings, &names, true),
            foot: foot(&bindings),
        };
        self.foot.set_text(&sheets.foot);
        self.search.set_text("");
        let same = *self.sheets.borrow() == sheets;
        if !same {
            self.book.fill(&sheets.short);
            self.sheets.replace(sheets);
        }
        self.book.select(0);
        self.surface.show_on_focused_output();
        if let Some(monitor) = self.surface.monitor() {
            self.book
                .fit((monitor.geometry().height() - 2 * MARGIN).max(MARGIN));
        }
        self.surface.window().present();
        self.search.grab_focus();
    }

    /// Show what is in the search field, or the chosen group when it is empty.
    fn find(&self) {
        let query = self.search.text();
        if query.trim().is_empty() {
            self.book.back();
        } else {
            self.book
                .show_found(&matching(&self.sheets.borrow().long, &query));
        }
    }
}

/// The groups, and the keys of one of them.
struct Book {
    root: gtk4::Box,
    groups: gtk4::ListBox,
    pages: gtk4::Stack,
    /// Each group's scroller, in the order of `groups`.
    lists: RefCell<Vec<gtk4::ScrolledWindow>>,
    found: gtk4::Box,
    found_list: gtk4::ScrolledWindow,
    /// The group that is open, or was when a search began.
    at: Cell<i32>,
}

impl Book {
    fn new() -> Book {
        let groups = ui::list("Groups of keys");
        groups.set_selection_mode(gtk4::SelectionMode::Single);
        groups.add_css_class("keybinds-groups");
        // As large as the largest page, so the card keeps its size.
        let pages = gtk4::Stack::builder().hexpand(true).build();
        pages.add_css_class("keybinds-page");
        // Not measured by its rows: a search never makes the card grow.
        let found = ui::vbox(5);
        let found_list = scroller(&found);
        pages.add_named(&ui::scroll_fade(&found_list), Some(FOUND));
        let root = ui::hbox(6);
        root.append(&groups);
        root.append(&pages);
        Book {
            root,
            groups,
            pages,
            lists: RefCell::default(),
            found,
            found_list,
            at: Cell::new(0),
        }
    }

    /// Print `sheet` into the book, replacing what was there.
    fn fill(&self, sheet: &Sheet) {
        ui::clear_children(&self.groups);
        for index in 0..self.lists.take().len() {
            if let Some(page) = self.pages.child_by_name(&index.to_string()) {
                self.pages.remove(&page);
            }
        }
        for (index, (section, rows)) in sheet.iter().enumerate() {
            let group = gtk4::ListBoxRow::new();
            // The search field keeps the focus, also after a click here.
            group.set_focusable(false);
            group.set_child(Some(&ui::row("", section.title(), "").root));
            self.groups.append(&group);
            let list = scroller(&lines(rows));
            list.set_propagate_natural_height(true);
            list.set_propagate_natural_width(true);
            self.pages
                .add_named(&ui::scroll_fade(&list), Some(&index.to_string()));
            self.lists.borrow_mut().push(list);
        }
    }

    /// No list is taller than `height`: it scrolls from there.
    fn fit(&self, height: i32) {
        for list in self.lists.borrow().iter() {
            list.set_max_content_height(height);
        }
    }

    fn select(&self, group: i32) {
        self.groups
            .select_row(self.groups.row_at_index(group).as_ref());
        self.open(group);
    }

    /// Show `group`'s keys, from the top.
    fn open(&self, group: i32) {
        self.at.set(group);
        self.pages.set_visible_child_name(&group.to_string());
        self.scroll(|at| -at.value());
    }

    /// The group `by` rows further down.
    fn step(&self, by: i32) {
        let last = self.lists.borrow().len() as i32 - 1;
        self.select((self.at.get() + by).clamp(0, last.max(0)));
    }

    /// Scroll the list that shows by what `by` says.
    fn scroll(&self, by: impl Fn(&gtk4::Adjustment) -> f64) {
        let lists = self.lists.borrow();
        let shown = match self.pages.visible_child_name() {
            Some(name) if name == FOUND => Some(&self.found_list),
            _ => lists.get(self.at.get() as usize),
        };
        if let Some(list) = shown {
            let at = list.vadjustment();
            at.set_value(at.value() + by(&at));
        }
    }

    /// Show what a search found, in all groups, each under its heading.
    fn show_found(&self, sheet: &Sheet) {
        ui::clear_children(&self.found);
        for (section, rows) in sheet {
            let group = ui::vbox(2);
            group.append(&ui::overline(&section.title().to_uppercase(), Tone::Muted));
            group.append(&lines(rows));
            self.found.append(&group);
        }
        if sheet.is_empty() {
            self.found
                .append(&ui::text("No key does that", Text::Body, Tone::Muted));
        }
        self.groups.unselect_all();
        self.pages.set_visible_child_name(FOUND);
        self.scroll(|at| -at.value());
    }

    /// Back from a search to the group that was open.
    fn back(&self) {
        self.select(self.at.get());
    }
}

fn scroller(content: &gtk4::Box) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(content)
        .build()
}

/// What each key does, with the keys at the end of the line.
fn lines(rows: &[Row]) -> gtk4::Box {
    let list = ui::vbox(2);
    for row in rows {
        let line = ui::hbox(4);
        let label = ui::text(&row.label, Text::Label, Tone::Fg);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        // A command without a name is printed as it is, however long.
        label.set_max_width_chars(48);
        if row.label.chars().count() > 48 {
            label.set_tooltip_text(Some(&row.label));
        }
        line.append(&label);
        for cap in &row.keys {
            line.append(&ui::key(cap));
        }
        list.append(&line);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_model::store::Names;
    use posture_ui::gtk_test;

    const CONFIG: &str = "\
bindsym Mod4+Return exec foot
bindsym Mod4+b workspace number 19:music
bindsym Mod4+Shift+b move container to workspace number 19:music
bindsym Mod4+Left focus left
";

    /// The config is read at each opening: when it has changed, the rows that
    /// are replaced must be freed, and so must those of a search.
    #[test]
    fn a_refilled_book_frees_the_old_rows() {
        gtk_test::run("key sheet refill", || {
            let sheet = sheet(&parse(CONFIG), &Names::default(), false);
            let book = Book::new();
            book.fill(&sheet);
            book.select(0);
            book.show_found(&sheet);
            let old = [
                gtk_test::watch_children(&book.groups),
                gtk_test::watch_children(&book.found),
                gtk_test::watch(&book.lists.borrow()[0]),
            ];
            book.fill(&sheet);
            book.show_found(&sheet);
            for (old, what) in old.iter().zip(["groups", "found rows", "a group's list"]) {
                old.assert_gone(what);
            }
            let root = book.root.clone();
            drop(book);
            gtk_test::assert_freed("key sheet", root);
        });
    }

    #[test]
    fn the_arrows_stop_at_the_ends_and_a_search_comes_back_to_its_group() {
        gtk_test::run("key sheet groups", || {
            let sheet = sheet(&parse(CONFIG), &Names::default(), false);
            assert_eq!(sheet.len(), 3);
            let book = Book::new();
            book.fill(&sheet);
            let page = || {
                book.pages
                    .visible_child_name()
                    .unwrap_or_default()
                    .to_string()
            };
            book.select(0);
            book.step(-1);
            assert_eq!(page(), "0");
            book.step(1);
            book.step(1);
            book.step(1);
            assert_eq!(page(), "2");
            book.show_found(&sheet);
            assert_eq!(page(), FOUND);
            assert!(book.groups.selected_row().is_none());
            book.back();
            assert_eq!(page(), "2");
            assert_eq!(book.groups.selected_row().map(|r| r.index()), Some(2));
        });
    }
}
