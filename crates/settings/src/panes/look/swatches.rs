//! The colour dots and the strip of the theme's colours.

use gtk4::prelude::*;

use posture_tokens::{Accent, Palette, Tint as Reach};

/// Chip height; the strip is two rows of chips.
const STRIP_H: i32 = 22;
const STRIP_GAP: f64 = posture_tokens::space(2) as f64;
/// `--radius-mark`: a swatch's corners.
const STRIP_RADIUS: f64 = posture_tokens::radius("mark") as f64;

/// The two scales the tokens are built from, as the stylesheet on screen
/// has them (`theme::shown`): neutral 1–12 above, accent 1–12 below. Mode,
/// accent, neutral and tint all show here, the tint as the hue both rows
/// turn to. Repainted whenever `theme::observe` says the stylesheet moved.
pub(super) fn swatch_strip() -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::builder()
        .content_height(2 * STRIP_H + STRIP_GAP as i32)
        .hexpand(true)
        .build();
    area.set_draw_func(|_, cr, w, _| {
        let s = posture_tokens::scales(posture_ui::theme::shown());
        let count = s.neutral.len() as f64;
        let width = (f64::from(w) - STRIP_GAP * (count - 1.0)) / count;
        if width <= 0.0 {
            return;
        }
        let h = f64::from(STRIP_H);
        for (row, scale) in [s.neutral, s.accent].iter().enumerate() {
            let y = (h + STRIP_GAP) * row as f64;
            for (i, color) in scale.iter().enumerate() {
                let x = (width + STRIP_GAP) * i as f64;
                rounded_rect(cr, x, y, width, h, STRIP_RADIUS);
                posture_ui::ui::set_source(cr, *color, 1.0);
                let _ = cr.fill();
            }
        }
    });
    area
}

fn rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    let (right, bottom) = (x + w, y + h);
    cr.new_sub_path();
    cr.arc(right - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(right - r, bottom - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(
        x + r,
        bottom - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        1.5 * std::f64::consts::PI,
    );
    cr.close_path();
}

fn accent_name(a: Accent) -> &'static str {
    match a {
        Accent::Aqua => "Aqua",
        Accent::Yellow => "Yellow",
        Accent::Blue => "Blue",
        Accent::Purple => "Purple",
        Accent::Orange => "Orange",
        Accent::Red => "Red",
    }
}

/// One accent to pick: a dot in `--accent-bg` as the tokens would generate
/// it with this accent and every other input as it is on screen, so dark
/// mode shows the bright tone and light mode the deep one (and a hue that
/// steps down a shade to carry its label shows that shade), as the accent
/// would actually look.
pub(super) fn accent_swatch(accent: Accent) -> (gtk4::ToggleButton, gtk4::DrawingArea) {
    let dot = gtk4::DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .build();
    dot.set_draw_func(move |_, cr, w, h| {
        let tone = posture_tokens::scales(posture_tokens::Inputs {
            accent,
            ..posture_ui::theme::shown()
        })
        .accent_bg;
        let (w, h) = (f64::from(w), f64::from(h));
        posture_ui::ui::set_source(cr, tone, 1.0);
        cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    let button = posture_ui::ui::swatch(&dot);
    button.set_tooltip_text(Some(accent_name(accent)));
    (button, dot)
}

/// One of the wallpaper's colours to take the accent from: a dot in
/// `--accent-bg` as the tokens would generate it with `palette` (that colour
/// as the accent's hue) and every other input as it is on screen, as
/// [`accent_swatch`] draws the presets.
pub(super) fn wallpaper_swatch(
    palette: Palette,
    rank: usize,
) -> (gtk4::ToggleButton, gtk4::DrawingArea) {
    let dot = gtk4::DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .build();
    dot.set_draw_func(move |_, cr, w, h| {
        let shown = posture_ui::theme::shown();
        // The reach on screen, so a `full` tint's dot is the `full` accent;
        // with the tint off the row is hidden and this is never drawn.
        let tint = match shown.tint {
            Reach::Full(_) => Reach::Full(palette),
            _ => Reach::Accents(palette),
        };
        let tone = posture_tokens::scales(posture_tokens::Inputs { tint, ..shown }).accent_bg;
        let (w, h) = (f64::from(w), f64::from(h));
        posture_ui::ui::set_source(cr, tone, 1.0);
        cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    let button = posture_ui::ui::swatch(&dot);
    button.set_tooltip_text(Some(&if rank == 0 {
        format!("The wallpaper's main colour (hue {}°)", palette.primary)
    } else {
        format!(
            "The wallpaper's colour {} (hue {}°)",
            rank + 1,
            palette.primary
        )
    }));
    (button, dot)
}

/// A swatch and the dot it draws, to repaint when the tokens move.
pub(super) type Swatch = (gtk4::ToggleButton, gtk4::DrawingArea);
