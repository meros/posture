//! Two laws for every look. However the session got to it, the compositor ends
//! with what a fresh start in that look would give it. And what the compositor
//! draws from it can be read ([`text_that_the_compositor_draws_can_be_read`]).
//!
//! A command that is skipped, or lost because a newer one came, breaks it, and
//! what breaks is text of one look on the ground of another. So the first walks
//! from every look to every other one, with a model of the compositor that
//! keeps what it is told.

use std::collections::BTreeMap;
use std::time::Duration;

use posture_base_core::sway::features::Features;
use posture_tokens::material::{BEHIND, Material, glass_body};
use posture_tokens::{Accent, Contrast, Inputs, Mode, Neutral, Palette, Rgb, Tint, contrast};

use super::{parts, still, sway};
use crate::glass::{System, Tuning, for_mode};
use crate::glass_fade::Played;
use crate::shell::Namespace;

/// What the compositor holds: for each surface, part or colour, its values.
#[derive(Clone, Default, PartialEq, Debug)]
struct Compositor(BTreeMap<String, BTreeMap<String, String>>);

impl Compositor {
    fn hear(&mut self, message: &str) {
        let mut quoted = false;
        for command in message.split(|c| {
            quoted ^= c == '"';
            c == ';' && !quoted
        }) {
            let command = command.trim();
            if command.is_empty() {
                continue;
            }
            let (name, rest) = command.split_once(' ').expect(command);
            match name {
                "poise_style" if rest == "reset" => {
                    self.0.retain(|k, _| !k.starts_with("poise_style"));
                }
                "layer_effects" | "poise_style" => {
                    let (target, values) = rest.split_once(" \"").expect(command);
                    let held = self
                        .0
                        .entry(format!("{name} {}", target.trim_matches('"')))
                        .or_default();
                    for value in values.trim_end_matches('"').split(';') {
                        let (key, value) = value.trim().split_once(' ').expect(command);
                        held.insert(key.into(), value.into());
                    }
                }
                _ => {
                    let held = self.0.entry(name.into()).or_default();
                    held.insert(String::new(), rest.into());
                }
            }
        }
    }

    /// What shows of it: glass that is off has no material.
    fn shown(&self) -> Compositor {
        let mut shown = self.clone();
        for (name, held) in &mut shown.0 {
            if name.starts_with("layer_effects") && held["liquid_glass"] == "disable" {
                held.retain(|key, _| key == "liquid_glass");
            }
        }
        shown
    }

    fn value(&self, of: &str, key: &str) -> &str {
        &self.0[of][key]
    }
}

/// A look, with what is sent for it but for the switch of the glass and the
/// way there.
struct Look {
    inputs: Inputs,
    glass: Tuning,
    colours: Vec<String>,
}

impl Look {
    fn of(system: &System, inputs: Inputs) -> Look {
        let mut colours = sway::client_colors(inputs);
        colours.push(parts::part_styles(inputs));
        Look {
            inputs,
            glass: for_mode(Tuning::system(system), inputs),
            colours,
        }
    }
}

/// A running Posture, as far as the compositor hears of it.
struct Posture {
    glass: Played,
    told: still::Told,
}

impl Posture {
    fn new() -> Posture {
        Posture {
            glass: Played::new(),
            told: still::Told::default(),
        }
    }

    /// Every message of a change to `look`, as `theme::changed` sends them, up
    /// to `part` of the fade. `again`: at start, or after a reload.
    fn show(&mut self, system: &System, look: &Look, again: bool, part: f64, to: &mut Compositor) {
        if again {
            self.told = still::Told::default();
        }
        let page = Duration::from_millis(5 * u64::from(look.inputs.motion));
        let how = (!look.inputs.solid, again);
        let glass = self.glass.show(system, look.glass.clone(), how, page, part);
        let poise = Features::listing(&[still::FEATURE]);
        let still = still::stands_still(look.inputs, true);
        for message in glass.iter().chain(&look.colours) {
            to.hear(message);
        }
        if let Some(motion) = self.told.next(&poise, still) {
            to.hear(motion);
        }
    }
}

/// Every look that differs for the compositor. The battery saver is in it as
/// what it asks for: dark, opaque cards, no motion, each on its own.
fn looks() -> Vec<Inputs> {
    let palette = Palette {
        primary: 265,
        ground: 30,
        secondary: None,
    };
    let mut looks = Vec::new();
    for mode in Mode::ALL {
        for contrast in Contrast::ALL {
            for solid in [false, true] {
                for motion in [0, 100] {
                    for tint in [Tint::Off, Tint::Full(palette)] {
                        looks.push(Inputs {
                            mode,
                            contrast,
                            solid,
                            motion,
                            tint,
                            ..Inputs::default()
                        });
                    }
                }
            }
        }
    }
    looks
}

/// Where Posture sets up the glass, and where the compositor's config does.
/// With one surface of each kind: the others are sent as these are.
fn systems() -> [(System, Compositor); 2] {
    let mut whole = System::builtin();
    whole.surfaces.retain(|name, _| {
        [Namespace::Bar, Namespace::Notification]
            .iter()
            .any(|n| n.as_str() == name)
    });
    // What such a config holds is the glass that Posture ships, in dark.
    let mut config = Compositor::default();
    let dark = for_mode(Tuning::system(&whole), Inputs::default());
    config.hear(&whole.command(&dark));
    config.0.remove("layer_effects posture-part");
    let configured = System {
        whole: false,
        ..whole.clone()
    };
    [(whole, Compositor::default()), (configured, config)]
}

#[test]
fn every_way_to_a_look_ends_as_a_fresh_start_in_it() {
    // Beside each other: this is the slowest test of the crate.
    std::thread::scope(|s| {
        for (system, config) in systems() {
            s.spawn(move || every_way(&system, &config));
        }
    });
}

fn every_way(system: &System, config: &Compositor) {
    let looks: Vec<Look> = (looks().into_iter())
        .map(|inputs| Look::of(system, inputs))
        .collect();
    let fresh: Vec<Compositor> = looks
        .iter()
        .map(|look| {
            let mut compositor = config.clone();
            Posture::new().show(system, look, true, 1.0, &mut compositor);
            compositor.shown()
        })
        .collect();
    for (from, before) in looks.iter().zip(&fresh) {
        for (to, wanted) in looks.iter().zip(&fresh) {
            let check = |how: &str, compositor: &Compositor, wanted: &Compositor| {
                assert_eq!(
                    compositor.shown(),
                    *wanted,
                    "{how}: {:?} to {:?}",
                    from.inputs,
                    to.inputs
                );
            };
            let mut compositor = config.clone();
            let mut posture = Posture::new();
            posture.show(system, from, true, 1.0, &mut compositor);
            // A change, one that turns back on the way, and all of it.
            posture.show(system, to, false, 0.4, &mut compositor);
            posture.show(system, from, false, 1.0, &mut compositor);
            check("there and back", &compositor, before);
            posture.show(system, to, false, 1.0, &mut compositor);
            check("a change", &compositor, wanted);
            // Posture ends in the one look, and starts in the other.
            Posture::new().show(system, from, true, 1.0, &mut compositor);
            check("a restart", &compositor, before);
            // The config again, or another build of the compositor, just
            // as the look changes.
            posture.show(system, from, false, 0.4, &mut compositor);
            compositor = config.clone();
            posture.show(system, to, true, 1.0, &mut compositor);
            check("a reload", &compositor, wanted);
        }
    }
}

/// The text of titles and the fill they stand on are in one message, and it
/// is the fill that the glass has: a compositor that takes no styles for its
/// parts gets the same from there.
#[test]
fn titles_and_their_ground_are_of_one_look() {
    for (system, config) in systems() {
        for look in looks() {
            let mut compositor = config.clone();
            Posture::new().show(
                &system,
                &Look::of(&system, look),
                true,
                1.0,
                &mut compositor,
            );
            let mut styles = Compositor::default();
            styles.hear(&parts::part_styles(look));
            let title = &styles.0["poise_style title"];
            assert!(title.contains_key("text") && title.contains_key("text_soft"));
            if look.solid {
                assert_eq!(title["fill"].len(), 7, "opaque: {title:?}");
                continue;
            }
            let strip = "layer_effects tab-strip";
            let alpha: f64 = compositor
                .value(strip, "liquid_glass_fill_alpha")
                .parse()
                .unwrap();
            let color = compositor.value(strip, "liquid_glass_fill_color");
            let fill = format!("{color}{:02x}", (alpha * 255.0).round() as u8);
            assert_eq!(title["fill"], fill, "{look:?}");
        }
    }
}

/// Every look with every accent and neutral, plain and with the colours of
/// twelve wallpapers.
fn colours() -> Vec<Inputs> {
    let mut all = Vec::new();
    for look in looks()
        .into_iter()
        .filter(|l| l.motion == 0 && l.tint == Tint::Off)
    {
        for accent in Accent::ALL {
            for neutral in Neutral::ALL {
                let tints = (0..12).map(|i| Tint::Full(Palette::single(i * 30)));
                for tint in std::iter::once(Tint::Off).chain(tints) {
                    all.push(Inputs {
                        accent,
                        neutral,
                        tint,
                        ..look
                    });
                }
            }
        }
    }
    all
}

/// `#rrggbb` or `#rrggbbaa`, over `ground`.
fn painted(color: &str, ground: Rgb) -> Rgb {
    let share = color.get(7..9).map_or(1.0, |a| {
        f64::from(u8::from_str_radix(a, 16).unwrap()) / 255.0
    });
    Rgb::parse_css(&color[..7]).unwrap().over(share, ground)
}

/// Text on what it stands on, for all that Poise and sway draw with our
/// colours: over a white, a grey and a black window, with the glass as the
/// shader draws it (`material::glass_body`).
#[test]
fn text_that_the_compositor_draws_can_be_read() {
    let mut worst = BTreeMap::<String, f64>::new();
    for look in colours() {
        let mut styles = Compositor::default();
        styles.hear(&parts::part_styles(look));
        let of = |part: &str, key: &str| styles.value(&format!("poise_style {part}"), key);
        let state = format!("{:?} {:?} opaque {}", look.mode, look.contrast, look.solid);
        let mut read = |what: &str, text: &str, ground: Rgb| {
            let got = contrast::ratio(painted(text, ground), ground);
            let held = worst.entry(format!("{state}: {what}")).or_insert(got);
            *held = held.min(got);
        };
        let clear = posture_tokens::material(look);
        for behind in BEHIND {
            // Titles: the strip of tabs, and the bar of a floating window,
            // which has the fill alone. Then the pill of the tab that shows,
            // and the one under the pointer.
            let fill = of("title", "fill");
            let ink = Rgb::parse_css(of("title", "text")).unwrap();
            let opaque = Rgb::parse_css(&fill[..7]).unwrap();
            let strip = if look.solid {
                opaque
            } else {
                let alpha = u8::from_str_radix(&fill[7..9], 16).unwrap();
                let glass = Material {
                    fill_color: opaque,
                    fill_alpha: f64::from(alpha) / 255.0,
                    ..clear
                };
                glass_body(behind, &glass)
            };
            for ground in [strip, opaque] {
                read("a title", of("title", "text"), ground);
                read("another title", of("title", "text_soft"), ground);
                read("an urgent title", of("title", "danger"), ground);
                let lit = painted(of("title.current", "fill"), ground);
                read("the title that shows", of("title.current", "text"), lit);
                let lit = painted(of("title.focused", "fill"), ground);
                read("the title with the focus", of("title.focused", "text"), lit);
                read("the title that shows, urgent", of("title", "danger"), lit);
                let hover = ink.over(0.06, ground);
                read("a title under the pointer", of("title", "text_soft"), hover);
            }
            // The labels of the overview and the switcher, and their keys.
            let label = painted(of("label", "fill"), behind);
            read("a label", of("*", "text"), label);
            read("a label's other text", of("*", "text_soft"), label);
            read(
                "a key",
                of("key", "text"),
                painted(of("key", "fill"), label),
            );
            let current = painted(of("key.current", "fill"), label);
            read("the key you came from", of("key.current", "text"), current);
            // Pins and notices. On clear glass only the text that matters is
            // held to this (`material::targets`, by choice).
            let card = if look.solid {
                painted(of("card", "fill"), behind)
            } else {
                glass_body(behind, &clear)
            };
            read("a card", of("*", "text"), card);
            let button = painted(of("button.hover", "fill"), card);
            if look.solid || look.contrast == Contrast::High {
                for key in ["text_soft", "danger", "warning"] {
                    read(&format!("a card's {key}"), of("*", key), card);
                }
                read("a button", of("button", "text"), button);
            }
        }
        // The title bars of sway: border, background, text.
        for line in sway::client_colors(look) {
            let words: Vec<&str> = line.split(' ').collect();
            let ground = Rgb::parse_css(words[2]).unwrap();
            read(words[0], words[3], ground);
        }
    }
    worst.retain(|_, got| *got < contrast::TEXT);
    assert!(worst.is_empty(), "{worst:#?}");
}
