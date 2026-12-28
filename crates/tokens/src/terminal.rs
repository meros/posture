//! The colours of a terminal: its ground and text, the cursor, the
//! selection and the 16 ANSI colours, from the same inputs as the shell's.
//!
//! A program that prints red means red. So the six hues are the shipped
//! ones, and a wallpaper turns each by at most `tint::STATUS_CAP`: not by the
//! angle the identity colours turn (`categorical`), which would make a
//! diff's green blue. The accent is the cursor.

use super::{Contrast, Inputs, Mode, Oklch, Rgb, Tint, apca, categorical, scales, status, tint};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terminal {
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
    pub cursor_text: Rgb,
    pub selection: Rgb,
    pub selection_text: Rgb,
    /// Black, red, green, yellow, blue, magenta, cyan, white, then the
    /// bright eight. "Black" is a step off the ground and "white" near the
    /// text in both modes, which in light mode makes black the light one:
    /// what programs print in them stays quiet, or stays readable.
    pub ansi: [Rgb; 16],
}

/// The least contrast (Lc) a colour that carries text has on the ground.
const fn target(contrast: Contrast) -> f64 {
    match contrast {
        Contrast::Standard => 45.0,
        Contrast::High => 60.0,
    }
}

/// How much further from the ground a bright colour is, in OKLCH lightness.
const BRIGHTER: f64 = 0.06;

pub fn terminal(inputs: Inputs) -> Terminal {
    let s = scales(inputs);
    let background = s.neutral[0];
    let away = match inputs.mode {
        Mode::Dark => 0.01,
        Mode::Light => -0.01,
    };
    // The colour itself where it reads, else the nearest lightness that does.
    let readable = |c: Rgb| {
        let Oklch(mut l, ch, h) = Oklch::from(c);
        let mut c = c;
        while apca(c, background).abs() < target(inputs.contrast) && (0.0..=1.0).contains(&l) {
            l += away;
            c = tint::to_rgb(Oklch(l, ch, h));
        }
        c
    };
    let bright = |c: Rgb| {
        let Oklch(l, ch, h) = Oklch::from(c);
        tint::to_rgb(Oklch((l + BRIGHTER * away.signum()).clamp(0.0, 1.0), ch, h))
    };

    let identity = categorical(Inputs {
        tint: Tint::Off,
        ..inputs
    });
    let hue = |slot: usize| {
        let c = identity[slot].0;
        inputs.tint.palette().map_or(c, |p| tint::harmonized(c, p))
    };
    let st = status(inputs);
    let hues = [st.danger, hue(4), st.warning, hue(2), hue(3), hue(0)].map(readable);

    let mut ansi = [background; 16];
    ansi[0] = s.neutral[2];
    ansi[7] = readable(s.neutral[10]);
    ansi[8] = readable(s.neutral[8]);
    ansi[15] = s.neutral[11];
    for (i, c) in hues.into_iter().enumerate() {
        ansi[1 + i] = c;
        ansi[9 + i] = bright(c);
    }
    Terminal {
        background,
        foreground: s.neutral[11],
        cursor: readable(s.accent[10]),
        cursor_text: background,
        selection: s.neutral[5],
        selection_text: s.neutral[11],
        ansi,
    }
}

#[cfg(test)]
mod tests {
    use super::super::every;
    use super::*;

    const NAMES: [&str; 8] = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];

    #[test]
    fn every_colour_that_carries_text_reads_on_the_ground() {
        let mut failures = Vec::new();
        for inputs in every::input() {
            let t = terminal(inputs);
            let need = target(inputs.contrast);
            let mut check = |what: &str, text: Rgb, on: Rgb, need: f64| {
                let lc = apca(text, on).abs();
                if lc < need {
                    failures.push(format!("{inputs:?} {what}: Lc {lc:.0} < {need}"));
                }
            };
            check("text", t.foreground, t.background, 75.0);
            check("selected text", t.selection_text, t.selection, 60.0);
            check("the letter in the cursor", t.cursor_text, t.cursor, 40.0);
            for (i, c) in t.ansi.iter().enumerate().skip(1) {
                check(&format!("{} ({i})", NAMES[i % 8]), *c, t.background, need);
            }
        }
        assert!(
            failures.is_empty(),
            "{} failures:\n{}",
            failures.len(),
            failures[..failures.len().min(20)].join("\n")
        );
    }

    /// Whatever the wallpaper, red is red and green is green.
    #[test]
    fn a_hue_keeps_its_name_under_a_tint() {
        for inputs in every::input() {
            let shipped = terminal(Inputs {
                tint: Tint::Off,
                ..inputs
            });
            let t = terminal(inputs);
            for (i, name) in NAMES.iter().enumerate().take(7).skip(1) {
                let hue = |t: &Terminal| Oklch::from(t.ansi[i]).2;
                let moved = tint::difference(hue(&shipped), hue(&t)).abs();
                assert!(
                    moved <= tint::STATUS_CAP + 3.0,
                    "{inputs:?}: {name} turned {moved:.1}°"
                );
            }
        }
    }
}
