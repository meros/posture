//! The glass material following the theme's colour fade (docs/internals/design-system.md
//! §4), and the one thread every material push goes through.
//!
//! A mode switch moves five material values (`tokens::material`). Sent in one
//! command, the glass jumps while the stylesheet beside it fades over `page`;
//! so [`send`] walks from what the compositor has to the new material over
//! the same duration and curve as `theme::fade`, [`STEP`] apart, with the
//! exact end value last.
//!
//! The walk runs on its own thread ([`worker`]) against the wall clock, not
//! on GTK's frame clock. A frame that restyles a panel full of rows takes
//! tens of milliseconds, and the glass is the compositor's: it has no reason
//! to stutter with it, or to cost the main thread anything. The thread is
//! also the one place a push is sent from, so pushes run in order, a newer
//! one replaces a waiting one, and the last value sent is the last value
//! set. (An idle-priority completion on the main loop, the first design,
//! starved for the whole fade while the frames kept the loop busy.)

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::glass::{System, Tuning};
use posture_tokens::{Rgb, tint};

/// Between pushes: one for every refresh of a 120 Hz screen, so the glass
/// fades as evenly as the stylesheet beside it. Each push waits for sway's
/// answer, so a slow one makes the walk coarser and never longer. It lasts
/// one `page`, on a theme switch only.
const STEP: Duration = Duration::from_millis(8);

/// What the compositor is to come to, whole: the thread works out what to say
/// for it, so a goal that replaces another one never loses a part of it.
#[derive(Clone)]
struct Goal {
    system: System,
    /// There is glass behind Posture's cards. Without it they are opaque, and
    /// what stands on glass that the compositor draws itself, the tab strip
    /// first, still follows the look: its titles do.
    cards: bool,
    /// Something else may have turned the glass on or off (a config, a
    /// process before this one): say it even if this one has not moved it.
    again: bool,
    from: Tuning,
    to: Tuning,
    start: Instant,
    span: Duration,
    /// When the glass behind cards goes, without `cards`: once they are
    /// opaque. They fade to that over `page`, and see-through cards with
    /// nothing behind them would show the windows under them.
    off: Instant,
}

impl Goal {
    /// The goal `to`, coming from where `before` has got to, over `span` when
    /// there is something to fade from.
    fn after(
        before: Option<&Goal>,
        system: &System,
        to: Tuning,
        cards: bool,
        (now, span, page): (Instant, Duration, Duration),
    ) -> Goal {
        let from = before.map_or_else(|| to.clone(), |b| b.at(now));
        let off = match before {
            Some(b) if !b.cards => b.off,
            _ => now + page,
        };
        Goal {
            system: system.clone(),
            cards,
            again: false,
            span: if from == to { Duration::ZERO } else { span },
            from,
            to,
            start: now,
            off,
        }
    }

    fn walked(&self, now: Instant) -> bool {
        now >= self.start + self.span
    }

    /// Where the glass is at `now`.
    fn at(&self, now: Instant) -> Tuning {
        if self.walked(now) {
            return self.to.clone();
        }
        let t = now.saturating_duration_since(self.start).as_secs_f64() / self.span.as_secs_f64();
        between(&self.from, &self.to, crate::anim::standard(t))
    }
}

/// The thread's side: what it last said about the switch.
#[derive(Default)]
struct Pusher {
    cards: Option<bool>,
}

impl Pusher {
    /// The message for `goal` at `now`, and how long until the next one.
    fn step(&mut self, goal: &Goal, now: Instant) -> (String, Option<Duration>) {
        let glass = goal.at(now);
        let mut say = Vec::new();
        let mut next = (!goal.walked(now)).then_some(STEP);
        if goal.cards {
            // In the message of the material, so the old one never shows.
            if self.cards.replace(true) != Some(true) {
                say.push(goal.system.switch_command(true));
            }
            say.push(goal.system.command(&glass));
        } else {
            say.push(goal.system.drawn_by_compositor(&glass));
            if now >= goal.off {
                if self.cards.replace(false) != Some(false) {
                    say.push(goal.system.switch_command(false));
                }
            } else {
                next = next.or(Some(goal.off - now));
            }
        }
        say.retain(|c| !c.is_empty());
        (say.join("; "), next)
    }

    /// Before the first step of `goal`.
    fn take(&mut self, goal: &Goal) {
        if goal.again {
            self.cards = None;
        }
    }
}

thread_local! {
    /// What the compositor has, or is walking to: the start of the next fade.
    static GOAL: RefCell<Option<Goal>> = const { RefCell::new(None) };
}

/// The one thread that talks to sway about the material.
fn worker() -> &'static Sender<Goal> {
    static TX: OnceLock<Sender<Goal>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = channel::<Goal>();
        if let Err(e) = std::thread::Builder::new()
            .name("glass-push".into())
            .spawn(move || serve(&rx))
        {
            log::warn!("glass: no push thread: {e}");
        }
        tx
    })
}

fn say(cmd: &str) {
    if cmd.is_empty() {
        return;
    }
    if let Err(e) = posture_base_core::sway::ipc::run_command_blocking(cmd) {
        log::warn!("{e}");
    }
}

/// The thread's loop: the newest goal wins, and one steps until it is there
/// or a newer one replaces it.
fn serve(rx: &Receiver<Goal>) {
    let mut pusher = Pusher::default();
    let mut next = rx.recv().ok();
    while let Some(mut goal) = next.take() {
        while let Ok(newer) = rx.try_recv() {
            let again = goal.again;
            goal = newer;
            goal.again |= again;
        }
        pusher.take(&goal);
        next = loop {
            let now = Instant::now();
            let (cmd, wait) = pusher.step(&goal, now);
            say(&cmd);
            let Some(wait) = wait else {
                break rx.recv().ok();
            };
            match rx.recv_timeout(wait.saturating_sub(now.elapsed())) {
                Ok(newer) => break Some(newer),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
    }
}

/// Bring the compositor to `to`, with glass behind the cards or without:
/// over `page` with `fade`, unless motion is off or this is the first push
/// of the process, and at once otherwise. `again`: see [`Goal::again`].
pub fn show(system: &System, to: Tuning, cards: bool, fade: bool, again: bool) {
    let page = Duration::from_secs_f64(crate::anim::ms(posture_tokens::motion::PAGE) / 1000.0);
    let span = if fade { page } else { Duration::ZERO };
    let goal = GOAL.with(|g| {
        let mut g = g.borrow_mut();
        let times = (Instant::now(), span, page);
        let mut goal = Goal::after(g.as_ref(), system, to, cards, times);
        *g = Some(goal.clone());
        goal.again = again;
        goal
    });
    let _ = worker().send(goal);
}

/// Whether there is glass behind the cards, as last asked for.
fn cards() -> bool {
    GOAL.with(|g| g.borrow().as_ref().is_none_or(|g| g.cards))
}

/// Push `tuning` now, stopping any fade: a live edit in the Glass pane, a
/// reset. Without glass behind the cards, only to what the compositor draws.
pub fn direct(system: &System, tuning: &Tuning) {
    show(system, tuning.clone(), cards(), false, false);
}

/// Fade from where the glass is to `to`.
pub fn send(system: &System, to: Tuning) {
    show(system, to, cards(), true, false);
}

/// The fill a material shows, sentinels resolved: `none` and a negative
/// alpha mean the card's own paint, and every glass card paints the fill
/// key (`tokens::SURFACE_KEY`), so that is what "its own" is.
fn fill(m: &super::glass::Material) -> (Rgb, f64) {
    let key = posture_tokens::SURFACE_KEY;
    let colour = m.fill_rgb().map_or(key.0, |(r, g, b)| Rgb(r, g, b));
    let alpha = if m.fill_alpha < 0.0 {
        key.1
    } else {
        m.fill_alpha
    };
    (colour, alpha)
}

/// `photochromic` `t` of the way from `a` to `b`, along what it does rather
/// than along the number. Positive is a ceiling whose strength is `1/p` (a
/// small `p` is the *strongest* cap, so a straight line from 0.35 to −0.43
/// darkened the glass half way through a switch to light); zero is off;
/// negative is a lift of `-p`. A ceiling fades out by its strength, a lift
/// grows from nothing, and a switch from one to the other does the first
/// half, then the second.
fn photochromic(a: f64, b: f64, t: f64) -> f64 {
    let ceiling = |p: f64| if p > 0.0 { 1.0 / p } else { 0.0 };
    let lift = |p: f64| if p < 0.0 { -p } else { 0.0 };
    let from_ceiling = |s: f64| if s > 0.0 { 1.0 / s } else { 0.0 };
    let mix = |x: f64, y: f64, t: f64| x + (y - x) * t;
    match (a > 0.0, b > 0.0, a < 0.0, b < 0.0) {
        // Ceiling to ceiling (or to or from off): by strength.
        (_, _, false, false) => from_ceiling(mix(ceiling(a), ceiling(b), t)),
        // Lift to lift (or to or from off): straight.
        (false, false, _, _) => -mix(lift(a), lift(b), t),
        // Across: out, then in.
        _ if t < 0.5 => {
            let s = 2.0 * t;
            if a > 0.0 {
                from_ceiling(mix(ceiling(a), 0.0, s))
            } else {
                -mix(lift(a), 0.0, s)
            }
        }
        _ => {
            let s = 2.0 * t - 1.0;
            if b > 0.0 {
                from_ceiling(mix(0.0, ceiling(b), s))
            } else {
                -mix(0.0, lift(b), s)
            }
        }
    }
}

/// `t` of the way from `a` to `b`: the ends exactly, and between them every
/// number straight except `photochromic` (see there), the fill through
/// OKLCH (`tint::blend`) with its sentinels resolved, and what is a word (the
/// surface kind) at `b`'s from the first frame.
fn between(a: &Tuning, b: &Tuning, t: f64) -> Tuning {
    if t <= 0.0 {
        return a.clone();
    }
    if t >= 1.0 {
        return b.clone();
    }
    let n = |x: f64, y: f64| x + (y - x) * t;
    let mut out = b.clone();
    out.material = between_materials(&a.material, &b.material, t);
    out.bezel_scale = n(a.bezel_scale, b.bezel_scale);
    out
}

/// [`between`] for one material.
fn between_materials(
    ma: &super::glass::Material,
    mb: &super::glass::Material,
    t: f64,
) -> super::glass::Material {
    let n = |x: f64, y: f64| x + (y - x) * t;
    let mut out = mb.clone();
    let m = &mut out;
    macro_rules! numbers {
        ($($f:ident),*) => { $( m.$f = n(ma.$f, mb.$f); )* };
    }
    numbers!(
        refraction,
        dispersion,
        samples,
        reflection,
        lensing,
        frost_radius,
        absorb,
        specular,
        frost,
        shine,
        reflect_blur,
        contact_angle,
        tail,
        tail_length
    );
    m.photochromic = photochromic(ma.photochromic, mb.photochromic, t);
    let ((ca, aa), (cb, ab)) = (fill(ma), fill(mb));
    let c = tint::blend(ca, cb, t);
    m.set_fill_rgb(Some((c.0, c.1, c.2)));
    m.fill_alpha = n(aa, ab);
    out
}

/// A process that shows one look after another, on a clock of its own, for
/// the law in `theme::law`: the messages the thread would send.
#[cfg(test)]
pub(crate) struct Played {
    goal: Option<Goal>,
    pusher: Pusher,
    now: Instant,
}

#[cfg(test)]
impl Played {
    pub(crate) fn new() -> Played {
        Played {
            goal: None,
            pusher: Pusher::default(),
            now: Instant::now(),
        }
    }

    /// [`show`], and what it sends within `part` of `page`: all of it from 1.
    pub(crate) fn show(
        &mut self,
        system: &System,
        to: Tuning,
        (cards, again): (bool, bool),
        page: Duration,
        part: f64,
    ) -> Vec<String> {
        let times = (self.now, page, page);
        let mut goal = Goal::after(self.goal.as_ref(), system, to, cards, times);
        self.goal = Some(goal.clone());
        goal.again = again;
        self.pusher.take(&goal);
        let end = self.now + page.mul_f64(part);
        let mut sent = Vec::new();
        loop {
            let (cmd, wait) = self.pusher.step(&goal, self.now);
            sent.push(cmd);
            if wait.is_none() || self.now >= end {
                self.now = end;
                return sent;
            }
            // One step on the way: what is between is `between`'s to test.
            self.now = (self.now + page / 2).min(end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::glass::Material;
    use super::*;

    fn tuning(fill: &str, alpha: f64, frost: f64) -> Tuning {
        let mut m: Material = super::super::preset::ALL[0].material();
        m.fill_color = fill.to_string();
        m.fill_alpha = alpha;
        m.frost = frost;
        Tuning {
            material: m,
            bezel_scale: 1.0,
            thickness_ratio: 0.0,
            clarity: 0.0,
            frost_scale: 1.0,
        }
    }

    #[test]
    fn the_ends_are_exact_and_the_middle_is_between() {
        let (a, b) = (tuning("#32302f", 0.50, 0.33), tuning("#ebe9e4", 0.65, 0.45));
        assert_eq!(between(&a, &b, 1.0), b);
        let start = between(&a, &b, 0.0);
        assert_eq!(start.material.fill_alpha, a.material.fill_alpha);
        assert_eq!(start.material.fill_color, a.material.fill_color);
        let mid = between(&a, &b, 0.5);
        assert!((mid.material.fill_alpha - 0.575).abs() < 1e-9);
        assert!((mid.material.frost - 0.39).abs() < 1e-9);
        let l = |t: &Tuning| {
            let (r, g, b) = t.material.fill_rgb().unwrap();
            posture_tokens::Oklch::from(Rgb(r, g, b)).0
        };
        assert!(l(&a) < l(&mid) && l(&mid) < l(&b));
    }

    /// The shipped dark material leaves the fill to the card; a fade from it
    /// starts from the card's own paint, the key, not from a jump.
    #[test]
    fn an_unset_fill_fades_from_the_key() {
        let (a, b) = (tuning("none", -1.0, 0.3), tuning("#ebe9e4", 0.5, 0.3));
        let early = between(&a, &b, 0.05);
        let (r, g, bl) = early.material.fill_rgb().unwrap();
        let key = posture_tokens::SURFACE_KEY;
        assert!((Rgb(r, g, bl).css() == key.0.css()) || (r - key.0.0).abs() < 0.05);
        assert!((early.material.fill_alpha - 0.5).abs() < 1e-9);
        assert_eq!(between(&a, &b, 0.0), a);
        assert_eq!(between(&a, &b, 1.0), b);
    }

    #[test]
    fn a_ceiling_fades_out_before_a_lift_fades_in() {
        // Never a small positive number: that is the strongest ceiling.
        for i in 0..=100 {
            let t = f64::from(i) / 100.0;
            let p = photochromic(0.35, -0.43, t);
            assert!(p <= 0.0 || p >= 0.35 - 1e-9, "t {t}: {p}");
        }
        assert!((photochromic(0.35, -0.43, 0.0) - 0.35).abs() < 1e-9);
        assert!((photochromic(0.35, -0.43, 1.0) + 0.43).abs() < 1e-9);
        assert_eq!(photochromic(0.35, -0.43, 0.5), 0.0);
        assert!((photochromic(-0.43, -0.50, 0.5) + 0.465).abs() < 1e-9);
    }

    /// The whole walk through the shader's model of the glass body: a
    /// switch from the dark material to the light one gets lighter at every
    /// step, over a black, a grey and a white backdrop. No dip on the way.
    #[test]
    fn dark_to_light_brightens_the_body_at_every_step() {
        use posture_tokens::{Contrast, Inputs, Mode};
        let body = |t: &Tuning, behind: Rgb| {
            let m = &t.material;
            let (fill_color, fill_alpha) = fill(m);
            let model = posture_tokens::material::Material {
                fill_color,
                fill_alpha,
                absorb: m.absorb,
                photochromic: m.photochromic,
                frost: m.frost,
            };
            posture_tokens::Oklch::from(posture_tokens::material::glass_body(behind, &model)).0
        };
        let with = |mode: Mode| {
            let tm = posture_tokens::material(Inputs {
                mode,
                contrast: Contrast::Standard,
                ..Inputs::default()
            });
            let mut t = tuning(&tm.fill_color.css(), tm.fill_alpha, tm.frost);
            t.material.absorb = tm.absorb;
            t.material.photochromic = tm.photochromic;
            t
        };
        // The shipped dark material, sentinels and all, and the light one.
        let mut dark = with(Mode::Dark);
        dark.material.fill_color = "none".into();
        dark.material.fill_alpha = -1.0;
        let light = with(Mode::Light);
        for behind in [Rgb::BLACK, Rgb(0.5, 0.5, 0.5), Rgb::WHITE] {
            let mut prev = body(&dark, behind);
            for i in 1..=50 {
                let now = body(&between(&dark, &light, f64::from(i) / 50.0), behind);
                assert!(
                    now >= prev - 0.005,
                    "over {}: step {i} {prev:.3} -> {now:.3}",
                    behind.css()
                );
                prev = now;
            }
        }
    }
}
