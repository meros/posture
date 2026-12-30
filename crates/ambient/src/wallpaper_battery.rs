//! The wallpaper while the battery saver saves (`battery_saver.wallpaper`,
//! `crate::saver`): keep it as it is, slow a video to a stop, or fade to
//! black. Every change is eased, both ways.
//!
//! - **pause**: the player of the video slows it to a stop, and brings it
//!   back up to speed (`crates/video/src/pace.rs`). Stopped it does not wake
//!   at all, and after some seconds its decoder goes too.
//! - **black**: a black curtain fades in over the video
//!   (`crate::wallpaper_curtain`, a layer surface eased on GTK's frame clock)
//!   over [`FADE_SPAN`], with the video playing on under it. Once the curtain
//!   is up, sway's background is set to solid black, the video is taken off
//!   the screens, and the curtain lifts off a picture that is black under it.
//!   The theme hears of it in the same moment the curtain starts
//!   (`theme::set_blackout`): text on the bare wallpaper is then on black, and
//!   a dark mode the saver holds stays until the picture is back. Back on
//!   mains the order reverses: the curtain goes up opaque over the black, the
//!   wallpaper pick goes back, the video comes back under it, and once a
//!   picture of it is on a screen the curtain fades away, the mode let go in
//!   the same moment.
//!
//! What the video should be doing is also in the file its player starts with
//! (`posture_system::video_wallpaper`), so a player that starts again after a
//! crash does it from its first picture, and nothing here has to look.
//!
//! The background itself, the wallpaper or black, has one owner,
//! `posture_system::wallpaper`: this decides when it is black, and the owner
//! sends black in the place of any picture until this says otherwise. It
//! hears of it before it sends anything at the start of the shell ([`follow`]).
//!
//! A transition cut off by the opposite one turns around where it is: the
//! curtain from its current opacity, the video from its current speed.
//!
//! The player's socket is spoken to from a worker thread. The GTK thread
//! sends it the wanted state and tells it when the curtain is up; the worker
//! sends the curtain what to do. No player is the normal state with a still
//! wallpaper; `black` then still turns the background black.
//!
//! The same worker gives the player `look.video_speed`, the Look pane's
//! multiplier, on a machine with a battery or without one.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use posture_model::store::SaverWallpaper;
use posture_model::wallpaper::VideoState;
use posture_system::wallpaper;

use crate::{saver, wallpaper_curtain, wallpaper_curtain::Curtain};

#[cfg(test)]
mod tests;
mod worker;

use worker::{Msg, ToCurtain, Want, worker};

/// The curtain's fade to black and back, the whole way.
const FADE_SPAN: Duration = Duration::from_millis(1500);

/// What the wallpaper should be doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Play,
    Pause,
    Black,
}

/// What `saver::wallpaper` asks for.
fn wanted(wallpaper: SaverWallpaper) -> Target {
    match wallpaper {
        SaverWallpaper::Keep => Target::Play,
        SaverWallpaper::Pause => Target::Pause,
        SaverWallpaper::Black => Target::Black,
    }
}

thread_local! {
    /// The target `POSTURE_WALLPAPER_SCRIPT` has put in place of the
    /// battery's, while it runs.
    static SCRIPTED: Cell<Option<Target>> = const { Cell::new(None) };
}

/// `POSTURE_WALLPAPER_SCRIPT="black:6,play:6"`: a test hook for the
/// nested-sway check, which has no battery to unplug. Each target in turn
/// stands in for the battery's for that many seconds, through the same path
/// a real unplug takes; the last one stays.
fn script() -> Option<Vec<(Target, f64)>> {
    let raw = std::env::var("POSTURE_WALLPAPER_SCRIPT").ok()?;
    let steps: Option<Vec<_>> = raw
        .split(',')
        .map(|item| {
            let (name, secs) = item.trim().split_once(':')?;
            let target = match name {
                "play" => Target::Play,
                "pause" => Target::Pause,
                "black" => Target::Black,
                _ => return None,
            };
            Some((target, secs.parse::<f64>().ok()?))
        })
        .collect();
    if steps.is_none() {
        log::warn!("wallpaper-battery: POSTURE_WALLPAPER_SCRIPT={raw:?} is not target:seconds,…");
    }
    steps
}

/// What is wanted now, by the script or by the battery saver.
fn target() -> Target {
    SCRIPTED
        .with(Cell::get)
        .unwrap_or_else(|| wanted(saver::wallpaper()))
}

/// Put the wallpaper on the compositor and start following, from the panel
/// process, after `saver::follow`. On a machine without a battery, where no
/// target but playing can ever be wanted, only the speed is followed.
pub fn follow(app: &gtk4::Application) {
    let script = script();
    // From the first moment, as the battery's is at a real start.
    if let Some((first, _)) = script.as_ref().and_then(|s| s.first()) {
        SCRIPTED.with(|s| s.set(Some(*first)));
    }
    // Black from before counts without a battery too: it has to go.
    let saver_matters = saver::available() || script.is_some() || wallpaper::is_black();
    // Before the worker looks at the background.
    wallpaper::start(match target() {
        Target::Play => VideoState::Play,
        Target::Pause => VideoState::Pause,
        Target::Black => VideoState::Hide,
    });
    let (tx, rx) = mpsc::channel::<Msg>();
    let (to_gtk, from_worker) = async_channel::unbounded::<ToCurtain>();
    let tell: Box<dyn Fn(ToCurtain) + Send> = Box::new(move |c| {
        let _ = to_gtk.send_blocking(c);
    });
    let spawned = std::thread::Builder::new()
        .name("wallpaper-battery".into())
        .spawn(move || worker(rx, tell));
    if let Err(e) = spawned {
        log::warn!("wallpaper-battery: failed to spawn thread: {e}");
        return;
    }
    follow_speed(tx.clone());
    if !saver_matters {
        return;
    }

    let curtain = Curtain::new(app, FADE_SPAN.as_secs_f64() * 1000.0);
    // Black is wanted, as the GTK thread last saw it: a curtain told to go
    // by a transition this one has overtaken must not lighten the shell.
    let black_wanted = Rc::new(Cell::new(false));
    {
        let tx = tx.clone();
        let black_wanted = black_wanted.clone();
        glib::spawn_future_local(async move {
            while let Ok(ToCurtain(cmd, n)) = from_worker.recv().await {
                if cmd == wallpaper_curtain::Cmd::Out && !black_wanted.get() {
                    // The picture comes back as the curtain starts going:
                    // the mode goes with it.
                    posture_ui::theme::set_blackout(false);
                }
                let tx = tx.clone();
                curtain.apply(cmd, move || {
                    let _ = tx.send(Msg::Covered(n));
                });
            }
        });
    }

    let apply = Rc::new(move || {
        let restore = posture_model::store::with(|s| s.wallpaper.clone());
        let target = target();
        let want = Want { target, restore };
        let black = want.target == Target::Black;
        black_wanted.set(black);
        // The shell darkens as the curtain starts, through the theme's own
        // cross-fade. It lightens when the worker lets the curtain go.
        if black {
            posture_ui::theme::set_blackout(true);
        }
        let _ = tx.send(Msg::Want(want));
    });
    if let Some(steps) = script {
        let mut at = Duration::ZERO;
        for (target, secs) in steps {
            let apply = apply.clone();
            glib::timeout_add_local_once(at, move || {
                log::info!("wallpaper-battery: script: {target:?}");
                SCRIPTED.with(|s| s.set(Some(target)));
                apply();
            });
            at += Duration::from_secs_f64(secs);
        }
    }
    apply();
    {
        let apply = apply.clone();
        saver::observe_forever(move || apply());
    }
    posture_model::store::observe_forever(move || apply());
}

/// Tell the worker `look.video_speed` now and whenever it changes.
fn follow_speed(tx: mpsc::Sender<Msg>) {
    let last: Rc<Cell<Option<f64>>> = Rc::default();
    let send = move || {
        let speed = posture_model::store::with(|s| s.look().video_speed);
        if last.get() != Some(speed) {
            last.set(Some(speed));
            let _ = tx.send(Msg::Speed(speed));
        }
    };
    send();
    posture_model::store::observe_forever(send);
}
