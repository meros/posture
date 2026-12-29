//! When the next picture goes out. No clock and no screen in here, so all of it is tested.
//!
//! Times are nanoseconds on the monotonic clock, [`Duration`] from its start.

use std::time::Duration;

/// Slowing to a stop, and starting up again.
pub const EASE: Duration = Duration::from_millis(2500);

/// While the speed changes it is looked at this often, also between two pictures.
const STEP: Duration = Duration::from_millis(33);

/// The video's own time against the clock's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    /// At this moment ...
    at: Duration,
    /// ... the video was here, and has gone on at `speed` since.
    position: Duration,
    speed: f64,
    /// What `speed` is on its way to: from, to, since when.
    ease: Option<(f64, f64, Duration)>,
}

impl Clock {
    pub fn new(now: Duration, position: Duration, speed: f64) -> Clock {
        Clock {
            at: now,
            position,
            speed,
            ease: None,
        }
    }

    pub fn position(&self, now: Duration) -> Duration {
        self.position + now.saturating_sub(self.at).mul_f64(self.speed)
    }

    /// When the picture at `position` is due, or `None` while the video stands still.
    pub fn due(&self, position: Duration) -> Option<Duration> {
        (self.speed > 1e-3)
            .then(|| self.at + position.saturating_sub(self.position).div_f64(self.speed))
    }

    /// The video was out of sight and is here again: it goes on where it was.
    pub fn go_on(&mut self, now: Duration, position: Duration) {
        self.at = now;
        self.position = position;
    }

    /// A new speed: at once, or eased as a video that is stopped by hand.
    pub fn set_speed(&mut self, now: Duration, to: f64, eased: bool) {
        self.position = self.position(now);
        self.at = now;
        if eased && (to - self.speed).abs() > 1e-3 {
            self.ease = Some((self.speed, to, now));
        } else {
            self.speed = to;
            self.ease = None;
        }
    }

    /// Move the speed on. Returns when to look again, while it changes.
    pub fn step(&mut self, now: Duration) -> Option<Duration> {
        let (from, to, since) = self.ease?;
        self.position = self.position(now);
        self.at = now;
        let t = now.saturating_sub(since).as_secs_f64() / EASE.as_secs_f64();
        if t >= 1.0 {
            self.speed = to;
            self.ease = None;
            return None;
        }
        // Slowing down settles, starting up gathers speed.
        let share = if to < from {
            1.0 - (1.0 - t).powi(3)
        } else {
            t.powi(3)
        };
        self.speed = from + (to - from) * share;
        Some(now + STEP)
    }

    pub fn stands_still(&self) -> bool {
        self.ease.is_none() && self.speed <= 1e-3
    }
}

/// The refreshes of a screen, as far as they are known.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Beat {
    period: Duration,
    last: Duration,
}

impl Beat {
    pub fn set_period(&mut self, period: Duration) {
        self.period = period;
    }

    /// The compositor said that a refresh was at `at`.
    pub fn heard(&mut self, at: Duration) {
        self.last = at;
    }

    /// How many pictures that last `lasts` each pass between two refreshes, unseen by this screen.
    pub fn pictures_between(&self, lasts: Duration) -> u32 {
        let in_one = self.period.as_secs_f64() / lasts.as_secs_f64().max(1e-6);
        (in_one.ceil() as u32).saturating_sub(1)
    }

    /// The moment to hand over a picture that is due at `due`: right after the refresh nearest to
    /// it. The compositor then has a whole refresh to draw it, and a video at a rate that divides
    /// the screen's gets the same number of refreshes for every picture.
    pub fn moment(&self, due: Duration) -> Duration {
        if self.period.is_zero() || due < self.last {
            return due;
        }
        let n = (due - self.last).as_nanos() as f64 / self.period.as_nanos() as f64;
        let nearest = self.last + self.period.mul_f64(n.round());
        // A quarter: past the refresh also when its time is only known to a millisecond or two.
        nearest + (self.period / 4).min(Duration::from_millis(2))
    }
}

/// The part of a picture that fills a screen: `(x, y, width, height)` in the picture's pixels. The
/// rest is cut off at the edges, as `bg … fill` does with a still.
pub fn fill(picture: (u32, u32), pixel_aspect: f64, screen: (u32, u32)) -> (f64, f64, f64, f64) {
    let (w, h) = (f64::from(picture.0), f64::from(picture.1) * pixel_aspect);
    let (sw, sh) = (f64::from(screen.0.max(1)), f64::from(screen.1.max(1)));
    let scale = (sw / w).max(sh / h);
    let (cw, ch) = ((sw / scale).min(w), (sh / scale).min(h) / pixel_aspect);
    ((w - cw) / 2.0, (f64::from(picture.1) - ch) / 2.0, cw, ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_video_goes_on_where_it_was_when_it_comes_back() {
        let mut c = Clock::new(ms(1000), ms(0), 1.0);
        assert_eq!(c.due(ms(40)), Some(ms(1040)));
        c.go_on(ms(9000), ms(40));
        assert_eq!(c.due(ms(80)), Some(ms(9040)));
    }

    #[test]
    fn half_speed_takes_twice_as_long() {
        let mut c = Clock::new(ms(0), ms(0), 1.0);
        c.set_speed(ms(100), 0.5, false);
        assert_eq!(c.position(ms(300)), ms(200));
        assert_eq!(c.due(ms(200)), Some(ms(300)));
    }

    #[test]
    fn it_slows_to_a_stop_and_then_nothing_is_due() {
        let mut c = Clock::new(ms(0), ms(0), 1.0);
        c.set_speed(ms(0), 0.0, true);
        let (mut now, mut last) = (ms(0), ms(0));
        while let Some(next) = c.step(now) {
            assert!(next > now);
            assert!(c.position(now) >= last, "never back");
            last = c.position(now);
            now = next;
        }
        assert!(c.stands_still());
        assert_eq!(c.due(ms(99_999)), None);
        assert!(now >= EASE && now < EASE + ms(40));
    }

    /// 30 pictures a second on a screen at 60 or 120: each lasts the same number of refreshes.
    #[test]
    fn every_picture_lasts_equally_long() {
        for hz in [60_u64, 120] {
            let mut beat = Beat::default();
            let period = Duration::from_nanos(1_000_000_000 / hz);
            beat.set_period(period);
            beat.heard(ms(1000));
            let sent: Vec<_> = (0..300_u32)
                // With the clock's own small errors.
                .map(|i| {
                    let wobble = Duration::from_micros(u64::from(i * 37 % 900));
                    beat.moment(ms(1001) + Duration::from_nanos(33_333_333) * i + wobble)
                })
                .collect();
            for pair in sent.windows(2) {
                let n = (pair[1] - pair[0]).as_secs_f64() / period.as_secs_f64();
                assert!((n - hz as f64 / 30.0).abs() < 0.01, "{hz}: {n}");
            }
        }
    }

    #[test]
    fn a_picture_fills_the_screen_and_is_cut_evenly() {
        assert_eq!(
            fill((1920, 1080), 1.0, (1920, 1080)),
            (0.0, 0.0, 1920.0, 1080.0)
        );
        // A screen of 16:10 cuts the sides.
        let (x, y, w, h) = fill((1920, 1080), 1.0, (1920, 1200));
        assert_eq!((y, h), (0.0, 1080.0));
        assert!((w - 1728.0).abs() < 1e-6 && (x - 96.0).abs() < 1e-6);
        // Upright, it cuts most of the width.
        let (_, _, w, h) = fill((1920, 1080), 1.0, (1080, 1920));
        assert!((w - 607.5).abs() < 1e-6 && (h - 1080.0).abs() < 1e-6);
    }

    #[test]
    fn a_rate_that_does_not_divide_still_never_drifts() {
        let mut beat = Beat::default();
        beat.set_period(Duration::from_nanos(16_666_667));
        beat.heard(ms(0));
        for i in 0..2400_u32 {
            let due = Duration::from_nanos(41_666_667) * i;
            let off = beat.moment(due).as_secs_f64() - due.as_secs_f64();
            assert!(off.abs() < 0.0110, "{i}: {off}");
        }
    }

    #[test]
    fn only_a_screen_slower_than_the_video_misses_pictures() {
        let mut beat = Beat::default();
        let rate = |hz: f64| Duration::from_secs_f64(1.0 / hz);
        assert_eq!(beat.pictures_between(rate(60.0)), 0);
        beat.set_period(rate(60.0));
        assert_eq!(beat.pictures_between(rate(24.0)), 0);
        assert_eq!(beat.pictures_between(rate(30.0)), 0);
        assert_eq!(beat.pictures_between(rate(119.0)), 1);
        beat.set_period(rate(50.0));
        assert_eq!(beat.pictures_between(rate(60.0)), 1);
    }
}
