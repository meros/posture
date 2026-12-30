//! The contrast ratio of WCAG 2, and the law held to it: [`TEXT`] and
//! [`SIGN`] for whatever stands on a ground that Posture decides. That is an
//! opaque card, high contrast, and all that the compositor draws from these
//! colours (titles, labels, keys). Clear glass over a window of any colour
//! has targets of its own, in APCA (`material::targets`).

use super::{Oklch, Rgb, tint};

/// What text needs at least.
pub const TEXT: f64 = 4.5;
/// What a sign needs at least: a dot, a line, an icon.
pub const SIGN: f64 = 3.0;

/// The contrast of two colours, from 1 to 21.
pub fn ratio(a: Rgb, b: Rgb) -> f64 {
    let y = |c: Rgb| {
        let [r, g, b] = c.to_linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (y(a), y(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `color`, lighter or darker by as much as it takes to stand out from every
/// one of `others` by [`TEXT`]. The hue stays. It moves away from the first
/// of them.
pub fn reach(color: Rgb, others: &[Rgb]) -> Rgb {
    // A little more than the law asks: colours and alphas are rounded to 8 bits on the way.
    let enough = |c: Rgb| others.iter().all(|o| ratio(c, *o) >= TEXT + 0.05);
    if enough(color) {
        return color;
    }
    let Oklch(l, c, h) = Oklch::from(color);
    let step = if l >= Oklch::from(others[0]).0 {
        0.005
    } else {
        -0.005
    };
    (1..200)
        .map(|i| l + step * f64::from(i))
        .take_while(|l| (0.0..=1.0).contains(l))
        .map(|l| tint::to_rgb(Oklch(l, c, h)))
        .find(|c| enough(*c))
        .unwrap_or(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::glass_body;
    use crate::{
        Contrast, Inputs, ON_STATUS, every, levels, material, scales, solid_grounds, status,
    };

    #[test]
    fn the_ends_of_the_ratio() {
        assert!((ratio(Rgb::BLACK, Rgb::WHITE) - 21.0).abs() < 1e-9);
        assert_eq!(ratio(Rgb::WHITE, Rgb::WHITE), 1.0);
    }

    #[test]
    fn it_moves_only_what_is_too_close_and_keeps_the_hue() {
        let (green, white) = (Rgb::hex(0x689d6a), Rgb::WHITE);
        let deep = reach(green, &[white]);
        assert!(ratio(deep, white) >= TEXT && ratio(deep, white) < 4.7);
        assert!((Oklch::from(deep).2 - Oklch::from(green).2).abs() < 3.0);
        assert_eq!(reach(deep, &[white]), deep);
    }

    /// The law for the cards of the shell where their ground is known: opaque
    /// ones, frosted ones and the dense glass of high contrast over any window.
    #[test]
    fn text_reads_on_opaque_cards_and_at_high_contrast() {
        let mut failures = std::collections::BTreeSet::new();
        for glass in every::input() {
            for (solid, frosted) in [(false, false), (true, false), (true, true)] {
                if !solid && glass.contrast == Contrast::Standard {
                    continue;
                }
                let inputs = Inputs {
                    solid,
                    frosted,
                    ..glass
                };
                let (s, st) = (scales(inputs), status(inputs));
                let lv = levels(inputs.mode, inputs.contrast);
                let fg = s.neutral[11];
                let grounds = if solid {
                    solid_grounds(inputs)
                } else {
                    let m = material(inputs);
                    [Rgb::WHITE, Rgb(0.5, 0.5, 0.5), Rgb::BLACK]
                        .map(|behind| glass_body(behind, &m))
                        .to_vec()
                };
                for ground in grounds {
                    for (name, color) in [
                        ("fg", fg),
                        ("fg-muted", fg.over(lv.muted, ground)),
                        ("fg on fill-3", fg.over(0.16, ground)),
                        ("accent", s.accent[10]),
                        ("success", st.success),
                        ("warning", st.warning),
                        ("danger", st.danger),
                    ] {
                        let got = if name == "fg on fill-3" {
                            ratio(fg, color)
                        } else {
                            ratio(color, ground)
                        };
                        if got < TEXT {
                            failures.insert(format!(
                                "{:?} {:?} solid {solid} frosted {frosted}: {name}",
                                inputs.mode, inputs.contrast
                            ));
                        }
                    }
                }
                assert!(ratio(ON_STATUS, st.danger_bg) >= SIGN);
                assert!(ratio(s.on_accent, s.accent_bg) >= SIGN);
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
