//! How the parts look that Poise draws itself, from the tokens.
//!
//! Poise draws pins, the labels of its overview and its switcher, notices and tags. It decides
//! what they say, where they stand and how they move; `poise_style` (its docs/PANELS.md,
//! `part_styles`) says what they are made of, so that they stand beside the shell's own cards.
//!
//! Sent beside the borders (`super::sway`), and only where the compositor promises
//! `part_styles`.

use posture_base_core::sway::features::{self, Features};
use posture_base_core::sway::ipc::OrderedQueue;
use posture_tokens as tokens;
use posture_tokens::material::{BEHIND, glass_body};
use posture_tokens::{Inputs, Rgb, contrast};

/// The name of the glass that these parts have (`glass::System::command`). One of its own: that
/// of a surface is switched off when the last surface with the name goes away.
pub const MATERIAL: &str = "posture-part";

/// What Poise calls the promise to understand all of this.
const FEATURE: &str = "part_styles";

/// How much of a label's fill there is. It lies on live pictures, where glass would be drawn
/// again for every frame of theirs.
const LABEL_FILL: f64 = 0.9;

/// How much of the fill behind titles there is at least. They stand on windows of any colour.
pub const TITLE_FILL: f64 = 0.55;

/// How much of the text's colour fills the tab that shows (`--fill-2`), and that of the group with
/// the focus (`--fill-3`).
const CURRENT_FILL: f64 = 0.10;
const FOCUSED_FILL: f64 = 0.16;

/// The fill of the glass behind titles.
fn title_fill(inputs: Inputs) -> (Rgb, f64) {
    let m = tokens::material(inputs);
    (m.fill_color, m.fill_alpha.max(TITLE_FILL))
}

/// Everything that a title can stand on: its fill over a window of any colour, and on that what
/// Poise puts under the tab that shows, or under the pointer.
fn title_grounds(inputs: Inputs) -> Vec<Rgb> {
    let s = tokens::scales(inputs);
    let (raised, fg) = (s.neutral[3], s.neutral[11]);
    let below = if inputs.solid {
        vec![raised]
    } else {
        let (fill_color, fill_alpha) = title_fill(inputs);
        let glass = tokens::material::Material {
            fill_color,
            fill_alpha,
            ..tokens::material(inputs)
        };
        // The title bar of a floating window has the fill without the glass.
        std::iter::once(fill_color)
            .chain(BEHIND.map(|behind| glass_body(behind, &glass)))
            .collect()
    };
    (below.iter())
        .flat_map(|g| [*g, fg.over(FOCUSED_FILL, *g)])
        .collect()
}

/// `--accent-bg` for the letters that the compositor draws: a title or a key is smaller than a
/// button's label, and needs more contrast to its fill.
pub(super) fn accent_under_text(inputs: Inputs) -> Rgb {
    let s = tokens::scales(inputs);
    contrast::reach(s.accent_bg, &[s.on_accent])
}

/// The styles, as one message: nothing between `reset` and the last of them is ever drawn.
///
/// - **All parts**: `--fg` and `--fg-muted`, the status colours, the body type.
/// - **Cards** (pins, notices): the floating card, of glass, or raised with an edge where there
///   is no glass. A notice and a request keep an edge that says what they are.
/// - **Labels**: a capsule of the raised surface. The key in one is a quiet fill, and that of the
///   workspace the user came from is "on".
/// - **Titles** (tabs, title bars): the text with the fill it stands on, so that no frame has the
///   text of one look on the fill of another. The strip of tabs has the shape of the bar and the
///   edge of a card, and the tab that shows the fill of a selected row.
/// - **Buttons**: pills with the fills that controls have on glass.
pub fn part_styles(inputs: Inputs) -> String {
    let s = tokens::scales(inputs);
    let st = tokens::status(inputs);
    let lv = tokens::levels(inputs.mode, inputs.contrast);
    let (fg, raised) = (s.neutral[11], s.neutral[3]);
    let share = |c: Rgb, a: f64| format!("{}{:02x}", c.css(), (a * 255.0).round() as u8);
    let px = |name| tokens::TYPE.iter().find(|(n, _)| *n == name).unwrap().1;
    let pill = tokens::radius("pill");
    let gutter = tokens::CARD_GUTTER + tokens::CARD_BORDER;
    let edge = share(fg, lv.border_strong);

    let surface = if inputs.solid {
        format!("material none; fill {}; line {edge} 1", raised.css())
    } else {
        format!("material {MATERIAL}; line none")
    };
    let titles = if inputs.solid {
        surface.clone()
    } else {
        let (fill, alpha) = title_fill(inputs);
        format!("fill {}; line none", share(fill, alpha))
    };
    let mut styles = vec![
        (
            "*",
            format!(
                "text {}; text_soft {}; danger {}; warning {}; \
                 font UbuntuSans Nerd Font; font_size {}; font_weight 400 600",
                fg.css(),
                share(fg, lv.muted),
                st.danger.css(),
                st.warning.css(),
                px("body"),
            ),
        ),
        (
            "card",
            format!(
                "radius {}; padding {gutter}; shadow off; {surface}",
                tokens::radius("card")
            ),
        ),
        ("card.notice", format!("line {} 1", st.danger.css())),
        ("card.request", format!("line {} 2", st.warning.css())),
        (
            "label",
            format!(
                "radius {pill}; fill {}; line none",
                share(raised, LABEL_FILL)
            ),
        ),
        ("label.search", format!("padding {gutter}; line {edge} 1")),
        (
            "title",
            format!(
                "radius {}; padding {}; text {}; text_soft {}; danger {}; {titles}",
                tokens::radius("thin"),
                tokens::space(4),
                fg.css(),
                share(fg, lv.muted),
                contrast::reach(st.danger, &title_grounds(inputs)).css()
            ),
        ),
        (
            "title.current",
            format!("text {}; fill {}", fg.css(), share(fg, CURRENT_FILL)),
        ),
        (
            "title.focused",
            format!("text {}; fill {}", fg.css(), share(fg, FOCUSED_FILL)),
        ),
        (
            "key",
            format!("text {}; fill {}; line none", fg.css(), share(fg, 0.10)),
        ),
        (
            "key.current",
            format!(
                "text {}; fill {}",
                s.on_accent.css(),
                accent_under_text(inputs).css()
            ),
        ),
        (
            "button",
            format!("text {}; fill {}; radius {pill}", fg.css(), share(fg, 0.10)),
        ),
        ("button.hover", format!("fill {}", share(fg, 0.16))),
    ];
    if inputs.solid {
        styles.push(("tag", surface));
    }
    let styles = styles
        .into_iter()
        .map(|(part, style)| format!("poise_style {part} \"{style}\""));
    std::iter::once("poise_style reset".to_string())
        .chain(styles)
        .collect::<Vec<_>>()
        .join("; ")
}

thread_local! {
    /// In order: of two switches close together, the last one has to win.
    static PARTS: OrderedQueue = OrderedQueue::new("part-styles");
}

/// Put the tokens on Poise's parts, if it takes them.
pub(super) fn apply(inputs: Inputs) {
    match features::known() {
        Some(features) => send(&features, inputs),
        None => meet(),
    }
}

/// The same after a reload, or before anybody has asked: the compositor may be another build, and
/// the look may have changed once it has answered.
pub(super) fn meet() {
    features::ask(|answer| {
        if let Some(features) = answer {
            send(&features, super::shown());
        }
    });
}

fn send(features: &Features, inputs: Inputs) {
    if features.has(FEATURE) {
        PARTS.with(|q| q.run_commands(vec![part_styles(inputs)]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_tokens::Mode;

    fn style(all: &str, part: &str) -> String {
        let start = format!("poise_style {part} \"");
        let from = all.find(&start).unwrap_or_else(|| panic!("no {part}")) + start.len();
        all[from..].split('"').next().unwrap().to_string()
    }

    #[test]
    fn it_starts_over_and_every_style_is_quoted() {
        for mode in [Mode::Dark, Mode::Light] {
            for solid in [false, true] {
                let all = part_styles(Inputs {
                    mode,
                    solid,
                    ..Inputs::default()
                });
                assert!(all.starts_with("poise_style reset; poise_style * \""));
                assert_eq!(all.matches('"').count() % 2, 0);
                // Every colour is one that Poise reads.
                for word in all.split([' ', ';', '"']).filter(|w| w.starts_with('#')) {
                    assert!([7, 9].contains(&word.len()), "{word}");
                    assert!(word[1..].chars().all(|c| c.is_ascii_hexdigit()), "{word}");
                }
            }
        }
    }

    #[test]
    fn a_card_is_the_shells_card() {
        let glass = style(&part_styles(Inputs::default()), "card");
        assert!(glass.contains("radius 33; padding 13;"), "{glass}");
        assert!(glass.contains("material posture-part"), "{glass}");
        // The glass has the fill, as the shell's cards have it from there.
        assert!(!glass.contains("fill"), "{glass}");
        let solid = Inputs {
            solid: true,
            ..Inputs::default()
        };
        let raised = tokens::scales(solid).neutral[3].css();
        let card = style(&part_styles(solid), "card");
        assert!(card.contains(&format!("material none; fill {raised}; line #")));
    }

    #[test]
    fn the_styles_follow_the_mode_and_the_accent() {
        let of = |mode, accent| {
            part_styles(Inputs {
                mode,
                accent,
                ..Inputs::default()
            })
        };
        let [aqua, other] = [tokens::Accent::ALL[0], tokens::Accent::ALL[1]];
        assert_ne!(of(Mode::Dark, aqua), of(Mode::Light, aqua));
        assert_ne!(of(Mode::Dark, aqua), of(Mode::Dark, other));
    }
}
