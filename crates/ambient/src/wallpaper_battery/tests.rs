//! The order of a transition's steps, and one cut off midway, on a desktop
//! that only writes down what it is told. dev/video-wallpaper.sh is the same
//! on a real one.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;

use posture_model::store::Wallpaper;
use posture_model::wallpaper::VideoState;
use posture_system::video_wallpaper::Status;

use super::worker::{Desktop, Msg, Stop, ToCurtain, Want, Worker};
use super::{Target, wallpaper_curtain::Cmd};

#[derive(Default)]
struct Told {
    steps: RefCell<Vec<String>>,
    video: RefCell<Option<(VideoState, u64)>>,
    black: Cell<bool>,
}

impl Told {
    fn note(&self, step: impl Into<String>) {
        self.steps.borrow_mut().push(step.into());
    }
}

impl Desktop for Rc<Told> {
    fn video(&self, state: VideoState) -> Option<Status> {
        if self.video.borrow().is_some() {
            self.note(state.as_str());
        }
        let was = self.status();
        if let Some(v) = &mut *self.video.borrow_mut() {
            v.0 = state;
            v.1 += 1;
        }
        was
    }
    fn status(&self) -> Option<Status> {
        let (state, shown) = (*self.video.borrow())?;
        let state = state.as_str();
        let text =
            format!(r#"{{"state":"{state}","file":"/a.mp4","hardware":true,"shown":{shown}}}"#);
        Some(serde_json::from_str(&text).unwrap())
    }
    fn speed(&self, speed: f64) {
        self.note(format!("speed {speed}"));
    }
    fn black(&self) -> bool {
        self.black.get()
    }
    fn blackout(&self) {
        self.note("black background");
        self.black.set(true);
    }
    fn restore(&self, _: Option<&Wallpaper>, _: f64) {
        self.note("wallpaper back");
        self.black.set(false);
    }
}

struct Rig {
    told: Rc<Told>,
    tx: mpsc::Sender<Msg>,
    curtain: mpsc::Receiver<ToCurtain>,
    worker: Worker<Rc<Told>>,
}

/// `answers`: the curtain is up as soon as it is asked for.
fn rig(video: Option<VideoState>, black: bool, answers: bool) -> Rig {
    let told = Rc::new(Told {
        video: RefCell::new(video.map(|v| (v, 1))),
        black: Cell::new(black),
        ..Told::default()
    });
    let (tx, rx) = mpsc::channel();
    let (out, curtain) = mpsc::channel();
    let ack = tx.clone();
    let tell = Box::new(move |ToCurtain(cmd, n)| {
        out.send(ToCurtain(cmd, n)).unwrap();
        if answers {
            ack.send(Msg::Covered(n)).unwrap();
        }
    });
    let worker = Worker::new(told.clone(), rx, tell);
    Rig {
        told,
        tx,
        curtain,
        worker,
    }
}

fn want(target: Target) -> Want {
    Want {
        target,
        restore: None,
    }
}

impl Rig {
    fn go(&mut self, target: Target) -> Result<(), Stop> {
        self.worker.go(&want(target))
    }
    fn steps(&self) -> Vec<String> {
        self.told.steps.take()
    }
    fn curtain(&self) -> Vec<Cmd> {
        self.curtain.try_iter().map(|c| c.0).collect()
    }
}

#[test]
fn the_background_is_black_before_the_video_goes() {
    let mut r = rig(Some(VideoState::Play), false, true);
    assert_eq!(r.go(Target::Black), Ok(()));
    assert_eq!(r.steps(), ["black background", "hide"]);
    assert_eq!(r.curtain(), [Cmd::In, Cmd::Lift]);
    // Told again (a setting beside it changed): nothing to do.
    assert_eq!(r.go(Target::Black), Ok(()));
    assert!(r.steps().is_empty() && r.curtain().is_empty());
}

#[test]
fn back_from_black_the_picture_returns_under_the_curtain() {
    for (target, state) in [(Target::Play, "play"), (Target::Pause, "pause")] {
        let mut r = rig(Some(VideoState::Hide), true, true);
        assert_eq!(r.go(target), Ok(()));
        assert_eq!(r.steps(), ["wallpaper back", state]);
        assert_eq!(r.curtain(), [Cmd::Cover, Cmd::Out]);
    }
}

#[test]
fn a_still_goes_black_and_comes_back_without_a_curtain() {
    let mut r = rig(None, false, true);
    assert_eq!(r.go(Target::Black), Ok(()));
    assert_eq!(r.go(Target::Play), Ok(()));
    assert_eq!(r.steps(), ["black background", "wallpaper back"]);
    // The shell's mode goes back with this one.
    assert_eq!(r.curtain(), [Cmd::Out]);
}

#[test]
fn a_pause_is_the_players_own_business() {
    let mut r = rig(Some(VideoState::Play), false, true);
    assert_eq!(r.go(Target::Pause), Ok(()));
    assert_eq!(r.go(Target::Play), Ok(()));
    assert_eq!(r.steps(), ["pause", "play"]);
    assert_eq!(r.curtain(), [Cmd::Out, Cmd::Out]);
}

/// The background's owner sends black in the place of a wallpaper picked
/// meanwhile, so there is nothing to put right here.
#[test]
fn a_wallpaper_picked_while_black_changes_nothing_here() {
    let mut r = rig(Some(VideoState::Hide), true, true);
    let picked = Want {
        restore: Some(Wallpaper {
            path: "/w/b.png".into(),
            mode: Default::default(),
        }),
        ..want(Target::Black)
    };
    assert_eq!(r.worker.go(&picked), Ok(()));
    assert!(r.steps().is_empty() && r.curtain().is_empty());
}

/// Restarted in the middle of the fade to black: the background is black
/// already, and the video still covers it.
#[test]
fn a_restart_in_the_fade_takes_the_video_away() {
    let mut r = rig(Some(VideoState::Play), true, true);
    assert_eq!(r.go(Target::Black), Ok(()));
    assert_eq!(r.steps().last().unwrap(), "hide");
    assert_eq!(r.curtain(), [Cmd::In, Cmd::Lift]);
}

/// Unplugged and plugged in again while the curtain comes up: the video never
/// went, and nothing is put back.
#[test]
fn a_transition_cut_off_turns_around_where_it_is() {
    let mut r = rig(Some(VideoState::Play), false, false);
    r.tx.send(Msg::Speed(0.5)).unwrap();
    r.tx.send(Msg::Want(want(Target::Black))).unwrap();
    r.tx.send(Msg::Want(want(Target::Play))).unwrap();
    let turned = r.go(Target::Black);
    assert_eq!(turned, Err(Stop::Turn(want(Target::Play))));
    assert_eq!(r.go(Target::Play), Ok(()));
    // A new speed on the way is given at once.
    assert_eq!(r.steps(), ["speed 0.5", "play"]);
    assert_eq!(r.curtain(), [Cmd::In, Cmd::Out]);
}
