//! The theme inputs right now (docs/internals/design-system.md §2): the Look
//! settings, with `auto` resolved by the sun and held back until a switch
//! cannot happen in front of someone.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use super::wallpaper::Sample;
use posture_model::schema::{Look, ThemeMode, Tint as Reach};
use posture_tokens::{Backdrop, Inputs, Mode, Tint};

/// How long a sun-driven switch may wait for the session to be locked
/// before it happens anyway (§2.1).
const PATIENCE: Duration = Duration::from_secs(600);

thread_local! {
    /// The mode on screen, for the sun's hysteresis band.
    static SHOWN: Cell<Mode> = const { Cell::new(Mode::Dark) };
    /// Whether a mode has been resolved in this process yet: the first one
    /// applies at once, since nothing is on screen to switch under anyone.
    static STARTED: Cell<bool> = const { Cell::new(false) };
    /// A mode the sun asks for that is not on screen yet, and since when.
    static PENDING: RefCell<Option<(Mode, Instant)>> = const { RefCell::new(None) };
    /// The tint last resolved.
    static TINT: Cell<Tint> = const { Cell::new(Tint::Off) };
    /// The wallpaper text's backdrop last read.
    static BACKDROP: Cell<Option<Backdrop>> = const { Cell::new(None) };
    /// The Look mode setting last resolved, to tell a choice made just now
    /// from the sun moving.
    static SETTING: Cell<Option<ThemeMode>> = const { Cell::new(None) };
    /// Set by [`own_mode`]: this process resolves the inputs and publishes
    /// them.
    static OWNER: Cell<bool> = const { Cell::new(false) };
    /// What the owner last wrote to [`theme_file`], so a resolution that
    /// moved nothing writes nothing.
    static PUBLISHED: Cell<Option<Inputs>> = const { Cell::new(None) };
    /// What this process last read from [`theme_file`], when it is not the
    /// owner: `shown` answers from it.
    static FOLLOWED: Cell<Option<Inputs>> = const { Cell::new(None) };
    /// What the battery saver holds over the Look settings ([`set_saver`]).
    static SAVER: Cell<Saver> = const { Cell::new(Saver::OFF) };
    /// The battery saver has the wallpaper black ([`set_blackout`]).
    static BLACKOUT: Cell<bool> = const { Cell::new(false) };
    /// Dark mode was forced at the last resolution ([`saver_dark`]).
    static FORCED_DARK: Cell<bool> = const { Cell::new(false) };
    /// Set by [`set_solid`] in the owner.
    static SOLID: Cell<bool> = const { Cell::new(false) };
    /// Set by [`set_frosted`] in the owner.
    static FROSTED: Cell<bool> = const { Cell::new(false) };
}

/// Say that nothing draws glass behind the cards of this session, or that
/// something does (`glass::meet_compositor`). The owner's to say; every
/// other process reads it in the published inputs.
pub fn set_solid(on: bool) {
    SOLID.with(|s| s.set(on));
}

/// Say that the compositor blurs what is behind those solid cards. Like
/// [`set_solid`], the owner's to say.
pub fn set_frosted(on: bool) {
    FROSTED.with(|f| f.set(on));
}

/// What the battery saver (`posture_ambient::saver`) changes about the
/// theme. Layered over the Look settings rather than written to them, so
/// that plugging in brings back what the person chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saver {
    /// It saves now. Off, the rest says nothing.
    pub on: bool,
    /// Dark mode.
    pub dark: bool,
    /// No animations.
    pub still: bool,
    /// Opaque cards, and no glass behind them.
    pub solid: bool,
}

impl Saver {
    pub const OFF: Saver = Saver {
        on: false,
        dark: false,
        still: false,
        solid: false,
    };
}

/// Take what the battery saver asks for. Whether it moved: the caller
/// resolves again only then.
pub fn set_saver(saver: Saver) -> bool {
    SAVER.with(|s| s.replace(saver)) != saver
}

/// Say that the battery saver has the wallpaper black, or that the picture
/// is coming back (`posture_ambient::wallpaper_battery`). Whether it moved.
pub fn set_blackout(on: bool) -> bool {
    BLACKOUT.with(|b| b.replace(on)) != on
}

/// Whether the battery saver forces dark mode now. When it ends over a black
/// wallpaper, dark stays until the picture comes back: a light shell over
/// black would flash.
///
/// Letting go counts as a choice made just now, so Auto shows the sun's
/// mode at once rather than holding the forced dark until nobody is looking.
fn saver_dark() -> bool {
    let saver = SAVER.with(Cell::get);
    let was = FORCED_DARK.with(Cell::get);
    let dark = if saver.on {
        saver.dark
    } else {
        was && BLACKOUT.with(Cell::get)
    };
    FORCED_DARK.with(|f| f.set(dark));
    if was && !dark {
        SETTING.with(|c| c.set(None));
    }
    dark
}

/// Make this process the one that resolves the theme (the panel in a
/// session, the greeter on the login screen).
///
/// Resolving is more than reading the settings: `auto` follows the sun with
/// a hysteresis band, a sun switch waits for the lock or for `PATIENCE`, and
/// the tint and the text backdrop come from the wallpaper sampler. Processes
/// that each resolved from their own start time and their own triggers
/// disagreed: the panel sent light glass while the lock screen, which only
/// looked again once a minute, kept dark mode's white text on it. So exactly
/// one process resolves, writes the whole answer to [`theme_file`] before it
/// sends the glass from the same answer, and every other process draws what
/// that file says ([`super::follow`]).
pub fn own_mode() {
    OWNER.with(|o| o.set(true));
}

/// Where the owner publishes the inputs it resolved, as JSON: one file per
/// compositor (named by `WAYLAND_DISPLAY`), in the runtime directory. Per
/// compositor, because the theme is what one screen shows: a nested session
/// (the render harness) or the greeter has its own. In the runtime
/// directory, so a new session never reads the last one's answer.
pub fn theme_file() -> std::path::PathBuf {
    posture_base_core::paths::per_display_file("posture/theme", "json", "wayland-0")
}

/// The inputs the owner published, or `None` before it has (the panel is not
/// up yet, or not running) or when the file is from another build.
fn published() -> Option<Inputs> {
    serde_json::from_str(&std::fs::read_to_string(theme_file()).ok()?).ok()
}

/// Write `inputs` for the other processes, when they moved. Next to the file
/// and renamed over it, so a reader sees the old answer or the new one.
fn publish(inputs: Inputs) {
    if PUBLISHED.with(|p| p.replace(Some(inputs))) == Some(inputs) {
        return;
    }
    let path = theme_file();
    let written = serde_json::to_string(&inputs)
        .map_err(std::io::Error::other)
        .and_then(|json| posture_base_core::fs::write_atomic(&path, json));
    if let Err(e) = written {
        log::warn!("theme: cannot write {}: {e}", path.display());
        PUBLISHED.with(|p| p.set(None));
    }
}

/// The mode last resolved.
fn shown_mode() -> Mode {
    SHOWN.with(Cell::get)
}

/// The inputs with the mode and the tint as they were last resolved rather
/// than resolved again: see `theme::shown`. In a process that follows the
/// owner, the inputs it last read.
pub(super) fn shown() -> Inputs {
    if let Some(followed) = FOLLOWED.with(Cell::get) {
        return followed;
    }
    let look = posture_model::store::with(|s| s.look());
    build(
        &look,
        SHOWN.with(Cell::get),
        TINT.with(Cell::get),
        BACKDROP.with(Cell::get),
    )
}

/// The one place outside tests that an `Inputs` is made: the Look settings,
/// with a mode and a tint already resolved. [`inputs`] resolves them and
/// [`shown`] reuses the last resolution; both end here, so the two cannot
/// map a Look setting differently.
fn build(look: &Look, mode: Mode, tint: Tint, backdrop: Option<Backdrop>) -> Inputs {
    let saver = SAVER.with(Cell::get);
    Inputs {
        mode,
        accent: look.accent,
        neutral: look.neutral,
        contrast: look.contrast,
        motion: if saver.on && saver.still {
            0
        } else {
            (look.motion.scale() * 100.0).round() as u8
        },
        tint,
        backdrop,
        solid: SOLID.with(Cell::get) || (saver.on && saver.solid),
        frosted: FROSTED.with(Cell::get) && !(saver.on && saver.solid),
    }
}

/// The Look setting's reach with the wallpaper's hues, as the panel last
/// sampled it (`super::wallpaper`), the accent on the colour the Look pane
/// picked. Off until a sample exists: a wallpaper with no usable colour, or
/// one not sampled yet, leaves the tokens shipped.
fn tint(reach: Reach, sample: Option<&Sample>, pick: u8) -> Tint {
    if reach == Reach::Off {
        return Tint::Off;
    }
    match (reach, sample.map(|s| s.palette(usize::from(pick)))) {
        (Reach::Accents, Some(p)) => Tint::Accents(p),
        (Reach::Full, Some(p)) => Tint::Full(p),
        _ => Tint::Off,
    }
}

/// The mode the sun asks for, or dark where no location is known.
fn sun_mode() -> Mode {
    super::sun::daylight_now()
        .map(|e| super::sun::mode(e, shown_mode()))
        .unwrap_or(Mode::Dark)
}

/// `wanted` if it may be shown now: at startup, while the session is
/// locked, or once it has waited `PATIENCE`. Otherwise the mode on screen,
/// with `wanted` remembered.
fn when_unseen(wanted: Mode) -> Mode {
    let now = shown_mode();
    if wanted == now || !STARTED.with(Cell::get) {
        PENDING.with(|p| *p.borrow_mut() = None);
        return wanted;
    }
    let since = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        match *p {
            Some((m, t)) if m == wanted => t,
            _ => {
                *p = Some((wanted, Instant::now()));
                Instant::now()
            }
        }
    });
    if super::locked::is_locked() || since.elapsed() >= PATIENCE {
        PENDING.with(|p| *p.borrow_mut() = None);
        wanted
    } else {
        now
    }
}

/// The mode Auto shows: the sun's, at once when Auto was chosen just now
/// (the person asked, and is looking at it), else when nobody is looking
/// ([`when_unseen`]).
fn auto_mode(sun: Mode, chosen_now: bool) -> Mode {
    if chosen_now {
        PENDING.with(|p| *p.borrow_mut() = None);
        return sun;
    }
    when_unseen(sun)
}

/// `POSTURE_MODE` forces a mode: the render harness checks both.
fn forced() -> Option<Mode> {
    match std::env::var("POSTURE_MODE").as_deref() {
        Ok("light") => Some(Mode::Light),
        Ok("dark") => Some(Mode::Dark),
        _ => None,
    }
}

/// The theme inputs right now: the owner's answer, published, in every
/// process but the owner; resolved here in the owner, and in a process that
/// finds nothing published yet (the owner is not up).
pub fn inputs() -> Inputs {
    if !OWNER.with(Cell::get)
        && let Some(mut inputs) = published()
    {
        if let Some(mode) = forced() {
            inputs.mode = mode;
        }
        FOLLOWED.with(|f| f.set(Some(inputs)));
        return inputs;
    }
    let inputs = resolve();
    if OWNER.with(Cell::get) {
        publish(inputs);
    }
    inputs
}

/// Resolve the inputs from the Look settings, the sun and the wallpaper's
/// cache line.
fn resolve() -> Inputs {
    let look = posture_model::store::with(|s| s.look());
    let saver_dark = saver_dark().then_some(Mode::Dark);
    // Whether the mode setting moved since the last resolution: then the
    // person just chose it, and Auto shows the sun's answer at once.
    let chosen_now = SETTING.with(|c| c.replace(Some(look.mode))) != Some(look.mode);
    let mode = forced().or(saver_dark).unwrap_or_else(|| match look.mode {
        // A choice made in the pane applies at once: the person made it.
        ThemeMode::Dark => Mode::Dark,
        ThemeMode::Light => Mode::Light,
        ThemeMode::Auto => auto_mode(sun_mode(), chosen_now),
    });
    // One read of the one-line cache for both of the wallpaper's inputs.
    // While the battery saver holds the wallpaper at solid black, text standing on
    // bare wallpaper (the lock screen's switch-user button) sits on black
    // rather than on the cached image behind it.
    let (sample, backdrop) = match super::wallpaper::read() {
        Some((sample, backdrop)) => (sample, Some(backdrop)),
        None => (None, None),
    };
    let backdrop = if BLACKOUT.with(Cell::get) {
        Some(Backdrop {
            luminance: 0,
            spread: 0,
        })
    } else {
        backdrop
    };
    let tint = tint(look.tint, sample.as_ref(), look.tint_colour);
    SHOWN.with(|s| s.set(mode));
    TINT.with(|t| t.set(tint));
    BACKDROP.with(|b| b.set(backdrop));
    STARTED.with(|s| s.set(true));
    build(&look, mode, tint, backdrop)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Choosing Auto shows the sun's mode at once; the sun moving while Auto
    /// is already set waits until nobody is looking.
    #[test]
    fn auto_applies_at_once_when_chosen_and_waits_when_the_sun_moves() {
        STARTED.with(|s| s.set(true));
        SHOWN.with(|s| s.set(Mode::Dark));
        PENDING.with(|p| *p.borrow_mut() = None);
        // Chosen just now: the sun says light, light it is.
        assert_eq!(auto_mode(Mode::Light, true), Mode::Light);
        // Already on Auto, the sun turns: the dark on screen stays for now.
        SHOWN.with(|s| s.set(Mode::Dark));
        assert_eq!(auto_mode(Mode::Light, false), Mode::Dark);
        assert!(PENDING.with(|p| p.borrow().is_some()));
        // Choosing Auto again clears the wait and applies.
        assert_eq!(auto_mode(Mode::Light, true), Mode::Light);
        assert!(PENDING.with(|p| p.borrow().is_none()));
    }

    /// The battery saver's three changes go over the Look settings, and
    /// leave with it.
    #[test]
    fn the_battery_saver_layers_over_the_settings() {
        let look = Look::default();
        let plain = build(&look, Mode::Light, Tint::Off, None);
        assert_eq!((plain.motion, plain.solid), (100, false));
        let saver = Saver {
            on: true,
            dark: true,
            still: true,
            solid: true,
        };
        assert!(set_saver(saver));
        assert!(!set_saver(saver), "no change, no resolve");
        assert!(saver_dark());
        let saving = build(&look, Mode::Dark, Tint::Off, None);
        assert_eq!((saving.motion, saving.solid), (0, true));
        // Switched off in the settings while it saves: at once.
        set_saver(Saver {
            dark: false,
            ..saver
        });
        set_blackout(true);
        assert!(!saver_dark());
        set_blackout(false);
        assert!(set_saver(Saver::OFF));
        assert_eq!(build(&look, Mode::Light, Tint::Off, None), plain);
    }

    /// The forced dark wins over Light and waits for the black wallpaper to
    /// go. Letting go of it brings Auto's sun answer back at once.
    #[test]
    fn the_savers_dark_ends_with_the_black_wallpaper() {
        STARTED.with(|s| s.set(true));
        set_saver(Saver {
            on: true,
            dark: true,
            ..Saver::OFF
        });
        assert!(set_blackout(true));
        assert!(!set_blackout(true), "no change, no resolve");
        let resolved = resolve();
        assert_eq!(resolved.mode, Mode::Dark);
        assert_eq!(
            resolved.backdrop,
            Some(Backdrop {
                luminance: 0,
                spread: 0,
            })
        );
        set_saver(Saver::OFF);
        assert!(saver_dark(), "still black behind it");
        assert!(set_blackout(false));
        assert!(!saver_dark());
        // The next resolution reads as a fresh choice of the setting.
        assert_eq!(SETTING.with(Cell::get), None);
    }

    /// What the owner writes is what a follower reads, tint and backdrop
    /// included.
    #[test]
    fn the_published_inputs_round_trip() {
        let inputs = Inputs {
            mode: Mode::Light,
            tint: posture_tokens::Tint::Full(posture_tokens::Palette {
                primary: 200,
                ground: 30,
                secondary: Some(310),
            }),
            backdrop: Some(Backdrop {
                luminance: 62,
                spread: 9,
            }),
            ..Inputs::default()
        };
        let json = serde_json::to_string(&inputs).unwrap();
        assert_eq!(serde_json::from_str::<Inputs>(&json).unwrap(), inputs);
    }
}
