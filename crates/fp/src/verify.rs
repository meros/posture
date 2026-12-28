//! `posture fp-verify <user>` — one fingerprint verification, for the
//! PAM module behind the sudo card (docs/protocols/SUDO_CARD.md).
//!
//! The `sudo` and `polkit-1` PAM stacks no longer contain pam_fprintd. It
//! blocks: while it waits on the reader the stack has not reached the password
//! prompt, so on a laptop with a finger on the sensor and a password already
//! half-typed exactly one of the two can be making progress. That module
//! runs face, finger and password as three racing
//! channels instead, and this is the finger one — a child process it starts
//! and kills, rather than a module that owns the stack while it waits.
//!
//! Contract, which the PAM module depends on:
//!
//!   * exit 0 — the named user's finger matched, and nothing else happened.
//!   * any other exit — no usable reader for this attempt. The PAM module closes
//!     the channel and stops offering a finger in its prompt.
//!   * it never exits by itself on a no-match. The first touch on this
//!     machine's Synaptics sensor reports verify-no-match often enough that
//!     giving up on one would be giving up on the feature, so the loop runs
//!     until it matches or until the PAM module kills it.
//!   * one byte, `R`, may go up the pipe the PAM module names in `POSTURE_FP_FD`
//!     (or `PAM_RACE_FP_FD`, the older name)
//!     once the reader has armed. The PAM module forwards it to the elevation card
//!     as "the reader is live", which is the card's cue to name the reader
//!     at all — it promises to name only methods accepting input, and a
//!     reader that is still being claimed is not one. Optional both ways: a
//!     module that sets no fd gets no byte, and the verdict is still the
//!     exit status alone.
//!   * that pipe stays open for as long as the process lives, in both
//!     directions. The PAM module reads its end of file as "the helper exited" and
//!     then waits for the exit status, so closing it early would stop the
//!     whole race, password included. And when the PAM module's end closes, the
//!     prompt is gone and this process exits at once (`exit_with_prompt`).
//!
//! Runs as root, out of the PAM stack, which is what lets it verify a user
//! other than the caller — the same privilege pam_fprintd used to need.
//!
//! Gates: none of the engine's session/sleep gating applies here except sleep.
//! The verification is bounded by the parent, which is bounded by a human
//! standing at the machine; there is no backgrounded claim to release on a VT
//! switch, because the process does not outlive the prompt that started it.
//!
//! The PAM module kills it when the race ends, but a cancelled polkit prompt has its
//! helper SIGKILLed, the PAM module inside it. The parent-death signal that module sets
//! does not cover that: the kernel clears it when a process whose real and
//! effective users differ execs, which is every child of polkit's setuid
//! helper. An orphan kept the reader claimed and took the next prompt's
//! touches (2026-12-23), hence the pipe.

use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::watch;

use posture_base_core::logind::watch_sleep;

use super::{EngineEvent, Flow, verify_engine};

const EXIT_MATCH: i32 = 0;
const EXIT_NO_READER: i32 = 1;
const EXIT_USAGE: i32 = 2;

/// What may name the pipe, the older name last.
const PIPE_VARS: [&str; 2] = ["POSTURE_FP_FD", "PAM_RACE_FP_FD"];

/// As root, drop every environment variable except the pipe's. The PAM module
/// runs inside `sudo`, whose environment is that of whoever called it, and
/// this process's exit status grants root: `DBUS_SYSTEM_BUS_ADDRESS` alone
/// would let the caller choose who plays fprintd, and `HOME` where files go.
///
/// Call it first in `main`, while the process is one thread. Without root
/// there is nothing to protect, and the tests bring a bus of their own.
pub fn forget_the_caller() {
    // SAFETY: no arguments, cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    for (name, _) in std::env::vars_os() {
        if !PIPE_VARS.iter().any(|v| name == *v) {
            // SAFETY: one thread, as documented above.
            unsafe { std::env::remove_var(name) };
        }
    }
}

/// The pipe's descriptor: the first of `values` that can be one.
fn pipe_fd(values: impl IntoIterator<Item = String>) -> Option<RawFd> {
    values
        .into_iter()
        .filter_map(|v| v.parse::<RawFd>().ok())
        .find(|fd| *fd > 2)
}

/// Exit once every read end of the pipe is closed: the prompt is gone,
/// however it went. A thread and not a task, so a stalled bus call cannot hold
/// it up, and an exit without a goodbye, as the PAM module's SIGKILL is: fprintd
/// drops the claim when the bus connection closes.
fn exit_with_prompt(pipe: RawFd) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("prompt-watch".into())
        .spawn(move || {
            wait_for_reader_gone(pipe);
            std::process::exit(EXIT_NO_READER);
        })
        .map(|_| ())
}

/// Block until the write end `pipe` has no reader left. No event is asked
/// for; poll reports POLLERR whether asked or not.
fn wait_for_reader_gone(pipe: RawFd) {
    let mut pfd = libc::pollfd {
        fd: pipe,
        events: 0,
        revents: 0,
    };
    loop {
        // SAFETY: one valid pollfd, for the length of the call.
        let n = unsafe { libc::poll(&mut pfd, 1, -1) };
        if n > 0 {
            return;
        }
        let err = std::io::Error::last_os_error();
        if n < 0 && err.kind() != std::io::ErrorKind::Interrupted {
            log::warn!("fp-verify: watching the prompt: {err}");
            return;
        }
    }
}

/// Say once that the reader armed. Borrows the pipe: it must not close here.
fn say_ready(pipe: &mut impl Write, said: &mut bool) {
    if !std::mem::replace(said, true)
        && let Err(e) = pipe.write_all(b"R")
    {
        log::debug!("fp-verify: ready byte not delivered: {e}");
    }
}

pub fn run(mut args: impl Iterator<Item = String>) -> ! {
    let Some(user) = args.next().filter(|u| !u.is_empty()) else {
        eprintln!("usage: posture fp-verify <user>");
        std::process::exit(EXIT_USAGE);
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("posture fp-verify: tokio runtime: {e}");
            std::process::exit(EXIT_NO_READER);
        }
    };
    std::process::exit(rt.block_on(verify(user)));
}

async fn verify(user: String) -> i32 {
    // The pipe the PAM module watches for this process's exit, when it told us
    // which fd it is. Owned here so it closes with the process and not before.
    let mut prompt_pipe = pipe_fd(PIPE_VARS.iter().filter_map(|v| std::env::var(v).ok()))
        .map(|fd| unsafe { std::fs::File::from_raw_fd(fd) });
    // Before the first bus call, so nothing is claimed for a dead prompt.
    if let Some(pipe) = &prompt_pipe
        && let Err(e) = exit_with_prompt(pipe.as_raw_fd())
    {
        log::warn!("fp-verify: cannot watch the prompt: {e}");
        return EXIT_NO_READER;
    }
    let mut said_ready = false;

    let conn = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            log::warn!("fp-verify: system bus: {e}");
            return EXIT_NO_READER;
        }
    };

    // Release the reader before suspend like every other claim holder does. A
    // claim held across sleep wedges the synaptics device open inside fprintd
    // and costs every later claim on the machine, not just this one.
    let (sleep_tx, sleep_rx) = watch::channel(false);
    tokio::spawn(watch_sleep(conn.clone(), sleep_tx));

    // Constant target, and never inactive: this process exists only for the
    // length of one prompt in the session that raised it.
    let (_target_tx, target_rx) = watch::channel(Some(user));
    let (_active_tx, active_rx) = watch::channel(true);

    let matched = Arc::new(AtomicBool::new(false));
    let seen = matched.clone();
    let sink = |ev: EngineEvent| match ev {
        EngineEvent::Match(_) => {
            seen.store(true, Ordering::SeqCst);
            Flow::Stop
        }
        // The reader armed: the one thing worth saying before the verdict.
        // Said once; a re-arm after a transient claim failure is still the
        // same reader.
        EngineEvent::Ready => {
            if let Some(pipe) = prompt_pipe.as_mut() {
                say_ready(pipe, &mut said_ready);
            }
            Flow::Continue
        }
        // The reader is gone, busy past recovery, or this user has no prints.
        // The engine would keep retrying, which is right for a lock screen
        // that sits for hours and wrong for a prompt somebody is standing in
        // front of: an offer of a finger that will not be read is worse than
        // no offer. Close the channel and let the PAM module say so.
        EngineEvent::Unavailable(why) => {
            log::info!("fp-verify: {why}");
            Flow::Stop
        }
        // Hints have nowhere to go — the prompt is drawn by the PAM module, which
        // reads exit statuses and not a progress stream.
        EngineEvent::Hint(_) | EngineEvent::Progress(_) => Flow::Continue,
    };

    verify_engine(conn, target_rx, active_rx, sleep_rx, sink).await;

    if matched.load(Ordering::SeqCst) {
        EXIT_MATCH
    } else {
        EXIT_NO_READER
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{PipeReader, Read};

    #[test]
    fn a_leftover_name_does_not_hide_the_pipe() {
        let fd = |vars: &[&str]| pipe_fd(vars.iter().map(|v| v.to_string()));
        assert_eq!(fd(&["7", "9"]), Some(7));
        assert_eq!(fd(&["junk", "9"]), Some(9));
        assert_eq!(fd(&["1", "9"]), Some(9));
        assert_eq!(fd(&["2"]), None);
        assert_eq!(fd(&[]), None);
    }

    fn revents(reader: &PipeReader) -> i16 {
        let mut pfd = libc::pollfd {
            fd: reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd, for the length of the call.
        unsafe { libc::poll(&mut pfd, 1, 0) };
        pfd.revents
    }

    /// The PAM module takes end of file for the exit and waits for the status, so a
    /// pipe closed after the ready byte stops the password too.
    #[test]
    fn the_ready_byte_goes_once_and_leaves_the_pipe_open() {
        let (mut reader, mut writer) = std::io::pipe().unwrap();
        let mut said = false;
        say_ready(&mut writer, &mut said);
        say_ready(&mut writer, &mut said);

        let mut got = [0u8; 8];
        assert_eq!(reader.read(&mut got).unwrap(), 1);
        assert_eq!(got[0], b'R');
        assert_eq!(revents(&reader), 0, "neither data nor a hangup");
    }

    #[test]
    fn the_watch_waits_for_the_reader_to_close() {
        let (reader, writer) = std::io::pipe().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let fd = writer.as_raw_fd();
        std::thread::spawn(move || {
            wait_for_reader_gone(fd);
            let _ = tx.send(());
        });
        let short = std::time::Duration::from_millis(200);
        assert!(rx.recv_timeout(short).is_err(), "the reader is still there");
        drop(reader);
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("the closed reader ends the wait");
    }
}
