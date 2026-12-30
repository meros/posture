//! The card with every window that is put away: a live picture of each, its
//! name, and what can be done with it, in words.
//!
//! One tile is picked, the first when the card opens. The pick follows the
//! pointer and the arrow keys, and it is the keyboard focus too, so a screen
//! reader says what is picked. Enter or a click brings the window, Delete
//! closes it, Escape closes the card.
//!
//! With more windows than fit on the screen as pictures, the card is a plain
//! list that scrolls: a picture the compositor draws is not cut by a list
//! that scrolls under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell as _};

use super::{Covers, Mark, Shelf, corner, narrow, picture_of, place, set_icon, title_of};
use crate::popover;
use posture_base_core::spawn::Timeout;
use posture_base_core::sway::ipc::run_command;
use posture_base_core::sway::put_away::PutAway;
use posture_jump::jump::{card as picture, feed};
use posture_ui::ui;

/// A tile's content, and the picture's height: lower when there are many.
const TILE_W: i32 = 208;
const PICTURE_H: i32 = 130;
const PICTURE_H_MANY: i32 = 84;
/// More windows than this are many.
const MANY: usize = 8;
/// More than this are a list.
const MOST: usize = 12;
/// What a tile takes beside its picture, and the card and the bar beside
/// the tiles, to tell whether they fit on the screen.
const TILE_MORE: (i32, i32) = (16, 80);
const CARD_MORE: (i32, i32) = (48, 140);
/// The plain list.
const LIST_W: i32 = 480;
const LIST_H: i32 = 420;

/// How long the card waits for the keyboard.
const KEYS_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

/// How the windows are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Tiles { columns: usize, picture: i32 },
    List,
}

/// The layout for `count` windows on a `screen`.
fn layout(count: usize, screen: (i32, i32)) -> Layout {
    let many = count > MANY;
    let columns = count.clamp(1, if many { 4 } else { 3 });
    let picture = if many { PICTURE_H_MANY } else { PICTURE_H };
    let rows = count.div_ceil(columns) as i32;
    let w = columns as i32 * (TILE_W + TILE_MORE.0) + CARD_MORE.0;
    let h = rows * (picture + TILE_MORE.1) + CARD_MORE.1;
    if count > MOST || w > screen.0 || h > screen.1 {
        Layout::List
    } else {
        Layout::Tiles { columns, picture }
    }
}

/// Where an arrow key takes the pick: one step, and nowhere past an end.
fn step(at: usize, count: usize, columns: usize, key: gdk::Key) -> Option<usize> {
    let to = match key {
        gdk::Key::Left => at.checked_sub(1),
        gdk::Key::Right => Some(at + 1),
        gdk::Key::Up => at.checked_sub(columns),
        // From above a short last row: its last one.
        gdk::Key::Down if at / columns < (count - 1) / columns => {
            Some((at + columns).min(count - 1))
        }
        gdk::Key::Down => None,
        gdk::Key::Home => Some(0),
        gdk::Key::End => Some(count - 1),
        _ => return None,
    };
    Some(to.filter(|to| *to < count).unwrap_or(at))
}

/// What makes two states of the list the same tiles: which windows, in which
/// order, and what their pictures are of.
fn same_tiles(a: &[Mark], b: &[Mark]) -> bool {
    let key = |m: &Mark| (m.window.con_id, m.window.identifier.clone(), m.window.size);
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| key(a) == key(b))
}

struct Tile {
    root: gtk4::Box,
    title: gtk4::Label,
    detail: gtk4::Label,
    shown: Mark,
}

/// What can be done with a window from its tile.
#[derive(Clone, Copy)]
enum Act {
    Bring,
    Tile,
    Close,
}

impl Act {
    fn command(self, window: &PutAway, output: Option<&str>) -> String {
        match self {
            Act::Bring => window.bring_command(output),
            Act::Tile => window.tile_command(output),
            Act::Close => window.close_command(),
        }
    }
}

/// The card of one bar. The tray owns it; the handlers on its widgets hold
/// it weakly.
pub(super) struct Card {
    shelf: Rc<Shelf>,
    /// The sign it opens from, whose bar takes the keys while it is up.
    sign: glib::WeakRef<gtk4::Button>,
    output: Option<String>,
    screen: (i32, i32),
    popover: gtk4::Popover,
    body: gtk4::Box,
    tiles: RefCell<Vec<Tile>>,
    picked: Cell<usize>,
    columns: Cell<usize>,
    covers: RefCell<Covers>,
    live: Rc<RefCell<picture::Live>>,
    feed: RefCell<Option<feed::Feed>>,
    /// The wait for the keyboard, and what ends it.
    wait: Timeout,
    waiting: RefCell<Option<Box<dyn Fn()>>>,
    /// Which opening an answer is for.
    opening: Cell<u64>,
}

impl Card {
    pub(super) fn new(
        shelf: &Rc<Shelf>,
        sign: &gtk4::Button,
        output: Option<String>,
        screen: (i32, i32),
    ) -> Rc<Card> {
        let (popover, body) = popover::chassis(sign);
        popover.set_halign(gtk4::Align::Start);
        popover.update_property(&[gtk4::accessible::Property::Label("Put-away windows")]);
        let card = Rc::new(Card {
            shelf: shelf.clone(),
            sign: sign.downgrade(),
            output,
            screen,
            popover,
            body,
            tiles: RefCell::default(),
            picked: Cell::new(0),
            columns: Cell::new(1),
            covers: RefCell::new(Covers::None),
            live: Rc::default(),
            feed: RefCell::default(),
            wait: Timeout::default(),
            waiting: RefCell::default(),
            opening: Cell::new(0),
        });
        let weak = Rc::downgrade(&card);
        card.popover.connect_closed(move |_| {
            if let Some(card) = weak.upgrade() {
                card.closed();
            }
        });
        let keys = gtk4::EventControllerKey::new();
        // Before GTK's own arrow keys, which would walk through the buttons.
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(&card);
        keys.connect_key_pressed(move |_, key, _, _| {
            match weak.upgrade().is_some_and(|card| card.key(key)) {
                true => glib::Propagation::Stop,
                false => glib::Propagation::Proceed,
            }
        });
        card.popover.add_controller(keys);
        // A share that starts while the card is up covers what is private.
        let weak = Rc::downgrade(&card);
        shelf.capture.changes().watch(&card.popover, move |_| {
            if let Some(card) = weak.upgrade().filter(|c| c.popover.is_visible()) {
                let at = card.picked_window();
                card.open(at);
            }
        });
        card
    }

    pub(super) fn toggle(self: &Rc<Self>, pick: Option<i64>) {
        if self.popover.is_visible() {
            self.popover.popdown();
        } else {
            self.open(pick);
        }
    }

    /// Open it with the window `pick` picked, or the first.
    pub(super) fn open(self: &Rc<Self>, pick: Option<i64>) {
        let opening = self.opening.get() + 1;
        self.opening.set(opening);
        let weak = Rc::downgrade(self);
        self.shelf.covers(move |covers| {
            let Some(card) = weak.upgrade() else { return };
            if card.opening.get() != opening {
                return;
            }
            card.covers.replace(covers);
            let marks = card.shelf.marks();
            if marks.is_empty() || !card.sign.upgrade().is_some_and(|s| s.is_mapped()) {
                return;
            }
            card.fill(&marks, pick);
            card.take_keys(true);
            card.pop_up();
        });
    }

    fn stop_waiting(&self) {
        self.wait.cancel();
        if let Some(end) = self.waiting.take() {
            end();
        }
    }

    /// Open the popover, once the bar has the keyboard. Its grab keeps the
    /// focus where it is, so on sway a card that opened first never got a
    /// key. A session without a keyboard waits no longer than [`KEYS_WAIT`].
    fn pop_up(self: &Rc<Self>) {
        self.stop_waiting();
        let window = (self.sign.upgrade())
            .and_then(|s| s.root())
            .and_downcast::<gtk4::Window>();
        let Some(window) = window.filter(|w| !w.is_active() && !self.popover.is_visible()) else {
            self.popover.popup();
            self.focus();
            return;
        };
        let opening = self.opening.get();
        let weak = Rc::downgrade(self);
        let open = Rc::new(move || {
            if let Some(card) = weak.upgrade().filter(|c| c.opening.get() == opening)
                && !card.popover.is_visible()
            {
                card.wait.cancel();
                card.popover.popup();
                card.focus();
            }
        });
        let arrived = open.clone();
        let handler = window.connect_is_active_notify(move |w| {
            if w.is_active() {
                arrived();
            }
        });
        let window = window.downgrade();
        let handler = Cell::new(Some(handler));
        self.wait.arm(KEYS_WAIT, move || open());
        self.waiting.replace(Some(Box::new(move || {
            if let (Some(window), Some(handler)) = (window.upgrade(), handler.take()) {
                window.disconnect(handler);
            }
        })));
    }

    /// Keep up with the model while it is open.
    pub(super) fn follow(self: &Rc<Self>, marks: &[Mark]) {
        if !self.popover.is_visible() {
            return;
        }
        if marks.is_empty() {
            self.popover.popdown();
            return;
        }
        let same = {
            let tiles = self.tiles.borrow();
            let shown: Vec<Mark> = tiles.iter().map(|t| t.shown.clone()).collect();
            same_tiles(&shown, marks)
        };
        if same {
            let covers = self.covers.borrow();
            for (tile, mark) in self.tiles.borrow_mut().iter_mut().zip(marks) {
                tile.set(mark, covers.has(&mark.window));
            }
            return;
        }
        let at = self.picked.get();
        let pick = (self.picked_window())
            .filter(|id| marks.iter().any(|m| m.window.con_id == *id))
            .or_else(|| marks.get(at.min(marks.len() - 1)).map(|m| m.window.con_id));
        self.fill(marks, pick);
        self.focus();
    }

    fn picked_window(&self) -> Option<i64> {
        (self.tiles.borrow().get(self.picked.get())).map(|t| t.shown.window.con_id)
    }

    /// The bar takes no keys of its own. While the card is up it has the
    /// keyboard, also when a key opened it and nothing was clicked. A
    /// fullscreen window lies over the bar: then the bar comes above it, or
    /// the keys would go to a card that nobody sees.
    fn take_keys(&self, take: bool) {
        if let Some(window) = (self.sign.upgrade())
            .and_then(|s| s.root())
            .and_downcast::<gtk4::Window>()
            && window.is_layer_window()
        {
            let over = take && self.shelf.sway.snapshot().focused_fullscreen;
            window.set_layer(if over { Layer::Overlay } else { Layer::Top });
            window.set_keyboard_mode(if take {
                KeyboardMode::Exclusive
            } else {
                KeyboardMode::None
            });
        }
    }

    fn closed(&self) {
        self.opening.set(self.opening.get() + 1);
        self.stop_waiting();
        self.take_keys(false);
        self.empty();
    }

    /// The feed before the pictures it draws into.
    fn empty(&self) {
        self.feed.replace(None);
        self.live.replace(picture::Live::default());
        self.tiles.borrow_mut().clear();
        ui::clear_children(&self.body);
    }

    fn fill(self: &Rc<Self>, marks: &[Mark], pick: Option<i64>) {
        self.empty();
        let Some(sign) = self.sign.upgrade() else {
            return;
        };
        let head = ui::hbox(4);
        let title = popover::title("PUT AWAY");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        head.append(&title);
        // One tile is too narrow for both, and says it all by itself.
        if marks.len() > 1 {
            head.append(&ui::text(
                "Press a window to bring it back",
                ui::Text::Caption,
                ui::Tone::Faint,
            ));
        }
        head.add_css_class("bar-shelf-head");
        self.body.append(&head);

        let layout = layout(marks.len(), self.screen);
        let scale = picture::device_scale(&sign);
        let grid = gtk4::Grid::new();
        let columns = match layout {
            Layout::Tiles { columns, .. } => columns,
            Layout::List => 1,
        };
        self.columns.set(columns);
        for (i, mark) in marks.iter().enumerate() {
            let tile = self.tile(i, mark, layout, scale);
            grid.attach(&tile.root, (i % columns) as i32, (i / columns) as i32, 1, 1);
            self.tiles.borrow_mut().push(tile);
        }
        if layout == Layout::List {
            let scroller = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(LIST_H.min(self.screen.1 - CARD_MORE.1).max(1))
                .child(&grid)
                .build();
            self.body.append(&scroller);
        } else {
            self.body.append(&grid);
        }
        let at = marks.iter().position(|m| Some(m.window.con_id) == pick);
        self.pick(at.unwrap_or(0));
        self.feed.replace(feed::show(&self.live, None, scale));
    }

    fn tile(self: &Rc<Self>, at: usize, mark: &Mark, layout: Layout, scale: f64) -> Tile {
        let covered = self.covers.borrow().has(&mark.window);
        let root = ui::window_tile();
        let icon = gtk4::Image::new();
        icon.set_pixel_size(16);
        set_icon(&icon, &mark.icon);
        let title = ui::text("", ui::Text::Body, ui::Tone::Fg);
        ui::set_weight(&title, ui::Weight::Strong);
        let detail = ui::text("", ui::Text::Label, ui::Tone::Muted);
        narrow(&detail, 0);

        let actions = ui::hbox(2);
        ui::window_tile::actions(&actions);
        for (label, act) in [("Tile", Act::Tile), ("Close", Act::Close)] {
            let button =
                ui::button_with(ui::Face::Label(label), ui::Kind::Secondary, ui::Size::Small);
            let spoken = format!("{label} {}", mark.name);
            button.update_property(&[gtk4::accessible::Property::Label(&spoken)]);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(card) = weak.upgrade() {
                    card.act(at, act);
                }
            });
            actions.append(&button);
        }

        let row = ui::hbox(3);
        match layout {
            Layout::Tiles { picture, .. } => {
                let size = (TILE_W, picture);
                let mut live = self.live.borrow_mut();
                // Each window in its own shape, over the start of its title,
                // in a box as high as the others', so that the titles stand
                // on one line.
                let frame = ui::vbox(0);
                frame.set_size_request(size.0, size.1);
                let picture = picture_of(&mark.window, covered, size, scale, &mut live);
                picture.set_halign(gtk4::Align::Start);
                frame.append(&picture);
                root.append(&frame);
                narrow(&title, TILE_W);
                root.append(&title);
                row.append(&icon);
                row.append(&detail);
            }
            Layout::List => {
                root.set_size_request(LIST_W, -1);
                row.append(&icon);
                let words = ui::vbox(0);
                narrow(&title, 0);
                words.append(&title);
                words.append(&detail);
                row.append(&words);
            }
        }
        row.append(&actions);
        root.append(&row);

        let click = gtk4::GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_released(move |_, _, _, _| {
            if let Some(card) = weak.upgrade() {
                card.act(at, Act::Bring);
            }
        });
        root.add_controller(click);
        let motion = gtk4::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        // Motion, not enter: a card that opens under a still pointer keeps
        // the pick it opened with.
        motion.connect_motion(move |_, _, _| {
            if let Some(card) = weak.upgrade().filter(|c| c.picked.get() != at) {
                card.pick(at);
                card.focus();
            }
        });
        root.add_controller(motion);
        let focus = gtk4::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_enter(move |_| {
            if let Some(card) = weak.upgrade() {
                card.pick(at);
            }
        });
        root.add_controller(focus);

        let mut tile = Tile {
            root,
            title,
            detail,
            shown: mark.clone(),
        };
        tile.set(mark, covered);
        tile
    }

    fn pick(&self, at: usize) {
        self.picked.set(at);
        for (i, tile) in self.tiles.borrow().iter().enumerate() {
            ui::set_selected(&tile.root, i == at);
        }
    }

    /// The keyboard follows the pick, and with it the screen reader.
    fn focus(&self) {
        let root = (self.tiles.borrow().get(self.picked.get())).map(|t| t.root.clone());
        if let Some(root) = root {
            root.grab_focus();
        }
    }

    fn act(&self, at: usize, act: Act) {
        // From the model, not from the tile: where the window is now.
        let id = (self.tiles.borrow().get(at)).map(|t| t.shown.window.con_id);
        let Some(mark) = id.and_then(|id| self.shelf.mark(id)) else {
            return;
        };
        let command = act.command(&mark.window, self.output.as_deref());
        // Closing one leaves the card up, for the next one.
        if !matches!(act, Act::Close) {
            self.popover.popdown();
        }
        run_command(&command);
    }

    /// A key on the card. Whether it was one of its own.
    fn key(&self, key: gdk::Key) -> bool {
        let at = self.picked.get();
        let on_tile = (self.tiles.borrow().get(at)).is_some_and(|t| t.root.is_focus());
        match key {
            gdk::Key::Escape => self.popover.popdown(),
            gdk::Key::Delete => self.act(at, Act::Close),
            // On a button they are the button's.
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space if on_tile => {
                self.act(at, Act::Bring);
            }
            _ => {
                let count = self.tiles.borrow().len();
                let Some(to) = (count > 0)
                    .then(|| step(at, count, self.columns.get(), key))
                    .flatten()
                else {
                    return false;
                };
                self.pick(to);
                self.focus();
            }
        }
        true
    }
}

impl Tile {
    fn set(&mut self, mark: &Mark, covered: bool) {
        let title = title_of(mark, covered);
        self.title.set_label(title);
        // The app's name says nothing beside a title that is the same.
        let state = match corner(mark.window.urgent, mark.heard) {
            ui::Corner::Urgent => Some("Wants attention"),
            _ if mark.window.in_sight() => Some("On screen"),
            ui::Corner::Sound => Some("Plays sound"),
            ui::Corner::None => None,
        };
        self.detail.set_label(state.unwrap_or(&mark.name));
        let spoken = format!("{}, {title}, {}", mark.name, place(&mark.window));
        self.root
            .update_property(&[gtk4::accessible::Property::Label(&spoken)]);
        self.shown = mark.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{shelf, window};
    use super::*;

    #[test]
    fn pictures_as_long_as_they_fit_and_a_list_after_that() {
        let big = (1920, 1080);
        let tiles = |columns, picture| Layout::Tiles { columns, picture };
        assert_eq!(layout(1, big), tiles(1, PICTURE_H));
        assert_eq!(layout(3, big), tiles(3, PICTURE_H));
        assert_eq!(layout(8, big), tiles(3, PICTURE_H));
        assert_eq!(layout(12, big), tiles(4, PICTURE_H_MANY));
        assert_eq!(layout(13, big), Layout::List);
        // A small screen, and one on its side.
        assert_eq!(layout(3, (1280, 720)), tiles(3, PICTURE_H));
        assert_eq!(layout(12, (1280, 600)), Layout::List);
        assert_eq!(layout(4, (640, 1200)), Layout::List);
    }

    #[test]
    fn the_arrows_walk_the_tiles_and_stop_at_the_ends() {
        use gdk::Key;
        // Five in rows of three.
        let go = |at, key| step(at, 5, 3, key).unwrap();
        assert_eq!(go(0, Key::Right), 1);
        assert_eq!(go(2, Key::Right), 3);
        assert_eq!(go(4, Key::Right), 4);
        assert_eq!(go(0, Key::Left), 0);
        assert_eq!(go(1, Key::Down), 4);
        assert_eq!(go(2, Key::Down), 4);
        assert_eq!(go(4, Key::Up), 1);
        assert_eq!(go(1, Key::Up), 1);
        assert_eq!((go(3, Key::Home), go(0, Key::End)), (0, 4));
        assert_eq!(step(0, 5, 3, Key::a), None);
    }

    #[test]
    fn a_new_title_keeps_the_tiles_and_a_new_window_does_not() {
        posture_ui::gtk_test::run("shelf card follows", || {
            let shelf = shelf(vec![window(1, "notes"), window(2, "foot")]);
            let sign = gtk4::Button::new();
            let card = Card::new(&shelf, &sign, None, (1920, 1080));
            let mut marks = shelf.marks();
            card.fill(&marks, Some(2));
            assert_eq!((card.picked.get(), card.picked_window()), (1, Some(2)));
            let tile = card.tiles.borrow()[0].root.clone();
            assert!(!tile.has_css_class("selected"));

            let old = marks.clone();
            marks[0].window.title = "renamed".into();
            assert!(same_tiles(&old, &marks));
            assert!(!same_tiles(&old, &marks[..1]));
            card.tiles.borrow_mut()[0].set(&marks[0], false);
            assert_eq!(card.tiles.borrow()[0].title.label(), "renamed");
            card.tiles.borrow_mut()[0].set(&marks[0], true);
            assert_eq!(card.tiles.borrow()[0].title.label(), "Private window");
            drop((tile, card));
            posture_ui::gtk_test::assert_freed("shelf card", sign);
        });
    }
}
