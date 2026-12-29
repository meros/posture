//! The thread that takes the wallpaper from one state to another, and turns
//! around when another one is wanted midway.

use std::cell::Cell;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use posture_model::store::Wallpaper;
use posture_model::wallpaper::VideoState;
use posture_system::video_wallpaper::{Status, set_speed, set_state, status};

use crate::wallpaper_curtain::Cmd as Curtain;

use super::Target;
use super::background::{black_marker, blackout, restore};

/// How long the compositor gets to put the black background on the screen
/// before the curtain over it goes. It may fade from the picture to the
/// black, and nothing says when it has.
const BLACK: Duration = Duration::from_millis(1500);

/// The longest wait for a picture of the video, before the curtain goes
/// regardless. It takes about a tenth of a second, and longer just after a
/// resume from suspend.
const PICTURE: Duration = Duration::from_secs(5);

/// Between two looks at whether there is one.
const POLL: Duration = Duration::from_millis(20);

/// From the player having handed a picture over to it being on the screen,
/// which the curtain starts uncovering slowly anyway.
const SHOWN: Duration = Duration::from_millis(50);

/// The longest wait for the curtain to say it is opaque. The curtain lands
/// on its own 250 ms after its span even with no frame clock ticking; this
/// is for a GTK thread that never answers at all.
const COVER_WAIT: Duration = Duration::from_secs(10);

/// What the GTK thread sends: the state wanted, and the wallpaper to put
/// back when the background leaves black (the pick, or `None` for the
/// config's own).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Want {
    pub(super) target: Target,
    pub(super) restore: Option<Wallpaper>,
}

/// Into the worker.
#[derive(Debug)]
pub(super) enum Msg {
    Want(Want),
    /// The curtain asked for under this number is opaque on screen.
    Covered(u64),
    /// `look.video_speed`, at startup and whenever it changes.
    Speed(f64),
}

/// Out of the worker, to the curtain on the GTK thread; the number is the
/// one to answer [`Msg::Covered`] with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ToCurtain(pub(super) Curtain, pub(super) u64);

/// Why a transition stops before its end.
#[derive(Debug, PartialEq)]
pub(super) enum Stop {
    /// Something else is wanted: turn around to it.
    Turn(Want),
    /// The GTK side is gone.
    Gone,
}

/// The desktop as a transition sees it, so that the order of its steps is
/// tested without one.
pub(super) trait Desktop {
    /// Tell the video, if there is one. Its state when it has heard.
    fn video(&self, state: VideoState) -> Option<Status>;
    fn status(&self) -> Option<Status>;
    fn speed(&self, speed: f64);
    /// The background to black; whether it is.
    fn blackout(&self) -> bool;
    fn restore(&self, pick: Option<&Wallpaper>, speed: f64);
}

struct Session;

impl Desktop for Session {
    fn video(&self, state: VideoState) -> Option<Status> {
        set_state(state)
    }
    fn status(&self) -> Option<Status> {
        status()
    }
    fn speed(&self, speed: f64) {
        set_speed(speed);
    }
    fn blackout(&self) -> bool {
        blackout()
    }
    fn restore(&self, pick: Option<&Wallpaper>, speed: f64) {
        restore(pick, speed);
    }
}

pub(super) struct Worker<D> {
    pub(super) desktop: D,
    pub(super) rx: Receiver<Msg>,
    pub(super) curtain: Box<dyn Fn(ToCurtain) + Send>,
    /// Sway's background is the compositor's, and sway cannot be asked what
    /// it shows: whether this service made it black is kept here and in
    /// [`black_marker`]. The file is what a panel restarted while black (an
    /// update restarts it) starts from; without it the new process never put
    /// the wallpaper back.
    pub(super) bg_black: bool,
    /// The curtain was last told to come up (in or cover), not to go.
    pub(super) up: bool,
    /// The number of the last curtain asked for.
    pub(super) seq: u64,
    /// The number of the last curtain that said it is up.
    pub(super) covered: Cell<u64>,
    /// `look.video_speed` as last told.
    pub(super) speed: Cell<f64>,
    /// What the last transition was to.
    pub(super) last: Option<Want>,
}

impl<D: Desktop> Worker<D> {
    pub(super) fn new(
        desktop: D,
        rx: Receiver<Msg>,
        curtain: Box<dyn Fn(ToCurtain) + Send>,
        bg_black: bool,
    ) -> Worker<D> {
        Worker {
            desktop,
            rx,
            curtain,
            bg_black,
            up: false,
            seq: 0,
            covered: Cell::new(0),
            speed: Cell::new(1.0),
            last: None,
        }
    }

    /// Take in a message; a want is returned.
    fn note(&self, msg: Msg) -> Option<Want> {
        match msg {
            Msg::Want(want) => return Some(want),
            Msg::Covered(n) => self.covered.set(self.covered.get().max(n)),
            Msg::Speed(speed) => {
                self.speed.set(speed);
                self.desktop.speed(speed);
            }
        }
        None
    }

    fn tell(&mut self, cmd: Curtain) -> u64 {
        self.seq += 1;
        self.up = matches!(cmd, Curtain::In | Curtain::Cover);
        (self.curtain)(ToCurtain(cmd, self.seq));
        self.seq
    }

    /// Wait until `done`, or for `time` at most. `Ok(false)` when the time
    /// ran out. What is wanted meanwhile and is not what `want` is ends it.
    fn wait(&self, want: &Want, time: Duration, done: impl Fn() -> bool) -> Result<bool, Stop> {
        let until = Instant::now() + time;
        while !done() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            match self.rx.recv_timeout(left) {
                Ok(msg) => {
                    if let Some(next) = self.note(msg)
                        && next != *want
                    {
                        return Err(Stop::Turn(next));
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Ok(done()),
                Err(RecvTimeoutError::Disconnected) => return Err(Stop::Gone),
            }
        }
        Ok(true)
    }

    fn sleep(&self, want: &Want, time: Duration) -> Result<(), Stop> {
        self.wait(want, time, || false).map(|_| ())
    }

    /// The curtain up, and wait until it is.
    fn cover(&mut self, want: &Want, cmd: Curtain) -> Result<(), Stop> {
        let n = self.tell(cmd);
        if !self.wait(want, COVER_WAIT, || self.covered.get() >= n)? {
            log::warn!("wallpaper-battery: the curtain did not answer; carrying on");
        }
        Ok(())
    }

    /// Wait until the video has put a picture on a screen after the `before`
    /// that it had put there.
    fn await_picture(&self, want: &Want, before: u64) -> Result<(), Stop> {
        let give_up = Instant::now() + PICTURE;
        while self.desktop.status().is_some_and(|s| s.shown <= before) {
            if Instant::now() >= give_up {
                log::warn!("wallpaper-battery: no picture of the video; carrying on");
                break;
            }
            self.sleep(want, POLL)?;
        }
        self.sleep(want, SHOWN)
    }

    pub(super) fn go(&mut self, want: &Want) -> Result<(), Stop> {
        // A wallpaper picked while it is black has just been put there.
        let picked = (self.last.as_ref()).is_some_and(|l| l.restore != want.restore);
        self.last = Some(want.clone());
        if want.target == Target::Black {
            self.go_black(want, picked)
        } else {
            self.come_back(want)
        }
    }

    fn go_black(&mut self, want: &Want, picked: bool) -> Result<(), Stop> {
        let video = self.desktop.status();
        let covers = video.is_some_and(|s| !s.is(VideoState::Hide));
        if self.bg_black && !picked && !covers {
            if self.up {
                self.tell(Curtain::Lift);
            }
            return Ok(());
        }
        log::info!("wallpaper-battery: to black");
        if covers {
            self.cover(want, Curtain::In)?;
        }
        self.bg_black = self.desktop.blackout();
        if covers {
            // The black first: what is behind the video shows when it goes.
            self.sleep(want, BLACK)?;
        }
        self.desktop.video(VideoState::Hide);
        if self.up {
            self.sleep(want, SHOWN)?;
            self.tell(Curtain::Lift);
        }
        Ok(())
    }

    fn come_back(&mut self, want: &Want) -> Result<(), Stop> {
        let state = match want.target {
            Target::Pause => VideoState::Pause,
            _ => VideoState::Play,
        };
        let video = self.desktop.status();
        let hidden = video.as_ref().is_some_and(|s| s.is(VideoState::Hide));
        if self.bg_black || hidden {
            log::info!("wallpaper-battery: back from black, to {:?}", want.target);
            if video.is_some() {
                self.cover(want, Curtain::Cover)?;
            }
            self.desktop
                .restore(want.restore.as_ref(), self.speed.get());
            self.bg_black = false;
            // Behind the curtain a player may have started anew.
            if let Some(now) = self.desktop.video(state) {
                let before = if hidden { now.shown } else { 0 };
                self.await_picture(want, before)?;
            }
        } else {
            self.desktop.video(state);
        }
        // Whether a curtain is up or not: the GTK thread let the shell go
        // dark when black was wanted, and this is the moment it comes back.
        self.tell(Curtain::Out);
        Ok(())
    }
}

/// The worker: wanted states in, transitions out, one at a time and the
/// newest first; and a new speed whenever it comes.
pub(super) fn worker(rx: Receiver<Msg>, curtain: Box<dyn Fn(ToCurtain) + Send>) {
    let mut w = Worker::new(Session, rx, curtain, black_marker().exists());
    let mut pending: Option<Want> = None;
    loop {
        while let Ok(msg) = w.rx.try_recv() {
            pending = w.note(msg).or(pending);
        }
        if let Some(want) = pending.take() {
            match w.go(&want) {
                Ok(()) => {}
                Err(Stop::Turn(next)) => {
                    pending = Some(next);
                    continue;
                }
                Err(Stop::Gone) => return,
            }
        }
        match w.rx.recv() {
            Ok(msg) => pending = w.note(msg),
            Err(_) => return,
        }
    }
}
