//! A small drawing of a window layout: the screen seen from far away, with
//! the window that has the focus in full ink and the others fainter.

use gtk4::gdk;
use gtk4::prelude::*;

/// The size on a card, in px. The shapes below are laid out in it.
const SIZE: (f64, f64) = (56.0, 36.0);
const GAP: f64 = 3.0;
const RADIUS: f64 = 4.0;
/// A tab, or the title of a stacked window.
const TITLE: f64 = 5.0;
/// The ink of the windows beside the focused one.
const FAINT: f64 = 0.45;

/// What can be drawn. The names are those of the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drawing {
    Manual,
    Dwindle,
    MasterStack,
    Scrolling,
    Floating,
    Tabbed,
    Stacked,
    SplitH,
    SplitV,
}

impl Drawing {
    /// Of a layout as `poise_engine` names it, or of a container as sway does.
    pub fn named(name: &str) -> Option<Drawing> {
        Some(match name {
            "manual" => Drawing::Manual,
            "dwindle" => Drawing::Dwindle,
            "master-stack" => Drawing::MasterStack,
            "scrolling" => Drawing::Scrolling,
            "floating" => Drawing::Floating,
            "tabbed" => Drawing::Tabbed,
            "stacked" => Drawing::Stacked,
            "splith" => Drawing::SplitH,
            "splitv" => Drawing::SplitV,
            _ => return None,
        })
    }

    /// Its windows, the one below first.
    fn windows(self) -> Vec<Window> {
        let (w, h) = SIZE;
        let (half_w, half_h) = ((w - GAP) / 2.0, (h - GAP) / 2.0);
        let (right, below) = (half_w + GAP, half_h + GAP);
        let titles = TITLE + GAP - 1.0;
        match self {
            // A group of tabs beside a split: what only the tree has.
            Drawing::Manual => vec![
                front(0.0, 0.0, half_w * 0.5 - 1.0, TITLE),
                back(half_w * 0.5 + 1.0, 0.0, half_w * 0.5 - 1.0, TITLE),
                front(0.0, titles, half_w, h - titles),
                back(right, 0.0, half_w, half_h),
                back(right, below, half_w, half_h),
            ],
            Drawing::Dwindle => {
                let (quarter_w, eighth_h) = ((half_w - GAP) / 2.0, (half_h - GAP) / 2.0);
                let last = right + quarter_w + GAP;
                vec![
                    back(0.0, 0.0, half_w, h),
                    back(right, 0.0, half_w, half_h),
                    back(right, below, quarter_w, half_h),
                    back(last, below, quarter_w, eighth_h),
                    front(last, below + eighth_h + GAP, quarter_w, eighth_h),
                ]
            }
            Drawing::MasterStack => {
                let master = w * 0.62;
                let third = (h - 2.0 * GAP) / 3.0;
                let x = master + GAP;
                let mut all = vec![front(0.0, 0.0, master, h)];
                all.extend((0..3).map(|n| back(x, f64::from(n) * (third + GAP), w - x, third)));
                all
            }
            // The strip goes on past both edges.
            Drawing::Scrolling => {
                let column = w * 0.46;
                let x = (w - column) / 2.0;
                vec![
                    back(x - GAP - column, 0.0, column, h),
                    front(x, 0.0, column, h),
                    back(x + column + GAP, 0.0, column, h),
                ]
            }
            Drawing::Floating => vec![
                back(0.0, 0.0, w * 0.6, h * 0.66),
                front(w * 0.34, h * 0.3, w * 0.66, h * 0.7),
            ],
            Drawing::Tabbed => {
                let tab = (w - 2.0 * GAP) / 3.0;
                let at = |n: f64| n * (tab + GAP);
                vec![
                    back(at(0.0), 0.0, tab, TITLE),
                    front(at(1.0), 0.0, tab, TITLE),
                    back(at(2.0), 0.0, tab, TITLE),
                    front(0.0, titles, w, h - titles),
                ]
            }
            Drawing::Stacked => vec![
                back(0.0, 0.0, w, TITLE),
                back(0.0, titles, w, TITLE),
                front(0.0, 2.0 * titles, w, h - 2.0 * titles),
            ],
            Drawing::SplitH => vec![back(0.0, 0.0, half_w, h), front(right, 0.0, half_w, h)],
            Drawing::SplitV => vec![back(0.0, 0.0, w, half_h), front(0.0, below, w, half_h)],
        }
    }
}

struct Window {
    rect: [f64; 4],
    front: bool,
}

fn front(x: f64, y: f64, w: f64, h: f64) -> Window {
    let rect = [x, y, w, h];
    Window { rect, front: true }
}

fn back(x: f64, y: f64, w: f64, h: f64) -> Window {
    let rect = [x, y, w, h];
    Window { rect, front: false }
}

/// Show `drawing` in `area`, in the area's own text colour.
pub(crate) fn show(area: &gtk4::DrawingArea, drawing: Drawing) {
    area.set_content_width(SIZE.0 as i32);
    area.set_content_height(SIZE.1 as i32);
    area.set_draw_func(move |area, cr, width, height| {
        cr.scale(f64::from(width) / SIZE.0, f64::from(height) / SIZE.1);
        // What reaches past the edge ends there.
        cr.rectangle(0.0, 0.0, SIZE.0, SIZE.1);
        cr.clip();
        let ink = area.color();
        let drawn = (|| {
            for window in drawing.windows() {
                // A window in front stands clear of the one below.
                cr.set_operator(gtk4::cairo::Operator::Clear);
                outline(cr, window.rect, GAP);
                cr.fill()?;
                cr.set_operator(gtk4::cairo::Operator::Over);
                outline(cr, window.rect, 0.0);
                cr.set_source_color(&faded(ink, if window.front { 1.0 } else { FAINT }));
                cr.fill()?;
            }
            Ok::<(), gtk4::cairo::Error>(())
        })();
        if let Err(e) = drawn {
            log::warn!("osd: a layout is not drawn: {e}");
        }
    });
}

fn faded(ink: gdk::RGBA, by: f64) -> gdk::RGBA {
    ink.with_alpha(ink.alpha() * by as f32)
}

/// The path of `rect`, `grown` to every side with its corners concentric.
fn outline(cr: &gtk4::cairo::Context, [x, y, w, h]: [f64; 4], grown: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = RADIUS.min(w / 2.0).min(h / 2.0) + grown;
    let (x, y, right, bottom) = (x - grown, y - grown, x + w + grown, y + h + grown);
    cr.new_sub_path();
    cr.arc(right - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(right - r, bottom - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, bottom - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}
