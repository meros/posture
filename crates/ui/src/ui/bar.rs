//! The bar's components: categorical tones, the segmented track and its
//! segments, marks, the meter, the rail, and the receded group.
//!
//! `ui::segmented()`, `ui::segment::adopt(&w, quiet)`, `ui::mark(child,
//! quiet)`, `ui::mark::adopt(&b, quiet)`, `ui::meter::adopt(&area)`, `ui::rail(slot)`; the
//! `set_*` below at runtime.

use gtk4::prelude::*;
use gtk4::{Align, Orientation};

use super::class::{swap, toggle};

/// The categorical slots (§3.1): identity only, 1-based.
pub const CATEGORIES: usize = 6;

/// Text in a categorical tone, `n` in 1..=6; anything else clears it.
pub fn set_category(w: &impl IsA<gtk4::Widget>, n: usize) {
    let family: Vec<String> = (1..=CATEGORIES).map(|i| format!("ui-cat-{i}")).collect();
    let one = (1..=CATEGORIES).contains(&n).then(|| format!("ui-cat-{n}"));
    swap(w, family.iter().map(String::as_str), one.as_deref());
}

/// A precision 6 px geometric indicator dot in a categorical tone (`n` in
/// 1..=6; anything else falls back to the muted text tone). Optically
/// centred at every DPI without carrying font-metric weight.
pub fn dot(n: usize) -> gtk4::Box {
    let d = gtk4::Box::builder()
        .valign(Align::Center)
        .halign(Align::Center)
        .css_classes(["ui-dot"])
        .build();
    if (1..=CATEGORIES).contains(&n) {
        d.add_css_class(&format!("cat-{n}"));
    }
    d
}

/// A quiet, vertically inset hairline separating distinct functional groups
/// inside a segmented bar track (never between sibling icons in one group).
pub fn bar_divider() -> gtk4::Box {
    gtk4::Box::builder()
        .valign(Align::Center)
        .css_classes(["ui-bar-divider"])
        .build()
}

pub mod hazard {
    use gtk4::prelude::*;

    use super::toggle;

    /// Make `w` a bar hazard capsule: warning-tinted pill at rest, solid
    /// danger pill when `danger` is set (recording).
    pub fn adopt(w: &impl IsA<gtk4::Widget>, danger: bool) {
        w.add_css_class("ui-hazard");
        toggle(w, "danger", danger);
    }
}

/// Step a group back as a whole, or bring it forward.
pub fn set_receded(w: &impl IsA<gtk4::Widget>, receded: bool) {
    toggle(w, "ui-receded", receded);
}

pub mod meter {
    use gtk4::prelude::*;

    /// A Cairo-drawn meter: its `color()` is the accent fill.
    pub fn adopt(area: &gtk4::DrawingArea) {
        area.add_css_class("ui-meter");
    }
}

/// A pill tray holding segments; each segment sits slightly inset so
/// active selections float as rounded capsules instead of hard-edged cells.
pub fn segmented() -> gtk4::Box {
    let b = gtk4::Box::new(Orientation::Horizontal, posture_tokens::space(1));
    b.add_css_class("ui-segmented");
    b
}

pub mod segment {
    use gtk4::prelude::*;

    /// Make `w` a segment. `quiet` keeps its label muted until it is
    /// selected or under the pointer.
    pub fn adopt(w: &impl IsA<gtk4::Widget>, quiet: bool) {
        w.add_css_class("ui-segment");
        super::set_quiet(w, quiet);
    }

    /// Make `w` an elevated standalone segment (the center decision slot),
    /// stepped one level above resting glass trays so an active alert or
    /// interjection reads unmistakably over any wallpaper.
    pub fn adopt_elevated(w: &impl IsA<gtk4::Widget>) {
        w.add_css_class("ui-segment");
        w.add_css_class("elevated");
    }
}

/// A segment's or a mark's label one level down (muted, or faint on a
/// mark) until the pointer or the selection brings it up.
pub fn set_quiet(w: &impl IsA<gtk4::Widget>, quiet: bool) {
    toggle(w, "quiet", quiet);
}

/// Where a segment stands in its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Idle,
    /// What its screen shows.
    Current,
    /// Current, on the screen holding input.
    Focused,
}

pub fn set_selection(w: &impl IsA<gtk4::Widget>, s: Selection) {
    toggle(w, "current", s != Selection::Idle);
    toggle(w, "focused", s == Selection::Focused);
}

/// The one red: act now (an urgent workspace, a dying battery).
pub fn set_danger(w: &impl IsA<gtk4::Widget>, danger: bool) {
    toggle(w, "danger", danger);
}

/// A quiet button straight on thin glass: no fill at rest, muted, ink
/// under the pointer. `quiet` sits it one level lower, at faint.
pub fn mark(child: &impl IsA<gtk4::Widget>, quiet: bool) -> gtk4::Button {
    let b = gtk4::Button::builder().child(child).build();
    mark::adopt(&b, quiet);
    b
}

pub mod mark {
    use gtk4::prelude::*;

    /// Make a button the caller built a mark.
    pub fn adopt(b: &(impl IsA<gtk4::Button> + IsA<gtk4::Widget>), quiet: bool) {
        b.add_css_class("ui-mark");
        super::set_quiet(b, quiet);
    }
}

/// What the corner of a [`WindowMark`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    None,
    /// The window plays sound.
    Sound,
    /// It asks for attention; the mark goes to the one red with it.
    Urgent,
}

/// A window that comes and goes, as a mark: its app's icon, a line under it
/// while the window is on screen, and a corner for what else it says. Each
/// is a shape, so the mark reads without colour.
pub struct WindowMark {
    pub button: gtk4::Button,
    corner: gtk4::Box,
    sound: gtk4::Image,
}

/// An app's icon, a name in the theme or a file, if it is there.
pub fn app_icon(icon: &str) -> Option<gtk4::gio::Icon> {
    use gtk4::gio;
    if icon.starts_with('/') {
        let there = std::path::Path::new(icon).is_file();
        return there.then(|| gio::FileIcon::new(&gio::File::for_path(icon)).upcast());
    }
    let icon = gio::Icon::for_string(icon)
        .ok()
        .filter(|_| !icon.is_empty())?;
    let theme = gtk4::IconTheme::for_display(&gtk4::gdk::Display::default()?);
    theme.has_gicon(&icon).then_some(icon)
}

/// Show [`app_icon`], or a plain one when there is none. Whether there is.
pub fn set_app_icon(image: &gtk4::Image, icon: &str) -> bool {
    let found = app_icon(icon);
    match &found {
        Some(icon) => image.set_from_gicon(icon),
        None => image.set_icon_name(Some("application-x-executable")),
    }
    found.is_some()
}

/// A [`WindowMark`] with `face` for the window: an icon, or a count that
/// stands for several.
pub fn window_mark(face: &impl IsA<gtk4::Widget>) -> WindowMark {
    face.add_css_class("ui-window-mark-face");
    face.set_halign(Align::Center);
    face.set_valign(Align::Center);
    let line = gtk4::Box::builder()
        .halign(Align::Center)
        .valign(Align::End)
        .can_target(false)
        .css_classes(["ui-window-mark-line"])
        .build();
    // A picture, not a letter: a line of text is higher than the corner.
    let sound = gtk4::Image::from_icon_name("audio-volume-high-symbolic");
    sound.set_pixel_size(9);
    sound.set_hexpand(true);
    let corner = gtk4::Box::builder()
        .halign(Align::End)
        .valign(Align::Start)
        .can_target(false)
        .visible(false)
        .css_classes(["ui-window-mark-corner"])
        .build();
    let over = gtk4::Overlay::builder().child(face).build();
    corner.append(&sound);
    over.add_overlay(&line);
    over.add_overlay(&corner);
    let button = mark(&over, false);
    button.add_css_class("ui-window-mark");
    WindowMark {
        button,
        corner,
        sound,
    }
}

impl WindowMark {
    /// Show whether the window is on screen, and what the corner says.
    pub fn set(&self, on_screen: bool, corner: Corner) {
        toggle(&self.button, "on-screen", on_screen);
        set_danger(&self.button, corner == Corner::Urgent);
        self.sound.set_visible(corner == Corner::Sound);
        self.corner.set_visible(corner != Corner::None);
    }
}

/// A window to pick out of several: its picture over its name. The picked
/// one (`set_selected`) stands on a fill and shows its actions
/// ([`window_tile::actions`]).
pub fn window_tile() -> gtk4::Box {
    let tile = gtk4::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(posture_tokens::space(2))
        .focusable(true)
        .accessible_role(gtk4::AccessibleRole::Button)
        .css_classes(["ui-window-tile"])
        .build();
    tile.set_cursor_from_name(Some("pointer"));
    tile
}

pub mod window_tile {
    use gtk4::prelude::*;

    /// What can be done with the window: there for the picked tile, and
    /// always in the layout, so that nothing moves when the pick does.
    pub fn actions(w: &impl IsA<gtk4::Widget>) {
        w.add_css_class("ui-window-tile-actions");
    }
}

/// A thin pill down a card's leading edge, in categorical slot `n`
/// (1..=`CATEGORIES`), or in the muted text level when there is none.
pub fn rail(n: Option<usize>) -> gtk4::Box {
    let r = gtk4::Box::new(Orientation::Vertical, 0);
    r.add_css_class("ui-rail");
    r.set_valign(Align::Fill);
    if let Some(n) = n.filter(|n| (1..=CATEGORIES).contains(n)) {
        r.add_css_class(&format!("cat-{n}"));
    }
    r
}
