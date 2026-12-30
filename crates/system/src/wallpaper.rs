//! The wallpaper as something the panel can set and put back. The tab that
//! shows it is settings' Look pane; this is what the tab, `posture settings`
//! and the panel's startup share. The parsing and the environment file's
//! text are pure, in `posture_model::wallpaper`.
//!
//! sway owns the wallpaper: `output * bg <path> <mode>` from the config,
//! which posture does not write. A pick here is the same
//! command sent live over IPC, so it lands on every output at once and the
//! lock screen follows for free — the compositor draws the lock's backdrop
//! from the background layer (`layer_effects "session-lock"`). The
//! greeter is another sway with its own config and is not reached.
//!
//! The system default is not guessed and not stored: [`system_default`]
//! reads the config sway actually loaded and finds the `bg` line, which is
//! what Reset applies. [`start`] sends the pick when the panel starts, after
//! the config has run, and [`replay`] again after a `swaymsg reload`, which
//! runs the config's line again.
//!
//! While the battery saver wants the background black ([`go_black`],
//! [`leave_black`]), everything here sends black in the picture's place
//! ([`background`]).
//!
//! A still can stand for a video: a file beside it with the same name and a
//! video extension (`beach.jpg` and `beach.mp4`). Picking that still plays the
//! video over it (`crate::video_wallpaper`); picking any other stops it, so
//! the still shows. The still stays sway's `bg` either way: it is what the
//! lock screen falls back to. A video without a still gets one of its first
//! picture (`crate::video_still`).

use std::path::{Path, PathBuf};

use posture_model::store::{self, Wallpaper};
use posture_model::wallpaper::{VideoState, command, is_image, parse_bg};

use crate::video_wallpaper::{follow, is_newest, next_turn, will};

mod background;

use background::Background;

/// The folder whose pictures the Look pane offers. It need not exist; any
/// other picture is reachable with Browse.
pub fn candidates_dir() -> PathBuf {
    posture_base_core::paths::pictures_dir().join("wallpapers")
}

/// The images in the candidates directory, sorted by name.
pub fn candidates() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(candidates_dir()) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_image(p))
        .collect();
    paths.sort();
    paths
}

// ── Applying ────────────────────────────────────────────────────────────

/// Set `w`, or have it wait behind black. From the panel's main thread.
pub fn apply(w: &Wallpaper) {
    put(Some(w.clone()));
}

/// [`apply`] for a process with no main loop (`posture settings`): one
/// connection, one command, and sway's answer. `speed` is
/// `look.video_speed`, which a thread off the panel's main one cannot read
/// from the live settings.
pub fn apply_blocking(w: &Wallpaper, speed: f64) -> Result<(), String> {
    let cmd = command(w).ok_or("path not sendable")?;
    Background::here().send(Some(&cmd), || true, run)?;
    follow(video_for(&w.path), speed, next_turn());
    Ok(())
}

fn run(cmd: &str) -> Result<(), String> {
    posture_base_core::sway::ipc::run_command_blocking(cmd)
}

/// Send `pick`, or leave the config's own where there is none, and start the
/// video it stands for.
fn put(pick: Option<Wallpaper>) {
    let speed = video_speed();
    let turn = next_turn();
    posture_base_core::spawn::spawn_work(
        move || {
            let cmd = pick.as_ref().and_then(command);
            let sent = Background::here().send(cmd.as_deref(), || is_newest(turn), run);
            if let Err(e) = sent {
                log::warn!("wallpaper: {e}");
            }
            if let Some(w) = pick.or_else(system_default) {
                follow(video_for(&w.path), speed, turn);
            }
        },
        |()| (),
    );
}

/// Whether the background is to be black, whoever asked for it.
pub fn is_black() -> bool {
    Background::here().is_black()
}

/// The background to black, until [`leave_black`]. Whether it is. Blocking.
pub fn go_black() -> bool {
    let background = Background::here();
    let sent = background.turn(true, None, run);
    if let Err(e) = &sent {
        log::warn!("wallpaper: {e}");
        background.decide(false);
    }
    sent.is_ok()
}

/// The background no longer black: `pick` goes there, or the config's own.
/// Blocking.
pub fn leave_black(pick: Option<&Wallpaper>, speed: f64) {
    let wallpaper = pick.cloned().or_else(system_default);
    if wallpaper.is_none() {
        log::warn!("wallpaper: none to put back");
    }
    let cmd = wallpaper.as_ref().and_then(command);
    if let Err(e) = Background::here().turn(false, cmd.as_deref(), run) {
        log::warn!("wallpaper: {e}");
    }
    if let Some(w) = wallpaper {
        follow(video_for(&w.path), speed, next_turn());
    }
}

/// The video `still` stands for: a file beside it with the same name and a
/// video extension.
pub fn video_for(still: &Path) -> Option<PathBuf> {
    ["mp4", "webm", "mkv"]
        .iter()
        .map(|ext| still.with_extension(ext))
        .find(|p| p.is_file())
}

/// `look.video_speed` from the live settings: the panel's main thread only.
fn video_speed() -> f64 {
    store::with(|s| s.look().video_speed)
}

/// The wallpaper at panel startup, with `state` what is wanted of it from the
/// first moment. For [`VideoState::Hide`] the background is black and the
/// picture is never sent. A black from before that is no longer wanted stays
/// until [`leave_black`].
pub fn start(state: VideoState) {
    will(state);
    if state == VideoState::Hide {
        Background::here().decide(true);
    }
    replay();
}

/// Send the background again: the saved pick, or black.
pub fn replay() {
    log::info!("wallpaper: replaying the saved one");
    put(store::current().wallpaper);
}

/// What the config sway loaded says the wallpaper is: the `bg` under
/// `output *` (block form or one-liner), or failing that the first `bg` of
/// any output. `None` when the config sets none, or sway could not be asked.
///
/// Blocking (one IPC round trip); the pane calls it on a worker.
pub fn system_default() -> Option<Wallpaper> {
    match posture_base_core::sway::ipc::config_text() {
        Ok(text) => parse_bg(&text),
        Err(e) => {
            log::warn!("wallpaper: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A still with a same-named video beside it stands for the video; one
    /// without, or with only a differently named video, does not.
    #[test]
    fn a_still_stands_for_the_video_named_like_it() {
        let dir = std::env::temp_dir().join(format!("pstr-video-for-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let still = dir.join("beach.jpg");
        let other = dir.join("fields.jpg");
        for f in [
            &still,
            &other,
            &dir.join("beach.mp4"),
            &dir.join("waves.mp4"),
        ] {
            std::fs::write(f, b"").unwrap();
        }
        assert_eq!(video_for(&still), Some(dir.join("beach.mp4")));
        assert_eq!(video_for(&other), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
