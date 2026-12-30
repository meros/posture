//! The player of a video wallpaper: `posture-video` (`crates/video`), in a
//! user unit of its own.
//!
//! The unit is made by [`job`] and not shipped as a file: a restart of the
//! shell leaves the video playing, and a computer without the player has no
//! unit for it. What it plays, how fast and whether it moves is in its
//! environment file ([`VideoStart`]), so a player that systemd starts again
//! after a crash does what the one before it did. The file is there exactly
//! while a player is meant to run. A running player hears the same over its
//! socket: one word, answered with its state ([`say`]).

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use posture_base_core::sway::features;
use posture_model::wallpaper::{VideoStart, VideoState};
use serde::Deserialize;

use crate::systemd::{Transient, Unit, Verb, dry_session};

const UNIT: &str = "posture-wallpaper-video.service";

/// The program that plays it, beside this one.
const PLAYER: &str = "posture-video";

/// The layer-shell namespace of its surfaces (`crates/video/src/screens.rs`).
const NAMESPACE: &str = "posture-video";

/// The longest that a player gets to open its socket and answer: it starts
/// in about a tenth of a second.
const ANSWER: Duration = Duration::from_secs(3);

fn unit() -> Unit {
    Unit::user(UNIT)
}

/// The player, or `None` in a Posture that was built without it: then a
/// still that stands for a video is only a still.
pub fn player() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name(PLAYER);
    beside.is_file().then_some(beside)
}

/// The runtime directory's `posture`, or glib's answer without one (the
/// cache directory).
pub(crate) fn dir() -> PathBuf {
    posture_base_core::paths::runtime_dir()
        .or_else(posture_base_core::paths::cache_dir)
        .unwrap_or_else(glib::user_runtime_dir)
        .join("posture")
}

fn socket() -> PathBuf {
    dir().join("wallpaper-video.sock")
}

/// The environment file.
fn env() -> PathBuf {
    dir().join("wallpaper-video.env")
}

/// Where the video goes. Poise draws the still itself, and behind its lock
/// screen it shows the background layer and nothing above. In sway the still
/// is a program's, which may start again at any time and would then cover a
/// video on the background layer.
fn layer() -> &'static str {
    // Twice: a busy computer may miss the first answer, and the player keeps
    // its layer for as long as it runs.
    match features::known_or_ask().or_else(features::ask_now) {
        Some(f) if f.listed() => "background",
        _ => "bottom",
    }
}

/// Before a lock: tell the compositor that the video is the wallpaper, so that
/// it plays on behind the lock screen. SwayFX can have this command
/// (`lock_wallpaper`) and forgets it when its config is read again. Without
/// it, and in Poise which needs none, nothing happens. Blocking, for one
/// question to the compositor, and only while there is a video.
pub fn show_behind_lock() {
    if dry_session() || !env().exists() {
        return;
    }
    let told = posture_base_core::sway::ipc::connect()
        .and_then(|mut c| c.run_command(format!("lock_wallpaper {NAMESPACE}")));
    match told {
        Ok(answers) if answers.iter().all(Result::is_ok) => {}
        Ok(_) => log::debug!("wallpaper: the compositor has no lock_wallpaper"),
        Err(e) => log::info!("wallpaper: {e}"),
    }
}

/// The unit that plays the video `env` names, with `player`.
///
/// What a video file could do through a fault in a decoder is held here and
/// by the player itself, which gives up the person's files
/// (`crates/video/src/sandbox.rs`): no network, no program with more rights,
/// and no more memory than an 8K video takes. These are the limits that a
/// user's systemd can set everywhere; those with a namespace of their own
/// fail to start where a distribution forbids them to users.
fn job(player: &Path, layer: &str, env: &Path, socket: &Path) -> Transient {
    let job = Transient::new(
        UNIT,
        [
            &player.to_string_lossy(),
            "--socket",
            &socket.to_string_lossy(),
            "--speed",
            "${SPEED}",
            "--state",
            "${STATE}",
            "--layer",
            layer,
            "--",
            "${VIDEO}",
        ],
    )
    .description("Posture video wallpaper")
    // Not `--setenv`: a player that systemd starts again after a crash has to
    // see what was told since.
    .property(format!("EnvironmentFile={}", env.display()))
    .env_from_session(&[
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "LIBVA_DRIVER_NAME",
        "LIBVA_DRIVERS_PATH",
    ]);
    [
        "PartOf=graphical-session.target",
        "After=graphical-session.target",
        "Restart=on-failure",
        "RestartSec=2",
        "StartLimitIntervalSec=60",
        "StartLimitBurst=5",
        "TimeoutStopSec=3",
        "NoNewPrivileges=yes",
        "RestrictAddressFamilies=AF_UNIX",
        "RestrictNamespaces=yes",
        "RestrictRealtime=yes",
        "RestrictSUIDSGID=yes",
        "LockPersonality=yes",
        "SystemCallArchitectures=native",
        "SystemCallFilter=@system-service",
        "SystemCallErrorNumber=EPERM",
        "MemoryMax=2G",
        "MemorySwapMax=0",
        "TasksMax=128",
        "LimitCORE=0",
    ]
    .into_iter()
    .fold(job, Transient::property)
}

/// What the player says of itself.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Status {
    state: String,
    file: PathBuf,
    /// Its name for how the video is packed, once it has seen a picture.
    pub codec: Option<String>,
    /// The graphics card decodes it, and not the processor.
    pub hardware: bool,
    /// Pictures put on a screen since it started.
    pub shown: u64,
}

impl Status {
    pub fn is(&self, state: VideoState) -> bool {
        self.state == state.as_str()
    }
}

/// Tell the player `word` and read its state. `None` when none is meant to
/// run, or it does not answer. Blocking, for [`ANSWER`] at most: the unit may
/// just have been started.
fn say(word: &str) -> Option<Status> {
    let give_up = Instant::now() + ANSWER;
    let mut talked = talk(word);
    while env().exists() {
        match talked {
            Ok(status) => return Some(status),
            Err(e) if Instant::now() >= give_up => {
                log::warn!("wallpaper: the player does not answer {word:?}: {e}");
                return None;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
        talked = talk(word);
    }
    None
}

fn talk(word: &str) -> io::Result<Status> {
    let mut stream = UnixStream::connect(socket())?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(word.as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    serde_json::from_str(&answer).map_err(io::Error::other)
}

/// The player's state, asked once.
pub fn status() -> Option<Status> {
    env().exists().then(talk_status).flatten()
}

fn talk_status() -> Option<Status> {
    talk("status").ok()
}

/// The player's state once it plays `video`, for a page that says so. `None`
/// when it does not within [`ANSWER`]. Blocking: the player may have just been
/// asked for.
pub fn playing(video: &Path) -> Option<Status> {
    let give_up = Instant::now() + ANSWER;
    loop {
        if let Some(s) = status().filter(|s| s.file == video && s.codec.is_some()) {
            return Some(s);
        }
        if Instant::now() >= give_up {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What the video was last told to do by this process: it is so for a player
/// that starts later too. `None` in one that told nothing, which leaves it as
/// the file has it.
static STATE: Mutex<Option<VideoState>> = Mutex::new(None);

/// One change of the file or the unit at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn held<T>(lock: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// Change the file if there is one: a player is meant to run.
fn change_file(change: impl FnOnce(&mut VideoStart)) {
    let _held = held(&ONE_AT_A_TIME);
    let text = std::fs::read_to_string(env()).unwrap_or_default();
    if let Some(mut start) = VideoStart::read(&text) {
        change(&mut start);
        write(&start, &text);
    }
}

/// Whether the file says `start` now; `old` is what it says before.
fn write(start: &VideoStart, old: &str) -> bool {
    let text = start.text();
    if text == old {
        return true;
    }
    let done = std::fs::create_dir_all(dir()).and_then(|()| std::fs::write(env(), text));
    if let Err(e) = &done {
        log::warn!("wallpaper: {}: {e}", env().display());
    }
    done.is_ok()
}

/// What a video that starts from now on does, until [`set_state`]. One that
/// runs is not told: how it gets there is for whoever eases it.
pub(crate) fn will(state: VideoState) {
    *held(&STATE) = Some(state);
}

/// Make the video play, stop or go, now and whenever its player starts again.
/// Its state when it has heard; `None` when there is no video. Blocking.
pub fn set_state(state: VideoState) -> Option<Status> {
    if dry_session() {
        return None;
    }
    *held(&STATE) = Some(state);
    change_file(|start| start.state = state);
    say(state.as_str())
}

/// Play at `speed` times the video's own, as [`set_state`]. Never a restart.
/// Blocking.
pub fn set_speed(speed: f64) {
    if dry_session() {
        return;
    }
    change_file(|start| start.speed = speed);
    say(&format!("speed {speed}"));
}

/// Counts the wallpapers applied, so that of two in quick succession the
/// second wins whichever worker thread gets there first.
static TURN: AtomicU64 = AtomicU64::new(0);

pub fn next_turn() -> u64 {
    TURN.fetch_add(1, Ordering::Relaxed) + 1
}

/// Whether no wallpaper was applied after the one of `turn`.
pub(crate) fn is_newest(turn: u64) -> bool {
    turn == TURN.load(Ordering::Relaxed)
}

/// Play `video`, or stop the one playing. One already playing the same file
/// is left alone, so replaying a pick (panel start, `settings apply` on
/// reload, the battery saver putting the wallpaper back) does not restart it.
/// Blocking: small file operations and a few `systemctl` calls.
///
/// Nothing at all in a test run: the environment file lives in the person's
/// own runtime directory, and the unit is their desktop's.
pub fn follow(video: Option<PathBuf>, speed: f64, turn: u64) {
    if dry_session() {
        log::info!("wallpaper: video {video:?} (dry run)");
        return;
    }
    let state = *held(&STATE);
    let _held = held(&ONE_AT_A_TIME);
    if !is_newest(turn) {
        return;
    }
    let active = match unit().show(&["ActiveState"]) {
        Ok(p) => p.get("ActiveState").to_string(),
        Err(e) => {
            log::warn!("wallpaper: {e}");
            return;
        }
    };
    // `activating` is a player between a crash and its next start.
    let plays = matches!(active.as_str(), "active" | "activating");
    let there = active != "inactive";
    let text = std::fs::read_to_string(env()).unwrap_or_default();
    let old = VideoStart::read(&text);
    let player = player();
    if video.is_some() && player.is_none() {
        log::info!("wallpaper: this Posture has no {PLAYER}, so the video does not play");
    }
    let (Some(video), Some(player)) = (video, player) else {
        stop(there);
        return;
    };
    let same = old.as_ref().is_some_and(|o| o.video == video);
    let start = VideoStart {
        video,
        speed,
        state: state.or(old.map(|o| o.state)).unwrap_or_else(|| {
            // `posture settings` with the first video while it is black.
            if crate::wallpaper::is_black() {
                VideoState::Hide
            } else {
                VideoState::Play
            }
        }),
    };
    if plays && same {
        write(&start, &text);
        return;
    }
    stop(there);
    if write(&start, "")
        && let Err(e) = job(&player, layer(), &env(), &socket()).start()
    {
        log::warn!("wallpaper: {e}");
    }
}

/// Stop the unit if it is there, and wait until it has: the next one takes its
/// name. Thawed first: the player before this one was frozen on battery, and
/// systemd refuses to stop a frozen unit.
fn stop(there: bool) {
    let _ = std::fs::remove_file(env());
    if !there {
        return;
    }
    let _ = unit().run(Verb::Thaw);
    if let Err(e) = unit().run(Verb::Stop) {
        log::warn!("wallpaper: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// systemd puts in what the environment file says, a video with a space
    /// in its name as one word; and the player is kept from the network.
    #[test]
    fn the_unit_plays_what_the_environment_file_names() {
        let args = job(
            Path::new("/usr/bin/posture-video"),
            "bottom",
            Path::new("/run/user/1/posture/wallpaper-video.env"),
            Path::new("/run/user/1/posture/wallpaper-video.sock"),
        )
        .args();
        for wanted in [
            "--unit=posture-wallpaper-video.service",
            "--property=EnvironmentFile=/run/user/1/posture/wallpaper-video.env",
            "--property=RestrictAddressFamilies=AF_UNIX",
        ] {
            assert!(args.contains(&wanted.to_string()), "{wanted}");
        }
        let argv = args.iter().position(|a| a == "--").unwrap() + 1;
        assert_eq!(
            args[argv..].join(" "),
            "/usr/bin/posture-video --socket /run/user/1/posture/wallpaper-video.sock \
             --speed ${SPEED} --state ${STATE} --layer bottom -- ${VIDEO}"
        );
    }

    /// The program is not a part of this one, so nothing else would notice.
    #[test]
    fn the_player_is_known_by_its_own_name() {
        let player = include_str!("../../video/src/screens.rs");
        assert!(player.contains(&format!("const NAMESPACE: &str = {NAMESPACE:?};")));
    }

    #[test]
    fn the_players_answer_is_read() {
        let answer = r#"{"state":"pause","file":"/a","hardware":true,"shown":7,"codec":"hevc"}"#;
        let status: Status = serde_json::from_str(answer).unwrap();
        assert!(status.is(VideoState::Pause) && !status.is(VideoState::Play));
        assert!(status.hardware);
    }
}
