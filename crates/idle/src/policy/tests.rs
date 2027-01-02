use super::*;
use std::cell::Cell;

struct Fake {
    now: Cell<Instant>,
    battery: bool,
    no_lock: bool,
    no_sleep: bool,
    remote_login: bool,
}

impl Fake {
    fn new() -> Self {
        Self {
            now: Cell::new(Instant::now()),
            battery: false,
            no_lock: false,
            no_sleep: false,
            remote_login: false,
        }
    }
    fn advance(&self, by: Duration) {
        self.now.set(self.now.get() + by);
    }
}

impl World for Fake {
    fn now(&self) -> Instant {
        self.now.get()
    }
    fn on_battery(&self) -> bool {
        self.battery
    }
    fn no_lock(&self) -> bool {
        self.no_lock
    }
    fn no_sleep(&self) -> bool {
        self.no_sleep
    }
    fn remote_login(&self) -> bool {
        self.remote_login
    }
    fn idle_inhibited(&self) -> bool {
        false
    }
}

/// With the walk-away lock on, which is not the default.
fn state(w: &Fake) -> State {
    let cfg = Idle {
        walk_away_lock: true,
        ..Idle::default()
    };
    State::new(cfg, cfg, w.now() + Duration::from_secs(60), false)
}

fn blanks(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::Power(_, Power::Off) | Effect::PowerBrightness(_, Power::Off, _)
        )
    })
}

/// Run `inputs` through the rules, firing deadlines after each one the
/// way the loop does, and say whether anything powered the outputs off
/// while the lock was not confirmed.
fn blanked_unlocked(s: &mut State, w: &Fake, inputs: Vec<Input>) -> bool {
    let mut bad = false;
    for input in inputs {
        for i in [input, Input::Deadlines] {
            let confirmed_before = s.locker_confirmed;
            let out = step(s, i, w);
            if blanks(&out) && !(confirmed_before || s.locker_confirmed) {
                bad = true;
            }
        }
    }
    bad
}

#[test]
fn locking_never_blanks_until_the_compositor_confirms() {
    let w = Fake::new();
    let mut s = state(&w);
    let out = step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w);
    assert_eq!(out, [Effect::StartLocker("idle")]);
    // Input stops and the blank tier passes, with no LockerUp: the
    // locker is still starting, or died before the lock was real.
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);
    w.advance(Duration::from_secs(3600));
    assert!(!blanks(&step(&mut s, Input::Deadlines, &w)));
}

#[test]
fn a_confirmed_lock_blanks_once_the_tier_passes() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(u64::from(s.cfg.blank_after_s)));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Power("lock.blank", Power::Off)]
    );
}

#[test]
fn a_blank_armed_while_locked_dies_with_the_lock() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    step(&mut s, Input::Event(Ev::LockerGone { rc: 0 }), &w);
    w.advance(Duration::from_secs(3600));
    assert!(!blanks(&step(&mut s, Input::Deadlines, &w)));
}

#[test]
fn a_crash_relaunch_does_not_reopen_the_blank_gate() {
    let w = Fake::new();
    let mut s = state(&w);
    // A locker that never confirmed, then gave up.
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerGone { rc: 1 }), &w);
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);
    w.advance(Duration::from_secs(3600));
    assert!(!blanks(&step(&mut s, Input::Deadlines, &w)));
}

#[test]
fn no_idle_path_blanks_an_unlocked_session() {
    let w = Fake::new();
    let mut s = state(&w);
    let walk = vec![
        Input::Presence(vec![PresenceEvent::Changed(true)]),
        Input::Event(Ev::Idled(Timeout::Dim)),
        Input::Event(Ev::Idled(Timeout::LockIdle)),
        Input::Presence(vec![PresenceEvent::Changed(false)]),
        Input::Event(Ev::SessionActive(false)),
        Input::Event(Ev::SessionActive(true)),
        Input::Presence(vec![PresenceEvent::Changed(true)]),
        Input::Event(Ev::Idled(Timeout::Lock)),
        Input::Event(Ev::Idled(Timeout::LockIdle)),
        Input::Event(Ev::UnlockSignal),
        Input::Event(Ev::LockerGone { rc: 0 }),
        Input::Event(Ev::Idled(Timeout::LockIdle)),
    ];
    for input in walk {
        w.advance(Duration::from_secs(1000));
        assert!(!blanked_unlocked(&mut s, &w, vec![input]));
    }
}

#[test]
fn the_sleep_path_blanks_on_confirmation_and_releases() {
    let w = Fake::new();
    let mut s = state(&w);
    let out = step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    assert_eq!(
        out,
        [Effect::HoldUnlock(true), Effect::StartLocker("sleep")]
    );
    assert!(!blanks(&step(&mut s, Input::Deadlines, &w)));
    assert!(step(&mut s, Input::Event(Ev::LockerHeld), &w).is_empty());
    let out = step(&mut s, Input::Event(Ev::LockerUp), &w);
    assert_eq!(
        out,
        [
            Effect::Power("lock.blank", Power::Off),
            Effect::SetLockedHint(true),
            Effect::ReleaseSleepInhibitor,
        ]
    );
}

#[test]
fn a_locker_that_misses_the_sleep_deadline_still_lets_the_machine_sleep() {
    // The one blank without a confirmed lock, by design: the machine is
    // going down either way, and the frame left on the panel at resume
    // should be nothing rather than the desktop.
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    w.advance(SLEEP_RELEASE_MAX);
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [
            Effect::Power("before-sleep.timeout", Power::Off),
            Effect::ReleaseSleepInhibitor,
        ]
    );
}

#[test]
fn an_unlock_that_lands_as_the_machine_goes_to_sleep_locks_again_first() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    // The password was accepted and the locker is fading out when the
    // lid closes; then it exits.
    let out = step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    assert!(!out.contains(&Effect::ReleaseSleepInhibitor), "{out:?}");
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(!out.contains(&Effect::ReleaseSleepInhibitor), "{out:?}");
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

/// Locked and confirmed.
fn locked(w: &Fake) -> State {
    let mut s = state(w);
    step(&mut s, Input::Event(Ev::LockSignal), w);
    step(&mut s, Input::Event(Ev::LockerUp), w);
    s
}

#[test]
fn a_sleep_during_an_unlock_waits_for_the_next_lock() {
    let w = Fake::new();
    let mut s = locked(&w);
    assert!(step(&mut s, Input::Event(Ev::LockerUnlocking), &w).is_empty());
    // The next locker warms while this one fades.
    assert_eq!(
        step(&mut s, Input::Event(Ev::Sleep(true)), &w),
        [Effect::HoldUnlock(true), Effect::Prewarm]
    );
    assert_eq!(
        step(
            &mut s,
            Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
            &w
        ),
        [
            Effect::SetLockedHint(false),
            Effect::PowerBrightness("unlock", Power::On, Light::Restore),
            Effect::StartLocker("sleep"),
        ]
    );
    assert!(step(&mut s, Input::Event(Ev::LockerHeld), &w).is_empty());
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerUp), &w),
        [
            Effect::Power("lock.blank", Power::Off),
            Effect::SetLockedHint(true),
            Effect::ReleaseSleepInhibitor,
        ]
    );
}

#[test]
fn a_confirmed_lock_is_slept_behind_once_it_is_held() {
    let w = Fake::new();
    let mut s = locked(&w);
    assert_eq!(
        step(&mut s, Input::Event(Ev::Sleep(true)), &w),
        [Effect::HoldUnlock(true)]
    );
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerHeld), &w),
        [Effect::ReleaseSleepInhibitor]
    );
    // Awake: the same lock, and it opens again.
    assert_eq!(
        step(&mut s, Input::Event(Ev::Sleep(false)), &w),
        [
            Effect::HoldUnlock(false),
            Effect::PowerBrightness("after-resume", Power::On, Light::Restore),
        ]
    );
    step(&mut s, Input::Event(Ev::LockerUnlocking), &w);
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(!out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn an_unlock_that_beats_the_hold_is_locked_again() {
    let w = Fake::new();
    let mut s = locked(&w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerUnlocking), &w),
        [Effect::Prewarm]
    );
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(!out.contains(&Effect::ReleaseSleepInhibitor), "{out:?}");
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn a_password_typed_during_the_entrance_is_no_lock_to_sleep_behind() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    step(&mut s, Input::Event(Ev::LockerUnlocking), &w);
    // The compositor confirms the lock, which the locker ends at once.
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerUp), &w),
        [Effect::SetLockedHint(true)]
    );
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(!out.contains(&Effect::ReleaseSleepInhibitor), "{out:?}");
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn an_unlock_that_never_finishes_still_lets_the_machine_sleep() {
    let w = Fake::new();
    let mut s = locked(&w);
    step(&mut s, Input::Event(Ev::LockerUnlocking), &w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    w.advance(SLEEP_RELEASE_MAX);
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [
            Effect::Power("before-sleep.timeout", Power::Off),
            Effect::ReleaseSleepInhibitor,
        ]
    );
    // It finishes after the resume: the lock is still owed.
    step(&mut s, Input::Event(Ev::Sleep(false)), &w);
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn a_normal_unlock_starts_no_new_locker() {
    let w = Fake::new();
    let mut s = locked(&w);
    assert!(step(&mut s, Input::Event(Ev::LockerUnlocking), &w).is_empty());
    assert_eq!(
        step(
            &mut s,
            Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
            &w
        ),
        [
            Effect::SetLockedHint(false),
            Effect::PowerBrightness("unlock", Power::On, Light::Restore),
            Effect::Prewarm,
        ]
    );
}

#[test]
fn a_sleep_that_could_not_lock_does_not_spin_and_locks_on_resume() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    assert_eq!(
        step(
            &mut s,
            Input::Event(Ev::LockerGone {
                rc: EXIT_UNAVAILABLE
            }),
            &w
        ),
        [Effect::ReleaseSleepInhibitor, Effect::Prewarm]
    );
    let out = step(&mut s, Input::Event(Ev::Sleep(false)), &w);
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn an_idle_lock_that_is_refused_stays_lit_and_is_asked_for_again() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w);
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerGone { rc: EXIT_NO_PAM }), &w),
        [Effect::Prewarm]
    );
    // The screen that says so is not turned off as if it were locked.
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);
    w.advance(Duration::from_secs(3600));
    assert!(!blanks(&step(&mut s, Input::Deadlines, &w)));
    // The next idle period tries, and says it, again.
    assert_eq!(
        step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w),
        [Effect::StartLocker("idle")]
    );
}

#[test]
fn a_refused_lock_before_sleep_holds_nothing_up_and_is_tried_on_resume() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerGone { rc: EXIT_NO_PAM }), &w),
        [Effect::ReleaseSleepInhibitor, Effect::Prewarm]
    );
    let out = step(&mut s, Input::Event(Ev::Sleep(false)), &w);
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
    // Refused again: no loop, and the desktop is there to be told.
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerGone { rc: EXIT_NO_PAM }), &w),
        [Effect::Prewarm]
    );
}

#[test]
fn a_resume_that_is_never_announced_does_not_lock_the_user_out() {
    let w = Fake::new();
    let mut s = locked(&w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    step(&mut s, Input::Event(Ev::LockerHeld), &w);
    w.advance(HOLD_MAX);
    assert!(s.deadline() <= w.now());
    let out = step(&mut s, Input::Deadlines, &w);
    assert!(out.contains(&Effect::HoldUnlock(false)), "{out:?}");
    step(&mut s, Input::Event(Ev::LockerUnlocking), &w);
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(!out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn a_locker_that_crashes_takes_its_promises_with_it() {
    let w = Fake::new();
    let mut s = locked(&w);
    step(&mut s, Input::Event(Ev::LockerUnlocking), &w);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    assert!(step(&mut s, Input::Event(Ev::LockerCrashed), &w).is_empty());
    // The replacement confirms, but has promised nothing yet.
    let out = step(&mut s, Input::Event(Ev::LockerUp), &w);
    assert!(!out.contains(&Effect::ReleaseSleepInhibitor), "{out:?}");
    assert_eq!(
        step(&mut s, Input::Event(Ev::LockerHeld), &w),
        [Effect::ReleaseSleepInhibitor]
    );
}

#[test]
fn a_locker_that_unlocks_while_the_sleep_waits_for_it_is_replaced() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    // Still starting: the sleep waits for this lock.
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    let out = step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(!out.contains(&Effect::ReleaseSleepInhibitor), "{out:?}");
    assert!(out.contains(&Effect::StartLocker("sleep")), "{out:?}");
}

#[test]
fn a_second_trigger_while_locking_starts_no_second_locker() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    assert_eq!(
        step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w),
        [Effect::HurryLocker]
    );
    assert_eq!(
        step(&mut s, Input::Event(Ev::SessionActive(false)), &w),
        [Effect::HurryLocker]
    );
}

#[test]
fn sitting_still_in_view_does_not_lock() {
    let w = Fake::new();
    let mut s = state(&w);
    step(
        &mut s,
        Input::Presence(vec![PresenceEvent::Changed(true)]),
        &w,
    );
    assert!(step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w).is_empty());
}

/// The sensor must not hold the timer off when nothing locks on leaving:
/// the computer would stay open.
#[test]
fn without_the_walk_away_lock_the_timer_locks_whatever_the_sensor_sees() {
    let w = Fake::new();
    let cfg = Idle::default();
    let mut s = State::new(cfg, cfg, w.now() + Duration::from_secs(60), false);
    sensor(&mut s, &w, true);
    assert_eq!(
        step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w),
        [Effect::StartLocker("idle")]
    );
}

fn sensor(s: &mut State, w: &Fake, present: bool) -> Vec<Effect> {
    step(s, Input::Presence(vec![PresenceEvent::Changed(present)]), w)
}

/// Let `by` pass, then fire what is due.
fn wait(s: &mut State, w: &Fake, by: Duration) -> Vec<Effect> {
    w.advance(by);
    step(s, Input::Deadlines, w)
}

const LOCKS: [Effect; 1] = [Effect::StartLocker("presence")];

#[test]
fn walking_away_locks_once_the_sensor_holds_to_it() {
    let w = Fake::new();
    let mut s = state(&w);
    sensor(&mut s, &w, true);
    assert!(sensor(&mut s, &w, false).is_empty());
    assert_eq!(s.deadline(), w.now() + AWAY_HOLD);
    assert_eq!(wait(&mut s, &w, AWAY_HOLD), LOCKS);
    assert!(s.away_since.is_none());
}

#[test]
fn a_moment_of_gone_locks_nothing() {
    let w = Fake::new();
    let mut s = state(&w);
    sensor(&mut s, &w, true);
    sensor(&mut s, &w, false);
    assert!(wait(&mut s, &w, Duration::from_secs(2)).is_empty());
    sensor(&mut s, &w, true);
    assert!(wait(&mut s, &w, Duration::from_secs(60)).is_empty());
}

/// 2026-12-23 23:16: unlocked, and locked again five seconds later.
#[test]
fn a_gone_right_after_an_unlock_waits_for_the_user_to_be_still() {
    let w = Fake::new();
    let mut s = locked(&w);
    sensor(&mut s, &w, true);
    step(&mut s, Input::Event(Ev::LockerGone { rc: 0 }), &w);
    w.advance(Duration::from_secs(4));
    assert!(sensor(&mut s, &w, false).is_empty());
    assert!(wait(&mut s, &w, Duration::from_secs(5)).is_empty());
    // Nobody touched it: this one did leave.
    assert_eq!(wait(&mut s, &w, Duration::from_secs(1)), LOCKS);
}

#[test]
fn a_gone_does_not_lock_someone_who_is_typing() {
    let w = Fake::new();
    let mut s = state(&w);
    sensor(&mut s, &w, true);
    step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), &w);
    sensor(&mut s, &w, false);
    assert!(wait(&mut s, &w, Duration::from_secs(60)).is_empty());
    // The typing stops, and the sensor still sees nobody.
    w.advance(LOCK_IDLE);
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);
    let left = AWAY_QUIET - LOCK_IDLE;
    assert_eq!(s.away_lock_at(), Some(w.now() + left));
    assert_eq!(wait(&mut s, &w, left), LOCKS);
}

#[test]
fn a_gone_from_before_the_unlock_is_not_acted_on_after_it() {
    let w = Fake::new();
    let mut s = locked(&w);
    sensor(&mut s, &w, true);
    sensor(&mut s, &w, false);
    step(&mut s, Input::Event(Ev::LockerGone { rc: 0 }), &w);
    assert!(wait(&mut s, &w, Duration::from_secs(60)).is_empty());
}

#[test]
fn no_lock_set_while_a_departure_waits_is_obeyed() {
    let mut w = Fake::new();
    let mut s = state(&w);
    sensor(&mut s, &w, true);
    sensor(&mut s, &w, false);
    w.no_lock = true;
    assert!(wait(&mut s, &w, AWAY_HOLD).is_empty());
    w.no_lock = false;
    assert!(wait(&mut s, &w, Duration::from_secs(60)).is_empty());
}

#[test]
fn a_lost_sensor_locks_nothing_but_gives_the_idle_lock_back() {
    let w = Fake::new();
    let mut s = state(&w);
    step(
        &mut s,
        Input::Presence(vec![PresenceEvent::Changed(true)]),
        &w,
    );
    assert!(step(&mut s, Input::Presence(vec![PresenceEvent::Gone]), &w).is_empty());
    assert!(!step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w).is_empty());
}

#[test]
fn a_window_that_shortens_the_tier_shortens_a_running_countdown() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    let armed = s.blank_at.expect("armed on LockerUp");
    let shorter = Idle {
        blank_after_s: 60,
        ..s.saved
    };
    let out = step(
        &mut s,
        Input::Settings {
            reload: Some(shorter),
            minute: 0,
            next_check: None,
        },
        &w,
    );
    assert_eq!(out, [Effect::Retime(shorter)]);
    assert!(s.blank_at.expect("still armed") < armed);
}

#[test]
fn a_confirmed_lock_dims_after_lock_dim_after_s_then_blanks() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    let dim_at = s.lock_dim_at.expect("lock_dim armed on LockerUp");
    assert!(s.deadline() <= dim_at);

    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s) - 1));
    assert!(step(&mut s, Input::Deadlines, &w).is_empty());

    w.advance(Duration::from_secs(1));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Brightness("lock.dim", Light::Dim(s.cfg.dim_level))]
    );
    assert!(s.dimmed);
    assert!(s.lock_dim_at.is_none());

    // Advancing to blank_after_s powers outputs off without dimming again.
    let rest = s.cfg.blank_after_s - s.cfg.lock_dim_after_s;
    w.advance(Duration::from_secs(u64::from(rest)));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Power("lock.blank", Power::Off)]
    );
    assert!(s.blanked);
}

#[test]
fn input_while_locked_restores_brightness_and_does_not_double_count_lock_idle() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Brightness("lock.dim", Light::Dim(s.cfg.dim_level))]
    );

    // Input wakes and restores the brightness, disarming both timers.
    assert_eq!(
        step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), &w),
        [Effect::PowerBrightness(
            "idle.lock-idle.resume",
            Power::On,
            Light::Restore
        )]
    );
    assert!(!s.dimmed);
    assert!(s.lock_dim_at.is_none());
    assert!(s.blank_at.is_none());

    // Input stops: LOCK_IDLE elapses before Idled(LockIdle) arrives.
    w.advance(LOCK_IDLE);
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);

    // Remaining time is lock_dim_after_s - LOCK_IDLE (not full lock_dim_after_s).
    let remaining = Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)) - LOCK_IDLE;
    w.advance(remaining - Duration::from_secs(1));
    assert!(step(&mut s, Input::Deadlines, &w).is_empty());

    w.advance(Duration::from_secs(1));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Brightness("lock.dim", Light::Dim(s.cfg.dim_level))]
    );
}

#[test]
fn already_dimmed_from_unlocked_idle_does_not_redim_on_lock() {
    let w = Fake::new();
    let mut s = state(&w);
    assert_eq!(
        step(&mut s, Input::Event(Ev::Idled(Timeout::Dim)), &w),
        [Effect::Brightness("idle.dim", Light::Dim(s.cfg.dim_level))]
    );
    step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    assert!(s.lock_dim_at.is_none());

    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    assert!(step(&mut s, Input::Deadlines, &w).is_empty());

    // Resuming restores brightness once even if both LockIdle and Dim fire.
    assert_eq!(
        step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), &w),
        [Effect::PowerBrightness(
            "idle.lock-idle.resume",
            Power::On,
            Light::Restore
        )]
    );
    assert!(step(&mut s, Input::Event(Ev::Resumed(Timeout::Dim)), &w).is_empty());
}

#[test]
fn lock_dim_disarms_on_unlock_and_locker_gone() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    assert!(s.lock_dim_at.is_some());
    step(
        &mut s,
        Input::Event(Ev::LockerGone { rc: EXIT_UNLOCKED }),
        &w,
    );
    assert!(s.lock_dim_at.is_none());
    assert!(!s.dimmed);
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    assert!(step(&mut s, Input::Deadlines, &w).is_empty());

    // UnlockSignal also clears lock_dim_at and dimmed.
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    step(&mut s, Input::Deadlines, &w);
    assert!(s.dimmed);
    step(&mut s, Input::Event(Ev::UnlockSignal), &w);
    assert!(s.lock_dim_at.is_none());
    assert!(!s.dimmed);
}

#[test]
fn lock_dim_still_protects_a_manually_locked_session_under_no_lock() {
    let mut w = Fake::new();
    w.no_lock = true;
    let mut s = state(&w);
    // Unlocked dim is suppressed by No Lock.
    assert!(step(&mut s, Input::Event(Ev::Idled(Timeout::Dim)), &w).is_empty());
    // Manual lock still dims after lock_dim_after_s.
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Brightness("lock.dim", Light::Dim(s.cfg.dim_level))]
    );
}

#[test]
fn lock_dim_respects_never_inactive_session_and_blanked_state() {
    // 0 = never.
    let w = Fake::new();
    let never = Idle {
        lock_dim_after_s: 0,
        ..Idle::default()
    };
    let mut s = State::new(never, never, w.now() + Duration::from_secs(60), false);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    assert!(s.lock_dim_at.is_none());

    // Inactive session skips lock.dim; returning restores brightness and re-arms.
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::SessionActive(false)), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    assert!(step(&mut s, Input::Deadlines, &w).is_empty());
    assert!(!s.dimmed);

    assert_eq!(
        step(&mut s, Input::Event(Ev::SessionActive(true)), &w),
        [Effect::PowerBrightness(
            "switch.return",
            Power::On,
            Light::Restore
        )]
    );
    assert!(s.lock_dim_at.is_some());
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Brightness("lock.dim", Light::Dim(s.cfg.dim_level))]
    );

    // Blank shorter than lock_dim blanks and disarms lock_dim without dimming.
    let short_blank = Idle {
        blank_after_s: 15,
        lock_dim_after_s: 60,
        ..Idle::default()
    };
    let mut s = State::new(
        short_blank,
        short_blank,
        w.now() + Duration::from_secs(60),
        false,
    );
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(15));
    assert_eq!(
        step(&mut s, Input::Deadlines, &w),
        [Effect::Power("lock.blank", Power::Off)]
    );
    assert!(s.lock_dim_at.is_none());
    w.advance(Duration::from_secs(60));
    assert!(step(&mut s, Input::Deadlines, &w).is_empty());
}

#[test]
fn presence_back_keeps_dimmed_state_and_arms_lock_dim_when_not_dimmed() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    // Dim, then blank.
    w.advance(Duration::from_secs(u64::from(s.cfg.lock_dim_after_s)));
    step(&mut s, Input::Deadlines, &w);
    w.advance(Duration::from_secs(u64::from(s.cfg.blank_after_s)));
    step(&mut s, Input::Deadlines, &w);
    assert!(s.dimmed && s.blanked);

    // Walking past powers on outputs only (brightness stays dimmed).
    assert_eq!(
        step(
            &mut s,
            Input::Presence(vec![PresenceEvent::Changed(true)]),
            &w
        ),
        [Effect::Power("presence.back", Power::On)]
    );
    assert!(s.dimmed && !s.blanked);
    assert!(s.lock_dim_at.is_none());

    // If blanked while NOT dimmed (e.g. blank < lock_dim), presence back arms lock_dim.
    let short_blank = Idle {
        blank_after_s: 15,
        lock_dim_after_s: 30,
        ..Idle::default()
    };
    let mut s = State::new(
        short_blank,
        short_blank,
        w.now() + Duration::from_secs(60),
        false,
    );
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    w.advance(Duration::from_secs(15));
    step(&mut s, Input::Deadlines, &w);
    assert!(!s.dimmed && s.blanked);
    step(
        &mut s,
        Input::Presence(vec![PresenceEvent::Changed(true)]),
        &w,
    );
    assert!(s.lock_dim_at.is_some());
}

#[test]
fn settings_reload_shortens_or_disarms_active_lock_dim() {
    let w = Fake::new();
    let initial = Idle {
        lock_dim_after_s: 120,
        ..Idle::default()
    };
    let mut s = State::new(initial, initial, w.now() + Duration::from_secs(60), false);
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    let armed = s.lock_dim_at.expect("armed on LockerUp");

    let shorter = Idle {
        lock_dim_after_s: 15,
        ..s.saved
    };
    step(
        &mut s,
        Input::Settings {
            reload: Some(shorter),
            minute: 0,
            next_check: None,
        },
        &w,
    );
    assert!(s.lock_dim_at.expect("still armed") < armed);

    let never = Idle {
        lock_dim_after_s: 0,
        ..s.saved
    };
    step(
        &mut s,
        Input::Settings {
            reload: Some(never),
            minute: 0,
            next_check: None,
        },
        &w,
    );
    assert!(s.lock_dim_at.is_none());
}

#[test]
fn power_source_and_unlocked_lock_idle_behave_cleanly() {
    let w = Fake::new();
    let mut s = state(&w);
    // Unlocked LockIdle resume does not spam Power::On.
    assert!(step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w).is_empty());
    assert!(step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), &w).is_empty());

    // PowerSource while locked & not dimmed re-arms lock_dim_at from now.
    step(&mut s, Input::Event(Ev::LockSignal), &w);
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    let first = s.lock_dim_at.expect("armed");
    w.advance(Duration::from_secs(10));
    assert_eq!(
        step(&mut s, Input::Event(Ev::PowerSource), &w),
        [Effect::Power("power-source", Power::On)]
    );
    assert!(s.lock_dim_at.expect("re-armed") > first);
}

const MIN: Duration = Duration::from_secs(60);

/// Left alone from now on, with these times: on battery, plugged in.
fn left_alone(w: &Fake, battery_s: u32, ac_s: u32) -> State {
    let cfg = Idle {
        suspend_after_s: battery_s,
        suspend_after_ac_s: ac_s,
        ..Idle::default()
    };
    let mut s = State::new(cfg, cfg, w.now() + Duration::from_secs(1 << 20), w.battery);
    step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), w);
    assert_eq!(s.nap_at(), None, "somebody types");
    w.advance(LOCK_IDLE);
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), w);
    w.now.set(w.now.get() - LOCK_IDLE);
    s
}

fn plug(s: &mut State, w: &mut Fake, battery: bool) -> Vec<Effect> {
    w.battery = battery;
    step(s, Input::Event(Ev::PowerSource), w)
}

const WARNS: [Effect; 1] = [Effect::Brightness("idle.suspend.warning", Light::Dim(10))];
const COMES_BACK: [Effect; 1] = [Effect::Brightness("idle.suspend.off", Light::Restore)];

/// A desktop PC has neither a battery nor a charger, and is not "on battery"
/// for that: it once went to sleep in the middle of a download.
#[test]
fn as_it_comes_only_a_computer_on_its_battery_sleeps() {
    for battery in [false, true] {
        let mut w = Fake::new();
        w.battery = battery;
        let cfg = Idle::default();
        let mut s = left_alone(&w, cfg.suspend_after_s, cfg.suspend_after_ac_s);
        let mut slept = false;
        // To the same second as before there was a warning.
        for second in 1..=3 * 3600 {
            let out = wait(&mut s, &w, Duration::from_secs(1));
            if out.contains(&Effect::Suspend) {
                assert_eq!(second, 1200);
                slept = true;
            }
        }
        assert_eq!(slept, battery);
    }
}

#[test]
fn plugged_in_it_dims_for_30_seconds_and_then_sleeps() {
    let w = Fake::new();
    let mut s = left_alone(&w, 0, 600);
    assert_eq!(s.deadline(), w.now() + 10 * MIN - SLEEP_WARNING);
    assert!(wait(&mut s, &w, 9 * MIN).is_empty());
    assert_eq!(wait(&mut s, &w, SLEEP_WARNING), WARNS);
    assert!(wait(&mut s, &w, SLEEP_WARNING - Duration::from_secs(1)).is_empty());
    assert_eq!(wait(&mut s, &w, Duration::from_secs(1)), [Effect::Suspend]);
    // Once, whether or not it could.
    assert!(wait(&mut s, &w, 60 * MIN).is_empty());
}

#[test]
fn any_key_stops_the_sleep_and_the_time_starts_again() {
    let w = Fake::new();
    let mut s = left_alone(&w, 0, 600);
    assert_eq!(wait(&mut s, &w, 10 * MIN - SLEEP_WARNING), WARNS);
    w.advance(Duration::from_secs(29));
    assert_eq!(
        step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), &w),
        [Effect::Brightness("idle.lock-idle.resume", Light::Restore)]
    );
    assert!(wait(&mut s, &w, 60 * MIN).is_empty());
    w.advance(LOCK_IDLE);
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);
    assert_eq!(
        s.nap_at(),
        Some(w.now() - LOCK_IDLE + 10 * MIN - SLEEP_WARNING)
    );
}

/// A film and a call hold idle off in the compositor, which then says that
/// somebody is active, and that it is quiet when they end.
#[test]
fn a_film_keeps_it_awake_and_the_time_counts_from_its_end() {
    let w = Fake::new();
    let mut s = left_alone(&w, 0, 600);
    w.advance(5 * MIN);
    step(&mut s, Input::Event(Ev::Resumed(Timeout::LockIdle)), &w);
    assert!(wait(&mut s, &w, 120 * MIN).is_empty());
    step(&mut s, Input::Event(Ev::Idled(Timeout::LockIdle)), &w);
    assert!(wait(&mut s, &w, 9 * MIN).is_empty());
    assert_eq!(wait(&mut s, &w, MIN), WARNS);
}

#[test]
fn plugged_in_before_the_time_it_has_the_longer_one_from_the_last_touch() {
    let mut w = Fake::new();
    w.battery = true;
    let mut s = left_alone(&w, 600, 1800);
    let touched = w.now();
    w.advance(5 * MIN);
    assert!(plug(&mut s, &mut w, false).is_empty());
    assert_eq!(s.nap_at(), Some(touched + 30 * MIN - SLEEP_WARNING));
    // And back: the shorter one, from the same touch.
    w.advance(MIN);
    plug(&mut s, &mut w, true);
    assert_eq!(s.nap_at(), Some(touched + 10 * MIN - SLEEP_WARNING));
}

#[test]
fn plugged_in_during_the_warning_the_screen_comes_back() {
    let mut w = Fake::new();
    w.battery = true;
    let mut s = left_alone(&w, 600, 0);
    assert_eq!(wait(&mut s, &w, 10 * MIN - SLEEP_WARNING), WARNS);
    assert_eq!(plug(&mut s, &mut w, false), COMES_BACK);
    assert!(wait(&mut s, &w, 600 * MIN).is_empty());
}

#[test]
fn unplugged_at_the_time_or_hours_after_it_warns_and_sleeps() {
    for after in [10 * MIN, 180 * MIN] {
        let mut w = Fake::new();
        let mut s = left_alone(&w, 600, 0);
        assert!(wait(&mut s, &w, after).is_empty());
        assert!(plug(&mut s, &mut w, true).is_empty());
        assert!(s.deadline() <= w.now());
        assert_eq!(wait(&mut s, &w, Duration::ZERO), WARNS);
        assert_eq!(wait(&mut s, &w, SLEEP_WARNING), [Effect::Suspend]);
    }
}

#[test]
fn plugged_in_after_it_slept_it_counts_from_the_wake() {
    let mut w = Fake::new();
    w.battery = true;
    let mut s = left_alone(&w, 600, 1200);
    wait(&mut s, &w, 10 * MIN - SLEEP_WARNING);
    assert_eq!(wait(&mut s, &w, SLEEP_WARNING), [Effect::Suspend]);
    step(&mut s, Input::Event(Ev::Sleep(true)), &w);
    step(&mut s, Input::Event(Ev::Sleep(false)), &w);
    assert_eq!(s.nap_at(), None);
    plug(&mut s, &mut w, false);
    assert_eq!(s.nap_at(), Some(w.now() + 20 * MIN - SLEEP_WARNING));
}

/// The kernel says nothing on some computers.
#[test]
fn a_charger_that_nobody_announced_counts_when_the_time_is_up() {
    let mut w = Fake::new();
    w.battery = true;
    let mut s = left_alone(&w, 600, 0);
    w.battery = false;
    assert!(wait(&mut s, &w, 60 * MIN).is_empty());
}

#[test]
fn a_login_from_outside_keeps_it_awake_while_plugged_in_only() {
    let mut w = Fake::new();
    w.remote_login = true;
    let mut s = left_alone(&w, 600, 600);
    assert!(wait(&mut s, &w, 30 * MIN).is_empty());
    // Gone: it does not wait for a touch.
    w.remote_login = false;
    assert_eq!(wait(&mut s, &w, SLEEP_RETRY), WARNS);
    // One that comes during the warning counts too.
    w.remote_login = true;
    assert_eq!(wait(&mut s, &w, SLEEP_WARNING), COMES_BACK);

    w.battery = true;
    let mut s = left_alone(&w, 600, 600);
    wait(&mut s, &w, 10 * MIN - SLEEP_WARNING);
    assert_eq!(wait(&mut s, &w, SLEEP_WARNING), [Effect::Suspend]);
}

#[test]
fn stay_awake_and_another_user_at_the_screen_keep_it_awake() {
    let mut w = Fake::new();
    w.no_sleep = true;
    let mut s = left_alone(&w, 0, 600);
    assert!(wait(&mut s, &w, 60 * MIN).is_empty());

    w.no_sleep = false;
    let mut s = left_alone(&w, 0, 600);
    s.session_active = false;
    assert!(wait(&mut s, &w, 60 * MIN).is_empty());
}

/// It is dark enough, and a light screen would show what was locked away.
#[test]
fn a_screen_that_is_off_stays_off_for_the_warning() {
    let w = Fake::new();
    let mut s = left_alone(&w, 0, 600);
    s.blanked = true;
    assert!(wait(&mut s, &w, 10 * MIN - SLEEP_WARNING).is_empty());
    assert_eq!(wait(&mut s, &w, SLEEP_WARNING), [Effect::Suspend]);
}

#[test]
fn an_edit_of_the_time_counts_from_the_last_touch() {
    let w = Fake::new();
    let mut s = left_alone(&w, 1200, 0);
    w.advance(5 * MIN);
    let edit = Idle {
        suspend_after_ac_s: 900,
        ..s.saved
    };
    let out = step(
        &mut s,
        Input::Settings {
            reload: Some(edit),
            minute: 12 * 60,
            next_check: None,
        },
        &w,
    );
    assert_eq!(out, [Effect::Retime(edit)]);
    assert_eq!(s.nap_at(), Some(w.now() + 10 * MIN - SLEEP_WARNING));
}

/// A locker that dies again and again is waited for between two tries, and
/// whoever locks in that time must not wait too.
#[test]
fn a_lock_request_hurries_the_locker_that_is_starting() {
    let w = Fake::new();
    let mut s = state(&w);
    step(&mut s, Input::Event(Ev::Idled(Timeout::Lock)), &w);
    step(&mut s, Input::Event(Ev::LockerCrashed), &w);
    let again = step(&mut s, Input::Event(Ev::SessionActive(false)), &w);
    assert!(again.contains(&Effect::HurryLocker), "{again:?}");
    let away = step(
        &mut s,
        Input::Presence(vec![PresenceEvent::Changed(false)]),
        &w,
    );
    assert!(away.contains(&Effect::HurryLocker), "{away:?}");
    step(&mut s, Input::Event(Ev::LockerUp), &w);
    let locked = step(&mut s, Input::Event(Ev::SessionActive(false)), &w);
    assert!(!locked.contains(&Effect::HurryLocker), "{locked:?}");
}
