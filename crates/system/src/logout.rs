//! The end of the session, as a service sees it: its compositor is gone.
//!
//! Sway starts `graphical-session.target` through a target of its own, and
//! stops only that one at a logout. Any unit with `Requisite=` on
//! `graphical-session.target` (xdg-desktop-portal) then keeps it up, and the
//! services of the old session with it. They lose their compositor, which
//! looks like a crash, and the next login finds services of the login before.
//! A compositor that dies stops nothing at all.
//!
//! So a service of ours whose compositor is gone ends the target, as Poise's
//! session does, and then itself. It ends cleanly **only** when systemd took
//! that stop, since a clean end is not started again: without the idle manager
//! nobody locks the screen. In any other case the caller goes on and fails,
//! and systemd starts it anew.

use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::systemd::{self, Unit, Verb};

const SESSION: &str = "graphical-session.target";

/// How long a compositor may take from closing its connections to closing its
/// sockets. One that still answers after this lives, and has thrown us out.
const PATIENCE: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(50);

/// Call when the connection to the compositor is lost. Ends the session and
/// this process if the compositor is gone, and returns if it is not, or if
/// that cannot be done. Only in the main process of a systemd service: any
/// other (a terminal, a test run) returns at once. Blocks.
pub fn exit_with_compositor() {
    if !is_service() || systemd::dry_session() {
        return;
    }
    let Some(display) = wayland_socket() else {
        return;
    };
    let until = Instant::now() + PATIENCE;
    // The manager's compositor and not our own: a new login has put its own
    // there before it starts the target, and that session is not ours to end.
    while answers(&display) || manager_compositor().is_some_and(|s| answers(&s)) {
        if Instant::now() >= until {
            log::warn!("logout: the connection is lost, but there is a compositor");
            return;
        }
        std::thread::sleep(STEP);
    }
    match Unit::user(SESSION).queue(Verb::Stop) {
        Ok(()) => {
            log::info!("logout: the compositor is gone, and the session ends");
            // SAFETY: no preconditions. Not `exit`, whose handlers would talk
            // to the display that is gone.
            unsafe { libc::_exit(0) }
        }
        Err(e) => log::error!("logout: {e}"),
    }
}

/// GTK ends the process by itself when the connection is lost: it says so in
/// its log and calls `_exit(1)`. This listens to that log, and so comes before.
/// Once in a process, before GTK starts.
pub fn follow_gtk() {
    glib::log_set_writer_func(|level, fields| {
        let written = glib::log_writer_default(level, fields);
        let field = |key| {
            fields
                .iter()
                .find(|f| f.key() == key)
                .and_then(|f| f.value_str())
        };
        if field("GLIB_DOMAIN") == Some("Gdk") && field("MESSAGE").is_some_and(is_lost) {
            exit_with_compositor();
        }
        written
    });
}

/// What gdk/wayland/gdkeventsource.c says before it ends the process. It does
/// not translate these. nix/autostart-test.nix fails when they change.
fn is_lost(message: &str) -> bool {
    [
        "Lost connection to Wayland compositor",
        "Error flushing display",
        "Error reading events from display",
        "dispatching to Wayland display",
    ]
    .iter()
    .any(|said| message.contains(said))
}

/// systemd started this very process, not one above it.
fn is_service() -> bool {
    std::env::var("SYSTEMD_EXEC_PID").is_ok_and(|pid| pid == std::process::id().to_string())
}

fn wayland_socket() -> Option<PathBuf> {
    let name = std::env::var_os("WAYLAND_DISPLAY").filter(|n| !n.is_empty())?;
    // An absolute name replaces the folder.
    Some(posture_base_core::paths::runtime_dir()?.join(name))
}

/// The IPC socket of the compositor that the user's manager knows.
fn manager_compositor() -> Option<PathBuf> {
    systemd::user_environment()
        .inspect_err(|e| log::warn!("logout: {e}"))
        .ok()
        .map(|env| PathBuf::from(env.get("SWAYSOCK")))
        .filter(|path| !path.as_os_str().is_empty())
}

/// Whether somebody listens. A socket that a dead compositor left refuses,
/// and any other failure says nothing, so it counts as an answer.
fn answers(socket: &Path) -> bool {
    match UnixStream::connect(socket) {
        Ok(_) => true,
        Err(e) => !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_answers_until_its_owner_is_gone() {
        let path = std::env::temp_dir().join(format!("posture-logout-{}", std::process::id()));
        assert!(!answers(&path));
        let owner = std::os::unix::net::UnixListener::bind(&path).unwrap();
        assert!(answers(&path));
        // Killed, it leaves the file.
        drop(owner);
        assert!(path.exists());
        // A process another test starts holds a copy of the listener until it
        // runs its own program, and until then the socket still answers.
        let until = Instant::now() + Duration::from_secs(30);
        while answers(&path) {
            assert!(Instant::now() < until, "a socket without an owner answers");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn gtks_last_words_are_told_from_its_others() {
        assert!(is_lost("Lost connection to Wayland compositor."));
        assert!(is_lost("Error flushing display: Broken pipe"));
        assert!(is_lost(
            "Error 32 (Broken pipe) dispatching to Wayland display."
        ));
        assert!(!is_lost("Vulkan: no device for this display"));
    }

    /// Returning is what keeps `Restart=on-failure` at work.
    #[test]
    fn a_process_that_is_no_service_goes_on() {
        assert!(!is_service());
        exit_with_compositor();
    }
}
