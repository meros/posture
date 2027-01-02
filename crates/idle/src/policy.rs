//! The idle manager's rules, as a reducer: [`step`] takes the state and one
//! thing that happened, and returns what the outputs, logind, the locker and
//! the wayland thread have to be told. Nothing in here touches a device, a
//! socket or the clock; [`World`] is the one window onto the machine, so the
//! security invariant in the crate docs (never blank an unlocked session) is
//! something a test can hold the rules to.
//!
//! The run loop in `lib.rs` is the only caller. It keeps the order a pass has
//! always had: drain presence, run the settings check, sleep until the next
//! event or deadline, fire the deadlines, then handle the event.

use std::time::{Duration, Instant};

use posture_base_core::lock_proto::{EXIT_NO_PAM, EXIT_UNAVAILABLE, EXIT_UNLOCKED, RECOVER_REASON};
use posture_model::store::Idle;
use posture_system::presence::Event as PresenceEvent;

use crate::Ev;
use crate::backlight::Light;
use crate::outputs::Power;
use crate::wayland::{LOCK_IDLE, Timeout};

/// How long to wait for the locker before releasing the sleep inhibitor
/// anyway. Suspend must not hang on a locker that fails to start.
///
/// 4 s rather than 3: the compositor now defers `locked` until the lock
/// screen is fully opaque and that frame has been presented, which adds the
/// entrance to the path this deadline bounds. The sleep path suppresses the
/// cross-fade entirely (locker.rs), so in practice it pays none of that, but
/// the deadline has to survive the case where it does. logind's
/// InhibitDelayMaxSec is 5 s, so this still leaves room for the release round
/// trip.
pub(crate) const SLEEP_RELEASE_MAX: Duration = Duration::from_secs(4);

/// How long unlocks stay held without a resume. logind always says when the
/// machine is awake again, unless it restarted in between, and then nothing
/// else would ever let the user back in. Counted on a clock that stands still
/// while the machine sleeps, so a long sleep does not use it up.
pub(crate) const HOLD_MAX: Duration = Duration::from_secs(30);

/// How long the sensor has to say "gone" before the walk-away lock believes
/// it. It reads 0 for a moment with someone sitting still in front of it: of
/// 350 departures it reported in two weeks, 14 were over within 2 s.
const AWAY_HOLD: Duration = Duration::from_secs(3);

/// How long the machine has to be left alone, no input and no unlock, before
/// a departure locks it. Hands on the keyboard are better evidence than the
/// sensor, which said "gone" for ten seconds after a fingerprint had matched
/// (2026-12-24), and locked a session five seconds after its unlock.
const AWAY_QUIET: Duration = Duration::from_secs(10);

/// How long the screen is dim before the computer sleeps by itself.
const SLEEP_WARNING: Duration = Duration::from_secs(30);

/// When to ask again after a login from outside kept the computer awake.
const SLEEP_RETRY: Duration = Duration::from_secs(60);

/// The way to the sleep that comes from leaving the computer alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nap {
    /// Time passes ([`State::sleep_due`]).
    Counting,
    /// The warning is on, and the computer sleeps at `at`. `dimmed` when the
    /// warning is what dimmed the screen.
    Warned { at: Instant, dimmed: bool },
    /// Something that can end by itself kept it awake: look again then.
    Held(Instant),
    /// Slept, or kept awake. Nothing more until somebody is here again or
    /// the charger comes or goes.
    Done,
}

/// What the rules read from the machine, at the moment they read it.
pub(crate) trait World {
    fn now(&self) -> Instant;
    /// A battery exists and nothing is charging it. There is no "on AC"
    /// beside it: a desktop PC lists no supply at all, so its answer would
    /// be no.
    fn on_battery(&self) -> bool;
    /// The No Lock switch is armed.
    fn no_lock(&self) -> bool;
    /// The No Sleep switch is armed.
    fn no_sleep(&self) -> bool;
    /// A compositor idle inhibitor is up.
    fn idle_inhibited(&self) -> bool;
    /// Somebody is logged in from another computer.
    fn remote_login(&self) -> bool;
}

/// What a step asks of the world, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Power(&'static str, Power),
    PowerBrightness(&'static str, Power, Light),
    Brightness(&'static str, Light),
    /// Start a supervised locker for this reason.
    StartLocker(&'static str),
    /// The locker that is being started is needed now ([`super::locker::hurry`]).
    HurryLocker,
    /// Warm the next locker.
    Prewarm,
    /// Tell the locker to accept no unlock (`true`), or that unlocks count
    /// again. Applies to a locker started later too.
    HoldUnlock(bool),
    ReleaseSleepInhibitor,
    SetLockedHint(bool),
    /// Re-arm the wayland thread's timers for this tier set.
    Retime(Idle),
    /// `systemctl suspend`.
    Suspend,
    /// A source died: exit(1).
    Exit,
}

/// One thing a pass of the run loop hands the rules.
pub(crate) enum Input {
    /// Every presence event queued since the last pass. Taken as one batch,
    /// because only where the sensor settled is an edge.
    Presence(Vec<PresenceEvent>),
    /// The settings check is due. `reload` is the file, read again when it
    /// was written; `minute` the local minute of day; `next_check` the next
    /// minute boundary when this check was due by the clock.
    Settings {
        reload: Option<Idle>,
        minute: u16,
        next_check: Option<Instant>,
    },
    /// The loop woke: fire whatever deadline has passed.
    Deadlines,
    Event(Ev),
}

pub(crate) struct State {
    /// The tiers as the file has them.
    pub saved: Idle,
    /// The tiers in force this minute: `saved`, or the night window's.
    pub cfg: Idle,
    pub settings_changed: bool,
    pub next_settings_check: Instant,
    pub locker_active: bool,
    /// True only between the compositor's lock confirmation (LockerUp) and
    /// LockerGone. locker_active alone means "a launch is in flight".
    pub locker_confirmed: bool,
    /// The locker accepted an unlock and has not exited yet. Its lock is
    /// still up, but nothing may count on it.
    pub locker_leaving: bool,
    /// The locker promised to accept no unlock until it is freed.
    pub locker_held: bool,
    /// A lock was asked for while the locker was leaving: start this one when
    /// it is gone.
    pub relock: Option<&'static str>,
    /// Some(_) from PrepareForSleep(true) to PrepareForSleep(false), while
    /// unlocks are held; the instant is where that is given up (`HOLD_MAX`).
    pub sleeping: Option<Instant>,
    /// Deadline for releasing the sleep inhibitor while a locker launch is in
    /// flight. Some(_) means PrepareForSleep(true) arrived and we still hold
    /// the inhibitor.
    pub sleep_release: Option<Instant>,
    /// When the locked, idle session's backlight should fade to `dim_level`.
    /// Some(_) only while locked AND idle AND neither dimmed nor blanked; any
    /// input or unlock clears it. See `lock_dim_deadline`.
    pub lock_dim_at: Option<Instant>,
    /// When the locked, idle session's outputs should go off. Some(_) only
    /// while locked AND idle; any input clears it. See `blank_deadline`.
    pub blank_at: Option<Instant>,
    /// True after these rules powered the outputs off, until they power them
    /// back on. Kept across an abnormal locker exit so the next keypress
    /// still rescues a dark screen without spamming `output * power on` on
    /// every 2 s pause while unlocked.
    pub blanked: bool,
    /// The power source as last read, for the blank tier and the sleep. Read
    /// again at every arm and on the minute check: a minute's lag on an
    /// unplug that was not announced costs at most a minute.
    pub battery: bool,
    /// Why the current locker was started ("idle" | "manual" | "sleep" |
    /// "switch"); decides whether LockerUp blanks the outputs.
    pub lock_reason: &'static str,
    /// Mirrors the logind session Active property.
    pub session_active: bool,
    /// True only while the dim tier's 10% is on the screen, so the resume
    /// restores brightness it actually took away.
    pub dimmed: bool,
    /// Mirrors the sensor, for the tiers that ask whether anyone is here.
    /// None until the first reading lands.
    pub present: Option<bool>,
    /// When the sensor said the user left, until that locks the session or
    /// turns out wrong. One departure is one lock at most.
    pub away_since: Option<Instant>,
    /// Input within the last `LOCK_IDLE`, as the compositor tells it.
    pub input_active: bool,
    /// The last sign of someone at the machine: the end of input, or an
    /// unlock (a fingerprint or a face is no input to the compositor).
    pub last_input: Option<Instant>,
    pub nap: Nap,
}

impl State {
    pub fn new(saved: Idle, cfg: Idle, next_settings_check: Instant, battery: bool) -> Self {
        Self {
            saved,
            cfg,
            settings_changed: false,
            next_settings_check,
            locker_active: false,
            locker_confirmed: false,
            locker_leaving: false,
            locker_held: false,
            relock: None,
            sleeping: None,
            sleep_release: None,
            lock_dim_at: None,
            blank_at: None,
            blanked: false,
            battery,
            lock_reason: "manual",
            session_active: true,
            dimmed: false,
            present: None,
            away_since: None,
            input_active: false,
            last_input: None,
            nap: Nap::Counting,
        }
    }

    /// When the computer has been left alone for long enough to sleep, as
    /// the power source is now. `None` is never, and while somebody types or
    /// something holds idle off: both look the same here.
    fn sleep_due(&self) -> Option<Instant> {
        let secs = self.cfg.suspend_after_on(self.battery);
        if secs == 0 || self.input_active {
            return None;
        }
        Some(self.last_input? + Duration::from_secs(u64::from(secs)))
    }

    /// When the way to sleep goes on.
    fn nap_at(&self) -> Option<Instant> {
        let due = self.sleep_due()?;
        match self.nap {
            Nap::Counting => Some(due.checked_sub(SLEEP_WARNING).unwrap_or(due)),
            Nap::Warned { at, .. } | Nap::Held(at) => Some(at),
            Nap::Done => None,
        }
    }

    /// When the departure under way locks the session. `None` while there is
    /// none, or while input says otherwise: the end of input sets the time.
    fn away_lock_at(&self) -> Option<Instant> {
        let held = self.away_since? + AWAY_HOLD;
        if self.input_active {
            return None;
        }
        Some(self.last_input.map_or(held, |t| held.max(t + AWAY_QUIET)))
    }

    /// Whether the settings check runs this pass.
    pub fn settings_due(&self, now: Instant) -> bool {
        self.settings_changed || now >= self.next_settings_check
    }

    /// The nearest deadline the loop has to wake for.
    pub fn deadline(&self) -> Instant {
        [
            Some(self.next_settings_check),
            self.sleep_release,
            self.sleeping,
            self.lock_dim_at,
            self.blank_at,
            self.away_lock_at(),
            self.nap_at(),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(self.next_settings_check)
    }
}

/// When the locked, idle session's outputs should go off, counted from now.
///
/// The blank deadline is the ONLY thing that blanks the screen. Blanking used
/// to be tangled into three separate paths: a 600 ms deferred blank after any
/// idle or presence lock, a 30 s re-blank tier after input while locked, and
/// the pre-suspend blank. Two of those meant that locking for any reason, or
/// glancing at the machine and looking away, put the panel out within a
/// second, and the lock screen was effectively never visible.
///
/// Now: lock and blank are unrelated. Locking leaves the screen lit. The
/// outputs go off only after `blank_after_s` of continuous idle time *while
/// locked*, and any input resets it. The suspend path still blanks, because
/// that is the machine powering down rather than an idle policy. `None` is
/// the setting's "never": the lock screen stays lit until something else
/// turns it off.
///
/// On battery the tier is the shorter of the two settings
/// (`Idle::blank_after_on`). The power source is read by the caller at arm
/// time and again on the minute check, so unplugging while locked shortens a
/// countdown already running.
fn blank_deadline(
    cfg: &Idle,
    on_battery: bool,
    now: Instant,
    elapsed: Duration,
) -> Option<Instant> {
    let secs = cfg.blank_after_on(on_battery);
    (secs > 0).then(|| now + Duration::from_secs(u64::from(secs)).saturating_sub(elapsed))
}

/// When the locked, idle session's backlight should dim to `dim_level`,
/// counted from `now` minus whatever idle time (`elapsed`) already passed
/// before `Idled(LockIdle)` fired. `None` is the setting's "never".
fn lock_dim_deadline(cfg: &Idle, now: Instant, elapsed: Duration) -> Option<Instant> {
    let secs = cfg.lock_dim_after_s;
    (secs > 0).then(|| now + Duration::from_secs(u64::from(secs)).saturating_sub(elapsed))
}

fn lock_dim_label(cfg: &Idle) -> String {
    match cfg.lock_dim_after_s {
        0 => "never (setting)".to_string(),
        secs => format!("{secs}s"),
    }
}

/// The blank tier as the log lines say it: `300s (on battery)`, `900s`, or
/// the setting's never.
fn blank_label(cfg: &Idle, on_battery: bool) -> String {
    match cfg.blank_after_on(on_battery) {
        0 => "never (setting)".to_string(),
        secs if on_battery && secs != cfg.blank_after_s => format!("{secs}s (on battery)"),
        secs => format!("{secs}s"),
    }
}

pub(crate) fn step(s: &mut State, input: Input, w: &impl World) -> Vec<Effect> {
    let mut out = Vec::new();
    match input {
        Input::Presence(events) => presence(s, events, w, &mut out),
        Input::Settings {
            reload,
            minute,
            next_check,
        } => settings(s, reload, minute, next_check, w, &mut out),
        Input::Deadlines => deadlines(s, w, &mut out),
        Input::Event(ev) => event(s, ev, w, &mut out),
    }
    out
}

fn release_inhibitor(s: &mut State, out: &mut Vec<Effect>) {
    if s.sleep_release.take().is_some() {
        out.push(Effect::ReleaseSleepInhibitor);
    }
}

/// Let the machine sleep once the lock is real and nothing can end it.
fn release_if_safe(s: &mut State, out: &mut Vec<Effect>) {
    if s.locker_confirmed && s.locker_held && !s.locker_leaving {
        release_inhibitor(s, out);
    }
}

fn ensure_locked(s: &mut State, reason: &'static str, out: &mut Vec<Effect>) {
    if s.locker_active && s.locker_leaving {
        // The unlock came first, so this lock is still owed.
        if s.relock.is_none() {
            log::info!("lock: unlock under way — locking again after it ({reason})");
            s.relock = Some(reason);
            // Warm now: a sleep that waits for this has four seconds.
            out.push(Effect::Prewarm);
        }
        return;
    }
    if s.locker_active {
        log::info!("lock: locker already running — skip ({reason})");
        if !s.locker_confirmed {
            out.push(Effect::HurryLocker);
        }
        return;
    }
    s.locker_active = true;
    s.locker_confirmed = false;
    s.locker_held = false;
    s.lock_reason = reason;
    s.away_since = None;
    out.push(Effect::StartLocker(reason));
}

fn presence(s: &mut State, events: Vec<PresenceEvent>, w: &impl World, out: &mut Vec<Effect>) {
    let mut now_present = None;
    for event in events {
        match event {
            PresenceEvent::Changed(state) => {
                // Only a change in the settled state is an edge to act on;
                // the owner sends its opening reading too.
                if s.present != Some(state) {
                    s.present = Some(state);
                    now_present = Some(state);
                }
            }
            // Display only; the bar is what reads it.
            PresenceEvent::Attention(_) => {}
            // Not a departure, so nothing locks. But the last reading may
            // have been "present", which would hold off the idle lock for as
            // long as the sensor stays away: forget it.
            PresenceEvent::Gone => {
                log::info!("presence: sensor gone — idle timers decide");
                s.present = None;
                s.away_since = None;
                now_present = None;
            }
        }
    }
    let Some(now_present) = now_present else {
        return;
    };
    if now_present {
        log::info!("presence: user back — powering outputs on");
        // The mirror of the blank invariant. Blanking is dangerous without a
        // confirmed lock, so it is guarded; powering on never is, so this is
        // unconditional. Without it, returning to a blanked session leaves
        // you facing a dark screen until you touch something — and the
        // locker is by then already attempting face unlock behind it, so the
        // machine looks dead at exactly the moment it is working.
        //
        // Outputs only, no brightness restore. If the dim tier had faded the
        // screen it stays faded, which is still legible, and the existing
        // input-driven Resumed(Dim) path is what should own brightness —
        // presence is not input, and overriding a deliberate brightness
        // setting from a walk-past would be worse than a dim lock screen.
        //
        // Presence is not input, so it does not *disarm* the blank deadline
        // — but it does light the screen, so it must arm one. Without this, a
        // walk-past after the deadline had already fired would power the
        // panel on with nothing left to turn it off again, and the lock
        // screen would sit lit until someone touched a key.
        s.blanked = false;
        s.away_since = None;
        if s.locker_confirmed {
            s.battery = w.on_battery();
            s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), Duration::ZERO);
            if !s.dimmed && s.lock_dim_at.is_none() {
                s.lock_dim_at = lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO);
            }
        }
        out.push(Effect::Power("presence.back", Power::On));
    } else if s.locker_active && !s.locker_leaving {
        if s.locker_confirmed {
            log::info!("presence: user gone — already locked");
        } else {
            log::info!("presence: user gone — the lock is still starting");
            out.push(Effect::HurryLocker);
        }
    } else if walk_away_locks(s, w) {
        log::info!("presence: user gone — locking once that holds and nobody touches anything");
        s.away_since = Some(w.now());
    }
}

/// Whether a departure locks the session, and why not. Asked when the sensor
/// reports it and again when it would lock.
fn walk_away_locks(s: &State, w: &impl World) -> bool {
    let why = if !s.cfg.walk_away_lock {
        "walk-away lock off (setting)"
    } else if w.no_lock() {
        "No Lock armed"
    } else if w.idle_inhibited() {
        // Absence is the one tier the compositor cannot suppress for us. The
        // timeout tiers ride ext-idle-notify, which honours idle inhibitors
        // on its own (wayland.rs), so a video player or a hand-set
        // `inhibit_idle` already holds them off; walking away is not idle,
        // so this path has to ask. One IPC round trip, twice a departure
        // rather than on the tick.
        "idle inhibited"
    } else {
        return true;
    };
    log::info!("presence: user gone — {why}, not locking");
    false
}

/// The settings file (an event) and the clock (each minute boundary). An
/// edit is reloaded whole, and the night window is resolved on every check,
/// so one comparison covers both causes: an edit in the pane, and the window
/// opening or closing. The blank duration and the dim level are read from
/// `cfg` at fire time, so they need no re-arm at all.
fn settings(
    s: &mut State,
    reload: Option<Idle>,
    minute: u16,
    next_check: Option<Instant>,
    w: &impl World,
    out: &mut Vec<Effect>,
) {
    if let Some(next) = next_check {
        s.next_settings_check = next;
    }
    let reloaded = std::mem::take(&mut s.settings_changed);
    if let Some(saved) = reload {
        s.saved = saved;
    }
    let fresh = s.saved.resolve(minute);
    let was_battery = std::mem::replace(&mut s.battery, w.on_battery());
    if s.battery != was_battery {
        log::info!(
            "idle: {} — screen off {}",
            if s.battery { "on battery" } else { "on AC" },
            blank_label(&fresh, s.battery)
        );
    }
    let old_lock_dim = s.cfg.lock_dim_after_s;
    let old_suspend = s.cfg.suspend_after_on(was_battery);
    let cfg_changed = fresh != s.cfg;
    let tier_changed = cfg_changed || s.battery != was_battery;
    if cfg_changed {
        log::info!(
            "idle: {} — dim {}s to {}%, lock {}s, lock dim {}s, blank {}s, suspend {}s on battery and {}s plugged in (0 is never)",
            if reloaded {
                "settings changed"
            } else if s.saved.in_night(minute) {
                "night window open"
            } else {
                "night window closed"
            },
            fresh.dim_after_s,
            fresh.dim_level,
            fresh.lock_after_s,
            fresh.lock_dim_after_s,
            fresh.blank_after_s,
            fresh.suspend_after_s,
            fresh.suspend_after_ac_s
        );
        s.cfg = fresh;
        out.push(Effect::Retime(s.cfg));
    }
    if s.battery != was_battery || s.cfg.suspend_after_on(s.battery) != old_suspend {
        count_to_sleep(s, out);
    }
    // A blank already counting down was armed against the old tier, or the
    // old power source. Shorten it to the new one, never extend it: the
    // window's job, and the battery tier's, is to put the screen out sooner,
    // and a locked screen that stays lit past the new deadline because the
    // window opened one second too late is the bug this avoids. Plugging in
    // therefore leaves a shorter countdown alone. `None` from the new tier is
    // "never", which disarms.
    if tier_changed && let Some(at) = s.blank_at {
        s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), Duration::ZERO)
            .map(|fresh_at| at.min(fresh_at));
    }
    if cfg_changed {
        if let Some(at) = s.lock_dim_at {
            s.lock_dim_at =
                lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO).map(|fresh_at| at.min(fresh_at));
        } else if old_lock_dim == 0
            && s.cfg.lock_dim_after_s > 0
            && s.locker_confirmed
            && !s.dimmed
            && !s.blanked
        {
            s.lock_dim_at = lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO);
        }
    }
}

/// Deadlines fire on every pass, event traffic or not.
fn deadlines(s: &mut State, w: &impl World, out: &mut Vec<Effect>) {
    if s.away_lock_at().is_some_and(|d| w.now() >= d) {
        s.away_since = None;
        if walk_away_locks(s, w) {
            log::info!("presence: still gone — locking");
            ensure_locked(s, "presence", out);
        }
    }
    if s.sleep_release.is_some_and(|d| w.now() >= d) {
        log::warn!(
            "before-sleep: no lock to rely on after {SLEEP_RELEASE_MAX:?} — releasing inhibitor anyway"
        );
        // Whatever is on the panel is not a locked screen, and with the
        // cross-fade it may be a half-dissolved one. Blank before releasing,
        // so the last frame scanned out — the one still on the panel at
        // resume, before the compositor repaints — is nothing.
        s.blanked = true;
        s.lock_dim_at = None;
        out.push(Effect::Power("before-sleep.timeout", Power::Off));
        release_inhibitor(s, out);
    }
    if s.sleeping.is_some_and(|d| w.now() >= d) {
        log::warn!("before-sleep: no resume after {HOLD_MAX:?} awake — accepting unlocks again");
        s.sleeping = None;
        s.locker_held = false;
        out.push(Effect::HoldUnlock(false));
    }
    if s.blank_at.is_some_and(|d| w.now() >= d) {
        s.blank_at = None;
        // Gates checked at fire time, not at arm time: the lock must still be
        // confirmed (the security invariant — never blank an unlocked
        // session; a crash relaunch keeps the compositor lock held, so
        // confirmed stays true through the gap) and the session must still be
        // on the seat, since a switch-away lock leaves our idle timers
        // running on a VT we no longer own.
        if s.locker_confirmed && s.session_active {
            s.blanked = true;
            s.lock_dim_at = None;
            log::info!(
                "lock.blank: {} idle while locked",
                blank_label(&s.cfg, s.battery)
            );
            out.push(Effect::Power("lock.blank", Power::Off));
        } else {
            log::info!("lock.blank: skipped (session inactive or locker gone)");
        }
    }
    // Checked after `blank_at` so a clock jump past both tiers powers the
    // panel off directly without pointlessly adjusting brightness first.
    if s.lock_dim_at.is_some_and(|d| w.now() >= d) {
        s.lock_dim_at = None;
        if s.locker_confirmed && s.session_active && !s.dimmed && !s.blanked {
            s.dimmed = true;
            log::info!(
                "lock.dim: {}s idle while locked — {}%",
                s.cfg.lock_dim_after_s,
                s.cfg.dim_level
            );
            out.push(Effect::Brightness("lock.dim", Light::Dim(s.cfg.dim_level)));
        } else {
            log::info!("lock.dim: skipped (session inactive, locker gone, dimmed or blanked)");
        }
    }
    nap(s, w, out);
}

/// Count to the sleep from the start, and take a warning back.
fn count_to_sleep(s: &mut State, out: &mut Vec<Effect>) {
    if let Nap::Warned { dimmed, .. } = s.nap {
        log::info!("idle.suspend: called off");
        if dimmed && std::mem::take(&mut s.dimmed) {
            out.push(Effect::Brightness("idle.suspend.off", Light::Restore));
        }
    }
    s.nap = Nap::Counting;
}

/// The computer sleeps when nobody has touched it for the time that the power
/// source has, and the screen dims for the last [`SLEEP_WARNING`] of it. A
/// charger that comes or goes changes the time and not where it counts from,
/// so unplugging can find the time over: then the warning starts there.
fn nap(s: &mut State, w: &impl World, out: &mut Vec<Effect>) {
    let passed = |s: &State| s.nap_at().is_some_and(|at| w.now() >= at);
    if !passed(s) {
        return;
    }
    // Nobody may have said that the charger went.
    let battery = w.on_battery();
    if battery != s.battery {
        s.battery = battery;
        count_to_sleep(s, out);
        if !passed(s) {
            return;
        }
    }
    let awake = if !s.session_active {
        // Never suspend from an inactive session: our idle timers keep
        // advancing after a VT switch, so an unguarded suspend would sleep
        // the whole machine out from under the user who is actively on
        // another VT.
        Some(("session inactive", Nap::Done))
    } else if w.no_sleep() {
        // No Sleep's inhibitor covers logind's *lid* handling, and this tier
        // is not logind's. Without this the second path wins anyway: shut the
        // lid on battery, and twenty minutes later the machine this switch
        // exists to keep awake suspends itself.
        Some(("No Sleep armed", Nap::Done))
    } else if !battery && w.remote_login() {
        Some((
            "somebody is logged in from outside",
            Nap::Held(w.now() + SLEEP_RETRY),
        ))
    } else {
        None
    };
    if let Some((why, next)) = awake {
        log::info!("idle.suspend: {why} — skip");
        count_to_sleep(s, out);
        s.nap = next;
        return;
    }
    if let Nap::Warned { .. } = s.nap {
        log::info!(
            "idle.suspend: {}s idle {}",
            s.cfg.suspend_after_on(battery),
            if battery { "on battery" } else { "plugged in" }
        );
        s.nap = Nap::Done;
        out.push(Effect::Suspend);
        return;
    }
    let at = (w.now() + SLEEP_WARNING).max(s.sleep_due().unwrap_or(w.now()));
    log::info!("idle.suspend: in {}s", (at - w.now()).as_secs());
    let dimmed = !s.dimmed && !s.blanked;
    if dimmed {
        s.dimmed = true;
        s.lock_dim_at = None;
        out.push(Effect::Brightness(
            "idle.suspend.warning",
            Light::Dim(s.cfg.dim_level),
        ));
    }
    s.nap = Nap::Warned { at, dimmed };
}

fn event(s: &mut State, ev: Ev, w: &impl World, out: &mut Vec<Effect>) {
    match ev {
        Ev::Idled(Timeout::Dim) => {
            // Dimming is the first step toward the lock, so No Lock owns it:
            // a screen that fades while you read it is the same complaint as
            // one that locks while you read it.
            if w.no_lock() {
                log::info!("idle.dim: skip (No Lock)");
            } else if s.dimmed || s.blanked {
                log::info!("idle.dim: skip (already dimmed or blanked)");
            } else {
                s.dimmed = true;
                s.lock_dim_at = None;
                log::info!(
                    "idle.dim: {}s idle — {}%",
                    s.cfg.dim_after_s,
                    s.cfg.dim_level
                );
                out.push(Effect::Brightness("idle.dim", Light::Dim(s.cfg.dim_level)));
            }
        }
        // Restore only what this tier faded. The resume fires whether or not
        // the dim did.
        Ev::Resumed(Timeout::Dim) => {
            if std::mem::take(&mut s.dimmed) {
                out.push(Effect::Brightness("idle.dim.resume", Light::Restore));
            }
        }

        Ev::Idled(Timeout::Lock) => {
            // Sitting still is not being away. While the sensor sees someone
            // the 300 s tier is suppressed and the absence path owns locking
            // instead; nothing re-arms this tier until input resumes, which
            // is the intent. With the walk-away lock off nothing would lock
            // after the departure, so then the timer alone decides.
            if w.no_lock() {
                log::info!("idle.lock: skip (No Lock)");
            } else if s.cfg.walk_away_lock && s.present == Some(true) {
                log::info!("idle.lock: skip (present)");
            } else {
                log::info!("idle.lock: {}s idle — fire", s.cfg.lock_after_s);
                ensure_locked(s, "idle", out);
            }
        }
        Ev::Resumed(Timeout::Lock) => {}

        // Input stopped while locked: start counting toward the locked dim
        // and the blank, subtracting `LOCK_IDLE` so the detector's own wait
        // is not double-counted.
        Ev::Idled(Timeout::LockIdle) => {
            s.input_active = false;
            s.last_input = w.now().checked_sub(LOCK_IDLE);
            if s.locker_confirmed && !s.blanked {
                s.battery = w.on_battery();
                s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), LOCK_IDLE);
                match s.blank_at {
                    Some(_) => {
                        log::info!("lock.blank: armed for {}", blank_label(&s.cfg, s.battery))
                    }
                    None => log::info!("lock.blank: never (setting)"),
                }
                if !s.dimmed {
                    s.lock_dim_at = lock_dim_deadline(&s.cfg, w.now(), LOCK_IDLE);
                    match s.lock_dim_at {
                        Some(_) => log::info!("lock.dim: armed for {}", lock_dim_label(&s.cfg)),
                        None => log::info!("lock.dim: never (setting)"),
                    }
                }
            }
        }
        // Input resumed: cancel any pending locked dim/blank, restore
        // brightness if dimmed, and re-power outputs while locked (or if
        // outputs were left blanked after a locker died). Silent while
        // unlocked and already lit, since `LockIdle` fires after every 2 s
        // pause.
        Ev::Resumed(Timeout::LockIdle) => {
            s.input_active = true;
            // The screen comes back below.
            s.nap = Nap::Counting;
            if s.blank_at.take().is_some() {
                log::info!("lock.blank: disarmed (input)");
            }
            if s.lock_dim_at.take().is_some() {
                log::info!("lock.dim: disarmed (input)");
            }
            let need_power = s.locker_confirmed || s.blanked;
            let need_brightness = std::mem::take(&mut s.dimmed);
            if need_power {
                s.blanked = false;
            }
            match (need_power, need_brightness) {
                (true, true) => out.push(Effect::PowerBrightness(
                    "idle.lock-idle.resume",
                    Power::On,
                    Light::Restore,
                )),
                (true, false) => out.push(Effect::Power("idle.lock-idle.resume", Power::On)),
                (false, true) => {
                    out.push(Effect::Brightness("idle.lock-idle.resume", Light::Restore))
                }
                (false, false) => {}
            }
        }

        Ev::Sleep(true) => {
            log::info!("before-sleep: fire");
            s.sleeping = Some(w.now() + HOLD_MAX);
            s.sleep_release = Some(w.now() + SLEEP_RELEASE_MAX);
            // Hold the inhibitor until the lock is confirmed (LockerUp) and
            // the locker has promised to keep it (LockerHeld). Releasing on a
            // mere spawn is how a suspend freeze once caught the locker
            // mid-startup and slept the machine unlocked. Releasing on a
            // confirmed lock alone did the same when an unlock had just been
            // accepted, or was accepted before the machine froze.
            s.locker_held = false;
            out.push(Effect::HoldUnlock(true));
            if !s.locker_confirmed || s.locker_leaving {
                ensure_locked(s, "sleep", out);
            }
        }
        Ev::Sleep(false) => {
            // logind.rs re-takes the inhibitor itself on resume.
            s.sleeping = None;
            s.sleep_release = None;
            s.locker_held = false;
            out.push(Effect::HoldUnlock(false));
            s.dimmed = false;
            s.blanked = false;
            // Somebody woke it, so the time counts from here. When it went to
            // sleep by itself it does so again only after a touch, or when
            // the charger comes or goes.
            s.last_input = Some(w.now());
            if s.nap != Nap::Done {
                s.nap = Nap::Counting;
            }
            if s.locker_confirmed {
                s.battery = w.on_battery();
                s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), Duration::ZERO);
                s.lock_dim_at = lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO);
            }
            out.push(Effect::PowerBrightness(
                "after-resume",
                Power::On,
                Light::Restore,
            ));
            if !s.locker_active {
                // Awake with no lock at all: the one for this sleep could not
                // be had. Late is better than never.
                log::warn!("after-resume: not locked — locking now");
                ensure_locked(s, "sleep", out);
            }
        }

        Ev::LockSignal => {
            log::info!("lock: signal");
            ensure_locked(s, "manual", out);
        }
        Ev::UnlockSignal => {
            log::info!("unlock: signal");
            s.blank_at = None;
            s.lock_dim_at = None;
            s.dimmed = false;
            s.blanked = false;
            out.push(Effect::PowerBrightness("unlock", Power::On, Light::Restore));
        }

        Ev::RecoverLock => {
            // Re-power outputs first: the dead locker may have left them
            // blanked, and the new lock surface needs a lit output to be
            // seen. Then lock with a reason that keeps the UI visible.
            s.dimmed = false;
            s.blanked = false;
            out.push(Effect::PowerBrightness(
                "recover",
                Power::On,
                Light::Restore,
            ));
            ensure_locked(s, RECOVER_REASON, out);
        }
        Ev::LockerUp => {
            s.locker_confirmed = true;
            if s.sleep_release.is_some() && !s.locker_leaving {
                // Suspend path: blank now. The machine is about to sleep and
                // the inhibitor must not wait on a timer. This is the one
                // blank that is not an idle policy.
                log::info!("lock: locker up — blanking outputs (sleep)");
                s.blank_at = None;
                s.lock_dim_at = None;
                s.blanked = true;
                out.push(Effect::Power("lock.blank", Power::Off));
            } else {
                // Every other lock reason, without exception, leaves the
                // screen lit. The lock screen is meant to be seen: it is
                // where face unlock reports what it is doing, and a panel
                // that goes dark a second after locking made that invisible.
                // Dimming and blanking wait for real idle time.
                s.battery = w.on_battery();
                s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), Duration::ZERO);
                s.lock_dim_at = if s.dimmed || s.blanked {
                    None
                } else {
                    lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO)
                };
                log::info!(
                    "lock: locker up ({}) — screen stays lit, dim {}, blank in {}",
                    s.lock_reason,
                    if s.dimmed {
                        "already dimmed".to_string()
                    } else {
                        format!("in {}", lock_dim_label(&s.cfg))
                    },
                    blank_label(&s.cfg, s.battery)
                );
            }
            // Record the lock in logind so a service restart can recover it
            // (see Ev::RecoverLock).
            out.push(Effect::SetLockedHint(true));
            release_if_safe(s, out);
        }
        Ev::LockerHeld => {
            if s.sleeping.is_some() {
                s.locker_held = true;
                release_if_safe(s, out);
            }
        }
        Ev::LockerUnlocking => {
            if s.locker_active {
                s.locker_leaving = true;
                if s.sleeping.is_some() {
                    ensure_locked(s, "sleep", out);
                }
            }
        }
        Ev::LockerCrashed => {
            // Its replacement is the lock a relock would have started.
            s.locker_leaving = false;
            s.locker_held = false;
            s.relock = None;
        }
        Ev::SessionActive(false) => {
            s.session_active = false;
            // Leaving the seat (fast user switch, bare VT change): lock the
            // abandoned session behind us. Idempotent when the switcher
            // script already sent Lock.
            ensure_locked(s, "switch", out);
        }
        Ev::SessionActive(true) => {
            s.session_active = true;
            s.last_input = Some(w.now());
            count_to_sleep(s, out);
            if s.locker_active {
                // Returning to a locked session: light the outputs so the
                // lock screen shows instead of a dead panel.
                s.dimmed = false;
                s.blanked = false;
                if s.locker_confirmed {
                    s.battery = w.on_battery();
                    s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), Duration::ZERO);
                    s.lock_dim_at = lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO);
                }
                out.push(Effect::PowerBrightness(
                    "switch.return",
                    Power::On,
                    Light::Restore,
                ));
            }
        }
        Ev::LockerGone { rc } => {
            s.locker_active = false;
            s.locker_confirmed = false;
            s.locker_leaving = false;
            s.locker_held = false;
            // An unlock on the way into sleep, or before a lock that was
            // asked for since: lock again. Not after a locker that could not
            // lock at all, which would only fail again; the resume retries.
            let relock = s
                .relock
                .take()
                .or(s.sleeping.map(|_| "sleep"))
                .filter(|_| rc == EXIT_UNLOCKED);
            // The lock episode is over, so the lock deadlines go with it.
            // The fire-time gate would refuse anyway, but leaving a live
            // deadline pointing at an unlocked session is the kind of state
            // that survives one refactor and blanks a desktop after the next.
            s.blank_at = None;
            s.lock_dim_at = None;
            if relock.is_none() {
                // Nothing is coming that suspend could wait for.
                release_inhibitor(s, out);
            }
            match rc {
                EXIT_UNLOCKED => {
                    log::info!("lock: clean unlock");
                    s.last_input = Some(w.now());
                    s.nap = Nap::Counting;
                    s.dimmed = false;
                    s.blanked = false;
                    out.push(Effect::SetLockedHint(false));
                    out.push(Effect::PowerBrightness("unlock", Power::On, Light::Restore));
                }
                EXIT_UNAVAILABLE => {
                    log::warn!("lock: lock unavailable (rc=2) — another locker or no protocol")
                }
                // The locker has told the desktop. Nothing here can lock in its
                // place, and the next reason to lock asks again.
                EXIT_NO_PAM => log::error!(
                    "lock: NOT LOCKED ({}) — the PAM service is missing",
                    s.lock_reason
                ),
                _ => log::error!("lock: locker never started (rc={rc}) — NOT blanking"),
            }
            // The outputs are lit above for this one too: the compositor
            // confirms a lock only once it is on the screen. It takes the
            // warmed locker, and the next is warmed when it is gone.
            if let Some(reason) = relock {
                log::info!("lock: locking again ({reason})");
                ensure_locked(s, reason, out);
                return;
            }
            // Arm the next one straight away, so the warm-up lands now rather
            // than on whoever locks next. rc=2 included: a lock that could
            // not be acquired says nothing about the next one.
            out.push(Effect::Prewarm);
        }

        Ev::Fatal(msg) => {
            log::error!("idle: fatal: {msg}");
            out.push(Effect::Exit);
        }
        // A cable is a visible event: the user is at the machine, or just
        // came to it. While locked, light the outputs and count the blank
        // again from now (`Resumed(LockIdle)` only fires on input, so
        // nothing else would re-arm it). The lock itself is untouched.
        Ev::PowerSource => {
            s.battery = w.on_battery();
            count_to_sleep(s, out);
            if s.locker_confirmed && s.session_active {
                log::info!(
                    "lock.blank: power source changed ({}) — lighting outputs",
                    if s.battery { "battery" } else { "AC" }
                );
                s.blanked = false;
                out.push(Effect::Power("power-source", Power::On));
                s.blank_at = blank_deadline(&s.cfg, s.battery, w.now(), Duration::ZERO);
                if !s.dimmed {
                    s.lock_dim_at = lock_dim_deadline(&s.cfg, w.now(), Duration::ZERO);
                }
            }
        }
        // Handled at the top of the next pass, with the clock.
        Ev::SettingsChanged => s.settings_changed = true,
        // The presence queue is drained at the top of the next pass.
        Ev::Wake => {}
    }
}

#[cfg(test)]
mod tests;
