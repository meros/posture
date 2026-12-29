//! Supervised locker child. Port of the old lockerSupervised shell script:
//! with ext-session-lock, a lock client that dies WITHOUT unlocking leaves
//! the compositor holding the lock with no surface (solid red, wedged), so a
//! crashed locker is always relaunched — that never reveals an unlocked
//! desktop, unlike NOT relaunching.
//!
//! `posture lock` exit codes: 0 only on a real unlock; 2 when the lock
//! could not be acquired at all (relaunching would spin — bail); 3 when it
//! refused, because no password could unlock (bail too: nothing is locked,
//! and it has said so in a notification); anything
//! else is a crash while locked (relaunch after re-powering outputs so the
//! new lock surface can commit; the lock-idle deadline blanks it later).
//!
//! It does not give up on one that dies, not even on one that never said
//! LOCKED: the compositor may have taken its lock a moment before, and then
//! only a locker can open the screen again. What cannot start is instead tried
//! more and more slowly, drawn without the graphics driver, and said on the
//! desktop ([`pause_after`], [`draws_in_software`]). Whoever needs the lock
//! now ends the wait ([`hurry`]). Exit 2 ends it for good: another program's
//! locker has the screen, and locking after that one's unlock would be wrong.
//!
//! Readiness: the child prints "LOCKED" on stdout once the compositor
//! confirms the lock; only that emits LockerUp. Time-based settle windows
//! are not a lock — suspend can freeze the cgroup mid-startup.
//!
//! Before a sleep the main loop holds unlocks ([`hold_unlock`]): the child is
//! told on stdin, and answers that it accepts none (LockerHeld) unless one had
//! begun (LockerUnlocking).
//!
//! No flock: idempotency is the main loop's `locker_active` flag — all lock
//! triggers (idle tier, logind Lock signal, before-sleep) land on the same
//! thread.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use posture_base_core::lock_proto::{
    self, EXIT_NO_PAM, EXIT_UNAVAILABLE, EXIT_UNLOCKED, LockCmd, Said,
};
use posture_base_core::{lock_pam, warning};

use super::Ev;

/// A locker spawned early, warmed, and parked on stdin waiting to be told to
/// lock.
///
/// The first GTK window a process presents costs ~880 ms, and for a locker
/// spawned at lock time that window is the lock screen (measured;
/// posture docs/internals/LOCK_TRANSITION.md). Paying it while nothing is waiting
/// is the difference between a lock screen that appears in a second and one
/// that appears in a frame.
static ARMED: Mutex<Option<Child>> = Mutex::new(None);

/// The running locker's stdin, and whether unlocks are held. Together under
/// one lock, so a locker that starts while they are held is told too.
struct Line {
    stdin: Option<ChildStdin>,
    hold: bool,
}

static LINE: Mutex<Line> = Mutex::new(Line {
    stdin: None,
    hold: false,
});

impl Line {
    fn tell(&mut self, word: &str) {
        let Some(stdin) = self.stdin.as_mut() else {
            return;
        };
        if let Err(e) = writeln!(stdin, "{word}").and_then(|()| stdin.flush()) {
            // On its way out: its exit says the rest.
            log::info!("lock: locker did not take {word}: {e}");
        }
    }
}

fn line() -> std::sync::MutexGuard<'static, Line> {
    LINE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tell the locker to accept no unlock, or to accept them again. A locker
/// started later is told when it starts.
pub fn hold_unlock(hold: bool) {
    let mut line = line();
    line.hold = hold;
    line.tell(if hold {
        lock_proto::HOLD
    } else {
        lock_proto::FREE
    });
    drop(line);
    hurry();
}

/// Set by [`hurry`], taken by the supervisor that waits.
static HURRY: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// The lock is needed now: a supervisor that waits after a failure tries again
/// at once.
pub fn hurry() {
    *HURRY.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    HURRY.1.notify_all();
}

/// Wait for `pause`, or until [`hurry`].
fn wait(pause: Duration) {
    let asked = HURRY.0.lock().unwrap_or_else(|e| e.into_inner());
    let (mut asked, _) = HURRY
        .1
        .wait_timeout_while(asked, pause, |asked| !*asked)
        .unwrap_or_else(|e| e.into_inner());
    *asked = false;
}

/// The program whose `lock` is the locker. The idle manager runs as
/// `posture-idle`, which has no lock screen in it (it does not link GTK):
/// the one beside it does. Run as `posture idle` it is this program.
fn posture_exe() -> std::io::Result<PathBuf> {
    std::env::current_exe().map(beside_idle)
}

/// `exe` itself, or `posture` next to it when `exe` is `posture-idle`
/// (`.posture-idle-wrapped` inside the Nix package's wrapper).
fn beside_idle(exe: PathBuf) -> PathBuf {
    let idle = exe
        .file_name()
        .is_some_and(|n| n.to_string_lossy().contains("posture-idle"));
    if idle {
        exe.with_file_name("posture")
    } else {
        exe
    }
}

/// Spawn the next locker now and let it warm up. Idempotent: an armed child
/// that is still alive is left alone.
pub fn prewarm() {
    let exe = match posture_exe() {
        Ok(p) => p,
        Err(e) => {
            log::warn!("lock: prewarm skipped, no path to posture: {e}");
            return;
        }
    };
    let mut slot = match ARMED.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if let Some(child) = slot.as_mut()
        && matches!(child.try_wait(), Ok(None))
    {
        return;
    }
    match Command::new(&exe)
        .arg("lock")
        .env(lock_proto::ENV_WAIT, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => {
            log::info!("lock: locker pre-warming (pid {})", child.id());
            *slot = Some(child);
        }
        // Non-fatal in every case: a lock with no armed child spawns one cold,
        // which is exactly the old behaviour.
        Err(e) => log::warn!("lock: prewarm spawn failed: {e}"),
    }
}

/// Take the armed child if there is one and it is still alive.
fn take_armed() -> Option<Child> {
    let mut slot = match ARMED.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let mut child = slot.take()?;
    match child.try_wait() {
        // Parked and healthy.
        Ok(None) => Some(child),
        // Died while parked. Nothing to salvage; the caller spawns cold.
        Ok(Some(status)) => {
            log::warn!("lock: pre-warmed locker died while parked ({status})");
            None
        }
        Err(e) => {
            log::warn!("lock: could not check pre-warmed locker: {e}");
            None
        }
    }
}

pub fn start(ev: Sender<Ev>, reason: &'static str) {
    std::thread::Builder::new()
        .name("idle-locker".into())
        .spawn(move || supervise(ev, reason))
        .expect("spawn idle-locker thread");
}

fn supervise(ev: Sender<Ev>, reason: &'static str) {
    prewarm_fprintd();

    let exe = match posture_exe() {
        Ok(p) => p,
        Err(e) => {
            log::error!("lock: no path to posture: {e}");
            let _ = ev.send(Ev::LockerGone { rc: -1 });
            return;
        }
    };

    // The armed child is used once. A relaunch after a crash spawns cold: it
    // is the rare path, and warming there would mean holding a spare process
    // for a case that should not happen.
    let mut armed = take_armed();
    // Suppressed on the sleep path (the deferral would be charged straight to
    // the logind inhibitor window) and on every relaunch (the compositor is
    // already holding an abandoned lock, whose backdrop is opaque and pinned,
    // so a ramp would be ignored anyway).
    let mut relaunch = false;
    // Lockers in a row that died young.
    let mut failures = 0;
    // Whether the compositor confirmed a lock to any of them. Not taken for
    // granted after a restart: it may have dropped the old one.
    let confirmed = Arc::new(AtomicBool::new(false));
    // Whether the user was told that the screen may not be locked.
    let mut told = false;
    // A request from before this lock is this lock.
    *HURRY.0.lock().unwrap_or_else(|e| e.into_inner()) = false;

    loop {
        let born = Instant::now();
        let fade = !relaunch && reason != "sleep";
        let mut child = match armed.take() {
            Some(mut child) => {
                // The reason cannot ride on the environment of a process that
                // was spawned before anybody knew it.
                let cmd = LockCmd {
                    reason: reason.to_string(),
                    fade,
                };
                let sent = child
                    .stdin
                    .as_mut()
                    .ok_or_else(|| std::io::Error::other("no stdin pipe"))
                    .and_then(|stdin| {
                        writeln!(stdin, "{}", cmd.format()).and_then(|()| stdin.flush())
                    });
                match sent {
                    Ok(()) => child,
                    Err(e) => {
                        log::warn!("lock: could not command pre-warmed locker: {e}");
                        let _ = child.kill();
                        let _ = child.wait();
                        continue;
                    }
                }
            }
            None => match cold(&exe, reason, fade, relaunch, draws_in_software(failures)).spawn() {
                Ok(c) => c,
                Err(e) => {
                    log::error!("lock: failed to spawn locker: {e}");
                    if relaunch {
                        // The compositor may hold the lock of the one before.
                        failures += 1;
                        let locked = confirmed.load(Ordering::Relaxed);
                        told = told || tell(failures, locked);
                        // Its own statement: the line must be free while this waits.
                        let pause = pause_after(failures, locked, line().hold);
                        wait(pause);
                        continue;
                    }
                    let _ = ev.send(Ev::LockerGone { rc: -1 });
                    return;
                }
            },
        };

        // Readiness handshake: the child prints "LOCKED" on stdout once the
        // compositor confirms the lock (ext-session-lock `locked` event).
        // Only that emits LockerUp — a merely-alive child proves nothing (a
        // suspend freeze can land before its lock request is even sent).
        // Reading to EOF keeps the pipe from ever blocking the child.
        {
            let mut line = line();
            line.stdin = child.stdin.take();
            if line.hold {
                line.tell(lock_proto::HOLD);
            }
        }
        // Where this child's word stops counting: what it printed last must
        // not be taken for the next one's.
        let retired = Arc::new(Mutex::new(false));
        // Whether the compositor confirmed the lock of this one.
        let this_locked = Arc::new(AtomicBool::new(false));
        let (read_all, all_read) = std::sync::mpsc::channel::<()>();
        if let Some(out) = child.stdout.take() {
            let ev = ev.clone();
            let retired = retired.clone();
            let confirmed = confirmed.clone();
            let this_locked = this_locked.clone();
            std::thread::Builder::new()
                .name("idle-locker-ready".into())
                .spawn(move || {
                    // Dropped at the end of the pipe, which is what says so.
                    let _read_all = read_all;
                    for line in std::io::BufReader::new(out).lines() {
                        let Ok(line) = line else { break };
                        let said = match Said::parse(&line) {
                            Some(Said::Locked) => Ev::LockerUp,
                            Some(Said::Unlocking) => Ev::LockerUnlocking,
                            Some(Said::Held) => Ev::LockerHeld,
                            None => continue,
                        };
                        let retired = retired.lock().unwrap_or_else(|e| e.into_inner());
                        if *retired {
                            break;
                        }
                        if matches!(said, Ev::LockerUp) {
                            confirmed.store(true, Ordering::Relaxed);
                            this_locked.store(true, Ordering::Relaxed);
                        }
                        let _ = ev.send(said);
                    }
                })
                .expect("spawn idle-locker-ready thread");
        }

        let rc = match child.wait() {
            Ok(st) => st.code().unwrap_or(1), // killed by signal = crash
            Err(e) => {
                log::error!("lock: wait failed: {e}");
                1
            }
        };
        line().stdin = None;
        // Its last lines go ahead of its exit. Bounded: something it spawned
        // may still hold the pipe open.
        let _ = all_read.recv_timeout(Duration::from_millis(200));
        *retired.lock().unwrap_or_else(|e| e.into_inner()) = true;
        if is_final(rc) {
            let _ = ev.send(Ev::LockerGone { rc });
            return;
        }
        relaunch = true;
        let _ = ev.send(Ev::LockerCrashed);
        // One that hung for long and never locked did not start either.
        let started = born.elapsed() >= YOUNG && this_locked.load(Ordering::Relaxed);
        failures = if started { 1 } else { failures + 1 };
        let locked = confirmed.load(Ordering::Relaxed);
        let pause = pause_after(failures, locked, line().hold);
        log::warn!(
            "lock: locker died rc={rc} {} ({failures} in a row) — re-powering, relaunching in {pause:?}",
            if locked {
                "while locked"
            } else {
                "before it locked"
            }
        );
        told = told || tell(failures, locked);
        if let Err(e) = posture_base_core::sway::power::set_all(true) {
            log::warn!("lock: {e}");
        }
        wait(pause);
    }
}

/// A locker that lived this long did start: what killed it is a new trouble.
const YOUNG: Duration = Duration::from_secs(30);

/// After this many that died young, somebody has to know.
const TELL_AFTER: u32 = 3;

fn must_tell(failures: u32, locked: bool) -> bool {
    failures >= TELL_AFTER && !locked
}

/// Tell the user that nothing may be locked, once enough lockers failed.
/// Returns whether it did.
fn tell(failures: u32, locked: bool) -> bool {
    if !must_tell(failures, locked) {
        return false;
    }
    log::error!("lock: MAYBE NOT LOCKED — the lock screen does not start");
    // No panic when there is no thread to be had: this is the supervisor, and
    // lockers fail for the same want of memory.
    let shown = std::thread::Builder::new()
        .name("idle-lock-warning".into())
        .spawn(|| {
            warning::show(
                "posture-lock-start",
                "The screen may not be locked",
                "The lock screen does not start. Posture keeps trying. \
                 Why: journalctl --user -b -t posture-idle",
                Duration::from_secs(5),
            )
        });
    if let Err(e) = &shown {
        log::error!("lock: could not say so: {e}");
    }
    shown.is_ok()
}

/// How long to wait before the next locker, after `failures` in a row died
/// young. The first ones come at once, since somebody may stand before a
/// screen that shows nothing. A locker that can never start costs a second of
/// processor time each, so those go on slowly, and slower when nothing is
/// known to be `locked`. Not when the computer is `sleeping`: it waits a few
/// seconds for the lock and then sleeps without it.
fn pause_after(failures: u32, locked: bool, sleeping: bool) -> Duration {
    match failures {
        _ if sleeping => Duration::from_millis(200),
        0..=3 => Duration::from_millis(200),
        4..=6 => Duration::from_secs(2),
        _ if locked => Duration::from_secs(2),
        _ => Duration::from_secs(15),
    }
}

/// Whether the next locker draws on the processor. A graphics driver that
/// takes the locker down once does it again, and a plain lock screen is better
/// than none.
fn draws_in_software(failures: u32) -> bool {
    failures >= 2
}

/// Whether a locker that exited with `rc` left nothing to relaunch for: it
/// unlocked, or it never locked and would not the next time either.
fn is_final(rc: i32) -> bool {
    matches!(rc, EXIT_UNLOCKED | EXIT_UNAVAILABLE | EXIT_NO_PAM)
}

/// A locker that locks at once. `takeover`: it replaces one that died, whose
/// lock the compositor still holds, so it must not refuse.
/// `software`: see [`draws_in_software`].
fn cold(exe: &Path, reason: &str, fade: bool, takeover: bool, software: bool) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("lock")
        .env(lock_proto::ENV_REASON, reason)
        .env(lock_proto::ENV_FADE, if fade { "1" } else { "0" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if takeover {
        cmd.env(lock_proto::ENV_TAKEOVER, "1");
    }
    if software {
        cmd.env("GSK_RENDERER", "cairo");
    }
    cmd
}

/// Say when the session starts that it cannot lock, rather than at the first
/// lock, when nobody may be looking. The notification service starts with
/// the session too, so it gets a minute to appear.
pub fn warn_without_pam() {
    if lock_pam::present() {
        return;
    }
    log::error!("lock: {}", lock_pam::missing_text());
    std::thread::spawn(|| {
        for _ in 0..20 {
            if lock_pam::notify_missing(Duration::from_secs(1)) {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Pre-warm fprintd so the sensor is bound before the locker asks for it.
/// fprintd is D-Bus activated and exits ~30 s after last use; without this
/// the first fingerprint tap after an idle lock eats a cold-start miss.
fn prewarm_fprintd() {
    let ok = zbus::blocking::Connection::system()
        .and_then(|conn| {
            conn.call_method(
                Some("net.reactivated.Fprint"),
                "/net/reactivated/Fprint/Manager",
                Some("net.reactivated.Fprint.Manager"),
                "GetDefaultDevice",
                &(),
            )
        })
        .is_ok();
    if ok {
        log::info!("lock: fprintd pre-warm OK");
    } else {
        // Also the answer of a computer without fprintd.
        log::debug!("lock: no fprintd to pre-warm");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_locker_that_died_is_started_again() {
        for rc in [EXIT_UNLOCKED, EXIT_UNAVAILABLE, EXIT_NO_PAM] {
            assert!(is_final(rc), "{rc}");
        }
        for rc in [lock_proto::EXIT_ERROR, 101, 134] {
            assert!(!is_final(rc), "{rc}");
        }
    }

    #[test]
    fn a_locker_that_cannot_start_is_tried_slowly_and_without_the_driver() {
        // Nobody waits long after a single crash.
        assert!(pause_after(1, false, false) < Duration::from_secs(1));
        assert!(!draws_in_software(0) && !draws_in_software(1));
        // An hour of failures: some hundred attempts, not eighteen thousand.
        let (mut spent, mut tries) = (Duration::ZERO, 0);
        while spent < Duration::from_secs(3600) {
            tries += 1;
            spent += pause_after(tries, false, false);
        }
        assert!(tries < 300, "{tries}");
        assert!(draws_in_software(tries));
        // Somebody who stands before a locked screen gets a field soon.
        assert!(pause_after(tries, true, false) <= Duration::from_secs(2));
        // It sleeps in seconds, locked or not: as many tries as fit.
        assert!((1..99).all(|n| pause_after(n, false, true) < Duration::from_secs(1)));
        assert!(!must_tell(TELL_AFTER - 1, false) && !must_tell(99, true));
        assert!((TELL_AFTER..99).all(|n| must_tell(n, false)));
        let cairo = |software| {
            cold(Path::new("posture"), "idle", true, true, software)
                .get_envs()
                .any(|(k, v)| k == "GSK_RENDERER" && v == Some("cairo".as_ref()))
        };
        assert!(cairo(true) && !cairo(false));
    }

    #[test]
    fn a_sleep_or_a_lock_request_ends_the_wait() {
        for asks in [hurry as fn(), || hold_unlock(true), || hold_unlock(false)] {
            let waits = std::thread::spawn(|| {
                let from = Instant::now();
                wait(Duration::from_secs(60));
                from.elapsed()
            });
            asks();
            assert!(waits.join().unwrap() < Duration::from_secs(30));
        }
        // It counts once.
        let from = Instant::now();
        wait(Duration::from_millis(50));
        assert!(from.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn a_replacement_is_told_that_the_screen_is_locked_already() {
        let told = |takeover| {
            cold(Path::new("posture"), "idle", true, takeover, false)
                .get_envs()
                .any(|(k, _)| k == lock_proto::ENV_TAKEOVER)
        };
        assert!(told(true));
        assert!(!told(false));
    }

    #[test]
    fn the_locker_is_the_program_with_the_lock_screen() {
        let of = |exe: &str| beside_idle(PathBuf::from(exe)).display().to_string();
        assert_eq!(of("/s/bin/posture-idle"), "/s/bin/posture");
        assert_eq!(of("/s/bin/.posture-idle-wrapped"), "/s/bin/posture");
        // `posture idle` that could not exec the other binary.
        assert_eq!(of("/s/bin/.posture-wrapped"), "/s/bin/.posture-wrapped");
        assert_eq!(of("/t/debug/posture"), "/t/debug/posture");
    }
}
