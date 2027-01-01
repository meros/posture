//! The line of the face in the face indicator: a stretch of a track, known by where its two ends are.
//!
//! The rule is that the line never slides, turns or changes its curve as a whole. An end moves along
//! the track, the other end follows, and what is between them stays where it is. The track is the
//! head's circle, round as often as it takes, and then off it and in to one of the three mouths.
//!
//! Places on the track are lengths in units of the face's grid, clockwise. Seen in a mirror the
//! track leaves the circle on the other side, so the line can go in at the side it is nearest to.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::LazyLock;

use gtk4::gsk;

use super::FaceState;
use super::face_mark::point;
use crate::anim::Spring;

/// The circle's radius: with the line's thickness it fills the grid.
const R: f64 = 12.6;
pub(super) const INK: f64 = 2.8;
const ROUND: f64 = TAU * R;

/// Half the length of the line while it looks, as an angle, and where its middle is then: up
/// towards the camera, on the right.
const LOOK_HALF: f64 = 0.95;
const LOOK_AT: f64 = -0.4;

/// A way off the circle and in to a mouth.
struct Mouth {
    /// The angle where it leaves the circle.
    leaves: f64,
    /// Points [`STEP`] apart, from there and a little past the mouth, for an end that swings over.
    points: Vec<[f64; 2]>,
    /// Where the ends rest, from where it leaves.
    tail: f64,
    head: f64,
}

const STEP: f64 = 0.25;
const OVER: f64 = 5.0;

impl Mouth {
    /// `curve` runs from the circle to the end of the mouth, which is its last `length`, and on.
    fn new(leaves: f64, length: f64, curve: &[[f64; 2]], over: &[[f64; 2]]) -> Mouth {
        let far = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let head = curve.windows(2).map(|w| far(w[0], w[1])).sum::<f64>();
        let mut points = vec![curve[0]];
        let (mut at, mut due) = (0.0, STEP);
        let all: Vec<_> = curve.iter().chain(over).copied().collect();
        for w in all.windows(2) {
            let long = far(w[0], w[1]);
            while due <= at + long {
                let t = (due - at) / long;
                points.push([0, 1].map(|i| w[0][i] + (w[1][i] - w[0][i]) * t));
                due += STEP;
            }
            at += long;
        }
        Mouth {
            leaves,
            points,
            tail: head - length,
            head,
        }
    }

    fn at(&self, s: f64) -> [f64; 2] {
        let i = (s / STEP).clamp(0.0, (self.points.len() - 1) as f64);
        let (a, b) = (self.points[i as usize], self.points[i.ceil() as usize]);
        [0, 1].map(|k| a[k] + (b[k] - a[k]) * i.fract())
    }
}

/// Points along part of a circle.
fn arc([x, y]: [f64; 2], r: f64, from: f64, to: f64) -> Vec<[f64; 2]> {
    (0..=64)
        .map(|i| from + (to - from) * f64::from(i) / 64.0)
        .map(|a| [x + r * a.cos(), y + r * a.sin()])
        .collect()
}

/// A small smile under the eyes. A curve takes the line from high on the circle to its corner.
static SMILE: LazyLock<Mouth> = LazyLock::new(|| {
    let (leaves, r, middle, half) = (-0.95_f64, 7.6, [0.0, 0.5], 1.15);
    let corner = FRAC_PI_2 - half;
    let from = [R * leaves.cos(), R * leaves.sin()];
    let to = [r * corner.cos(), middle[1] + r * corner.sin()];
    let out = [from[0] - leaves.sin() * 7.5, from[1] + leaves.cos() * 7.5];
    let into = [to[0] + corner.sin() * 6.0, to[1] - corner.cos() * 6.0];
    let mut curve: Vec<_> = (0..=64)
        .map(|i| {
            let t = f64::from(i) / 64.0;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            [0, 1].map(|k| a * from[k] + b * out[k] + c * into[k] + d * to[k])
        })
        .collect();
    let end = FRAC_PI_2 + half;
    curve.extend(&arc(middle, r, corner, end)[1..]);
    let over = arc(middle, r, end, end + OVER / r);
    Mouth::new(leaves, 2.0 * half * r, &curve, &over[1..])
});

/// A short flat mouth: a tighter turn until the line heads across, then straight on.
static FLAT: LazyLock<Mouth> = LazyLock::new(|| {
    let (leaves, half, height) = (0.31_f64, 2.5, 6.4);
    let r = (height - R * leaves.sin()) / (1.0 - leaves.sin());
    let turn = [(R - r) * leaves.cos(), (R - r) * leaves.sin()];
    let mut curve = arc(turn, r, leaves, FRAC_PI_2);
    curve.push([-half, height]);
    Mouth::new(leaves, 2.0 * half, &curve, &[[-half - OVER, height]])
});

/// A frown: the same turn a little further, then over an arch the other way.
static FROWN: LazyLock<Mouth> = LazyLock::new(|| {
    let (r, arch, half, top) = (5.0_f64, 8.4, 4.9, 5.2);
    let under = top + arch;
    // The turn touches the circle from the inside and the arch from the outside.
    let y = (under * under - (r + arch).powi(2) + (R - r).powi(2)) / (2.0 * under);
    let x = ((R - r).powi(2) - y * y).sqrt();
    let leaves = y.atan2(x);
    let mut curve = arc([x, y], r, leaves, (under - y).atan2(-x));
    let end = -FRAC_PI_2 - half / arch;
    curve.extend(&arc([0.0, under], arch, (y - under).atan2(x), end)[1..]);
    let over = arc([0.0, under], arch, end, end - OVER / arch);
    Mouth::new(leaves, 2.0 * half, &curve, &over[1..])
});

fn mouth(state: FaceState) -> Option<&'static Mouth> {
    match state {
        FaceState::Looking | FaceState::Found => None,
        FaceState::Ok => Some(&SMILE),
        FaceState::Dark => Some(&FLAT),
        FaceState::Fail => Some(&FROWN),
    }
}

/// How quick the end in front is, and the one that follows (spring stiffness).
type Pace = (f64, f64);
const GLANCE: Pace = (300.0, 130.0);
const TURN: Pace = (420.0, 200.0);
const CLOSE: Pace = (420.0, 420.0);
const CRAWL: Pace = (420.0, 300.0);
/// These land within the `enter` token: the lock opens then.
const SMILING: Pace = (700.0, 560.0);
const BACK_OUT: Pace = (900.0, 700.0);

#[cfg_attr(test, derive(Clone))]
pub(super) struct Line {
    /// The ends, the head clockwise of the tail.
    tail: Spring,
    head: Spring,
    mirrored: bool,
    /// The mouth it goes to or is in, and where on the track the way there leaves the circle.
    way: Option<(&'static Mouth, f64)>,
    /// The mouth it goes to once it is out of the one it is in.
    next: Option<FaceState>,
}

impl Line {
    /// At rest in `state`.
    pub(super) fn new(state: FaceState) -> Line {
        let (tail, head, way) = match (state, mouth(state)) {
            (_, Some(m)) => {
                let leaves = m.leaves * R;
                (leaves + m.tail, leaves + m.head, Some((m, leaves)))
            }
            (FaceState::Found, _) => (-FRAC_PI_2 * R, -FRAC_PI_2 * R + ROUND, None),
            _ => ((LOOK_AT - LOOK_HALF) * R, (LOOK_AT + LOOK_HALF) * R, None),
        };
        let end = |at| Spring::critically_damped(TURN.0, at).with_epsilon(0.02, 0.2);
        Line {
            tail: end(tail),
            head: end(head),
            mirrored: false,
            way,
            next: None,
        }
    }

    pub(super) fn turn_to(&mut self, state: FaceState) {
        self.next = None;
        let inside = self.inside();
        if inside.is_none() {
            // Not in there yet, so it need not go.
            self.way = None;
        }
        match (mouth(state), inside) {
            (Some(m), Some(now)) if std::ptr::eq(m, now) => {
                let leaves = m.leaves_at(self.way);
                self.pull(leaves + m.tail, leaves + m.head);
            }
            // From one mouth to another: out to the circle first.
            (Some(_), Some(_)) => {
                self.next = Some(state);
                self.look(LOOK_AT, BACK_OUT);
            }
            (Some(m), None) => self.enter(m, state),
            (None, _) if state == FaceState::Looking => self.look(LOOK_AT, TURN),
            (None, _) => {
                let head = match self.way {
                    Some((_, leaves)) if inside.is_some() => leaves,
                    _ => self.middle() + ROUND / 2.0,
                };
                self.pull(head - ROUND, head);
                self.pace(CLOSE, true);
            }
        }
    }

    /// Look to the other side, over the top.
    pub(super) fn glance(&mut self, right: bool) {
        self.look(if right { LOOK_AT } else { PI - LOOK_AT }, GLANCE);
    }

    /// Advance by `dt` seconds; true once nothing moves.
    pub(super) fn step(&mut self, dt: f64, scale: f64) -> bool {
        let still = self.tail.step_with_scale(dt, scale) & self.head.step_with_scale(dt, scale);
        self.stay_out();
        if self.inside().is_none()
            && let Some(state) = self.next.take()
        {
            self.turn_to(state);
            return false;
        }
        still
    }

    /// The mouth the line reaches into, if it has left the circle.
    fn inside(&self) -> Option<&'static Mouth> {
        self.way
            .filter(|(_, leaves)| self.head.value() > *leaves)
            .map(|(m, _)| m)
    }

    /// On the circle and not on the way in, there is no way off it.
    fn stay_out(&mut self) {
        if let Some((_, leaves)) = self.way
            && self.head.value() <= leaves
            && self.head.target() <= leaves
        {
            self.way = None;
        }
    }

    fn middle(&self) -> f64 {
        (self.tail.value() + self.head.value()) / 2.0
    }

    fn pull(&mut self, tail: f64, head: f64) {
        self.tail.set_target(tail);
        self.head.set_target(head);
    }

    fn pace(&mut self, (front, back): Pace, clockwise: bool) {
        let (head, tail) = if clockwise {
            (front, back)
        } else {
            (back, front)
        };
        for (end, k) in [(&mut self.head, head), (&mut self.tail, tail)] {
            end.set_params(k, 1.5 * k.sqrt());
        }
    }

    /// Be the short arc of a face that looks, with its middle at the angle `at`.
    fn look(&mut self, at: f64, pace: Pace) {
        let at = R * if self.mirrored { PI - at } else { at };
        let half = LOOK_HALF * R;
        let rounds = match self.way {
            // Back out the way it came.
            Some((_, leaves)) => ((leaves - at - half) / ROUND).floor(),
            None => ((self.middle() - at) / ROUND).round(),
        };
        let at = at + rounds * ROUND;
        self.pull(at - half, at + half);
        self.pace(pace, at > self.middle());
    }

    /// Go in to `m`, from the circle, on the side that is nearest in front of an end.
    fn enter(&mut self, m: &'static Mouth, state: FaceState) {
        let leaves = m.leaves * R;
        if self.head.value() - self.tail.value() > ROUND - 0.3 {
            // A closed ring shows no ends, so they can be where the way in is.
            self.tail.snap(leaves - ROUND);
            self.head.snap(leaves);
        }
        let ahead = |end: f64| (leaves - end).rem_euclid(ROUND);
        if ahead(PI * R - self.tail.value()) < ahead(self.head.value()) {
            self.mirror();
        }
        let leaves = self.head.value() + ahead(self.head.value());
        self.way = Some((m, leaves));
        self.pull(leaves + m.tail, leaves + m.head);
        let pace = if state == FaceState::Ok {
            SMILING
        } else {
            CRAWL
        };
        self.pace(pace, true);
    }

    /// The same line, with its places counted in the mirror.
    fn mirror(&mut self) {
        let flip = |end: Spring| {
            let mut flipped = end;
            flipped.snap(PI * R - end.value());
            flipped.set_target(PI * R - end.target());
            flipped.kick(-end.velocity());
            flipped
        };
        (self.tail, self.head) = (flip(self.head), flip(self.tail));
        self.mirrored = !self.mirrored;
    }

    fn place(&self, s: f64) -> [f64; 2] {
        let [x, y] = match self.way {
            Some((m, leaves)) if s > leaves => m.at(s - leaves),
            _ => [R * (s / R).cos(), R * (s / R).sin()],
        };
        [if self.mirrored { -x } else { x }, y]
    }

    /// The places the line is drawn through.
    fn places(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        let tail = self.tail.value();
        let long = (self.head.value() - tail).max(0.1);
        // Short enough that the corners between them are under a hundredth of a pixel.
        let n = (long / 0.5).ceil();
        (0..=n as u32).map(move |i| self.place(tail + long * f64::from(i) / n))
    }

    pub(super) fn path(&self) -> gsk::Path {
        let path = gsk::PathBuilder::new();
        if self.inside().is_none() && self.head.value() - self.tail.value() >= ROUND - 0.02 {
            path.add_circle(&point(0.0, 0.0), R as f32);
            return path.to_path();
        }
        for (i, [x, y]) in self.places().enumerate() {
            if i == 0 {
                path.move_to(x as f32, y as f32);
            } else {
                path.line_to(x as f32, y as f32);
            }
        }
        path.to_path()
    }
}

impl Mouth {
    fn leaves_at(&self, way: Option<(&'static Mouth, f64)>) -> f64 {
        way.map_or(self.leaves * R, |(_, leaves)| leaves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [FaceState; 5] = FaceState::ALL;
    const FRAME: f64 = 1.0 / 60.0;

    fn far(a: [f64; 2], b: [f64; 2]) -> f64 {
        (a[0] - b[0]).hypot(a[1] - b[1])
    }

    /// Every way a state can begin: a face that looks may look to either side.
    fn starts() -> Vec<(String, Line)> {
        let mut left = Line::new(FaceState::Looking);
        left.glance(false);
        while !left.step(FRAME, 1.0) {}
        let mut all: Vec<_> = STATES
            .iter()
            .map(|s| (format!("{s:?}"), Line::new(*s)))
            .collect();
        all.push(("Looking left".into(), left));
        all
    }

    /// The rule the line is made for: what is new is at its ends, and the rest is where it was.
    #[test]
    fn only_the_ends_of_the_line_move() {
        for to in STATES {
            for (from, mut line) in starts() {
                // A new state changes where the ends go and nothing that is seen.
                let before: Vec<_> = line.places().collect();
                line.turn_to(to);
                for p in line.places() {
                    let off = before.iter().map(|q| far(p, *q)).fold(f64::MAX, f64::min);
                    assert!(off < 0.3, "{from} to {to:?}: it jumps");
                }
                for _ in 0..240 {
                    let before = line.clone();
                    let still = line.step(FRAME, 1.0);
                    if line.mirrored == before.mirrored {
                        let mut s = before.tail.value().max(line.tail.value());
                        while s < before.head.value().min(line.head.value()) {
                            let moved = far(before.place(s), line.place(s));
                            assert!(moved < 1e-9, "{from} to {to:?}: its middle moves");
                            s += 0.5;
                        }
                    }
                    if still {
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn a_line_on_its_way_has_no_gap_and_stays_in_the_face() {
        for to in STATES {
            for (from, mut line) in starts() {
                line.turn_to(to);
                while !line.step(FRAME, 1.0) {
                    let places: Vec<_> = line.places().collect();
                    for w in places.windows(2) {
                        assert!(far(w[0], w[1]) < 0.6, "{from} to {to:?}: a gap");
                    }
                    for p in places {
                        assert!(far(p, [0.0, 0.0]) < R + 0.1, "{from} to {to:?}: outside");
                    }
                }
            }
        }
    }

    /// However it got there, a state looks the same (or mirrored, for the side it looks to).
    #[test]
    fn it_comes_to_rest_where_the_state_is() {
        for to in STATES {
            for (from, mut line) in starts() {
                line.turn_to(to);
                let end = (0..240).position(|_| line.step(FRAME, 1.0));
                assert!(end.is_some(), "{from} to {to:?} never stops");
                let rest: Vec<_> = Line::new(to).places().collect();
                for p in line.places() {
                    let off = rest.iter().map(|q| far(p, *q)).fold(f64::MAX, f64::min);
                    assert!(off < 0.35, "{from} to {to:?}: {off:.2} off");
                }
            }
        }
    }

    /// The lock opens one `enter` after the match (`face_settle` in crates/lock).
    #[test]
    fn the_smile_has_landed_when_the_lock_opens() {
        let enter = posture_tokens::motion::ENTER.ms / 1000.0;
        for (from, mut line) in starts() {
            line.turn_to(FaceState::Ok);
            for _ in 0..(enter / FRAME) as usize {
                line.step(FRAME, 1.0);
            }
            assert!(line.next.is_none(), "{from}: not even on its way");
            let off = [&line.tail, &line.head].map(|s| (s.value() - s.target()).abs());
            assert!(off.iter().all(|o| *o < 1.5), "{from}: {off:.1?} off");
        }
    }

    /// Under the chin it would be a spinner.
    #[test]
    fn a_glance_goes_over_the_top() {
        let mut line = Line::new(FaceState::Looking);
        for i in 0..8 {
            line.glance(i % 2 == 1);
            while !line.step(FRAME, 1.0) {
                let middle = line.place(line.middle());
                assert!(middle[1] < 0.0, "the line is under the middle");
            }
        }
    }

    /// States follow each other faster than the line moves.
    #[test]
    fn a_change_on_the_way_to_another_still_arrives() {
        for a in STATES {
            for b in STATES {
                for frames in [1, 4, 8] {
                    let mut line = Line::new(FaceState::Looking);
                    line.turn_to(a);
                    for _ in 0..frames {
                        line.step(FRAME, 1.0);
                    }
                    line.turn_to(b);
                    let end = (0..240).position(|_| line.step(FRAME, 1.0));
                    assert!(end.is_some(), "{a:?} to {b:?} never stops");
                    let rest: Vec<_> = Line::new(b).places().collect();
                    for [x, y] in line.places() {
                        let near = |x| rest.iter().any(|q| far([x, y], *q) < 0.35);
                        assert!(near(x) || near(-x), "{a:?} to {b:?} ends elsewhere");
                    }
                }
            }
        }
    }
}
