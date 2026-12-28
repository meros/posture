//! The two savings that change the computer itself: the screen's brightness
//! and the power profile.
//!
//! What they were is kept in a file until it is put back, because the shell
//! can restart in the middle, and because both outlive a reboot. The file
//! holds what the battery saver set as well. If the computer has something
//! else when it is time to go back, somebody chose it meanwhile, and it stays.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use posture_model::store::BatterySaver;
use posture_system::{brightness, power};

const POWER_SAVER: &str = "power-saver";

/// How long until it looks again whether the idle manager is done dimming.
const AGAIN: Duration = Duration::from_secs(5);

/// The darkest the battery saver makes a screen, in percent of its most.
const FLOOR: u32 = 5;

/// What shall be in force.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Want {
    /// The brightness in percent of what it was; `None` is untouched.
    brightness: Option<u8>,
    power_saver: bool,
}

impl Want {
    pub(super) fn of(saver: &BatterySaver, on: bool) -> Want {
        Want {
            brightness: (on && saver.brightness < 100).then_some(saver.brightness),
            power_saver: on && saver.power_profile,
        }
    }
}

/// The way to the hardware, so that a test can bring its own.
pub(super) trait Machine {
    fn brightness(&self) -> Option<u32>;
    fn set_brightness(&self, percent: u32);
    /// The idle manager has the screen dim, and brings it back itself.
    fn dimmed_by_idle(&self) -> bool;
    /// The power profile, where a daemon lets it be set.
    fn profile(&self) -> Option<String>;
    fn set_profile(&self, profile: &str) -> bool;
}

pub(super) struct Computer;

impl Machine for Computer {
    fn brightness(&self) -> Option<u32> {
        brightness::read()
    }

    fn set_brightness(&self, percent: u32) {
        brightness::set_and_wait(percent);
    }

    fn dimmed_by_idle(&self) -> bool {
        // `posture_idle::outputs` keeps this file for as long as it dims.
        posture_base_core::paths::app_state_dir("dimmed").exists()
    }

    fn profile(&self) -> Option<String> {
        match power::read_profile() {
            power::Profile::Daemon {
                active, choices, ..
            } if choices.iter().any(|c| c == POWER_SAVER) => Some(active),
            _ => None,
        }
    }

    fn set_profile(&self, profile: &str) -> bool {
        power::set_profile(profile)
    }
}

/// A brightness that was cut and not put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Cut {
    before: u32,
    level: u32,
    /// The setting it was cut with.
    percent: u8,
}

impl Cut {
    /// The screen still has the level it was cut to. `brightnessctl` rounds
    /// to a whole percent, which can come back as its neighbour.
    fn holds(self, now: u32) -> bool {
        now.abs_diff(self.level) <= 1
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    brightness: Option<Cut>,
    /// The profile that was active before.
    #[serde(default)]
    profile: Option<String>,
}

pub(super) struct Levels<M> {
    machine: M,
    file: PathBuf,
    kept: Kept,
}

impl<M: Machine> Levels<M> {
    /// Reads what an earlier shell left in `file`.
    pub(super) fn new(machine: M, file: PathBuf) -> Self {
        let kept = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Levels {
            machine,
            file,
            kept,
        }
    }

    /// Bring the computer to `want`. Whether to ask again in a while.
    fn apply(&mut self, want: Want) -> bool {
        let before = self.kept.clone();
        self.profile(want.power_saver);
        let again = self.brightness(want.brightness);
        if self.kept != before {
            self.save();
        }
        again
    }

    fn profile(&mut self, saver: bool) {
        match (saver, self.kept.profile.take()) {
            // Set already; whatever it is now, somebody chose it since.
            (true, Some(kept)) => self.kept.profile = Some(kept),
            (true, None) => {
                if let Some(now) = self.machine.profile()
                    && now != POWER_SAVER
                    && self.machine.set_profile(POWER_SAVER)
                {
                    self.kept.profile = Some(now);
                }
            }
            (false, Some(kept)) => {
                if self.machine.profile().as_deref() == Some(POWER_SAVER) {
                    self.machine.set_profile(&kept);
                }
            }
            (false, None) => {}
        }
    }

    fn brightness(&mut self, want: Option<u8>) -> bool {
        let cut = self.kept.brightness;
        if want == cut.map(|c| c.percent) {
            return false;
        }
        // Two of us must not take each other's level for the person's.
        if self.machine.dimmed_by_idle() {
            return true;
        }
        let Some(now) = self.machine.brightness() else {
            self.kept.brightness = None;
            return false;
        };
        let ours = cut.is_none_or(|c| c.holds(now));
        let before = cut.map_or(now, |c| c.before);
        self.kept.brightness = want.map(|percent| {
            let level = (before * u32::from(percent) / 100).max(FLOOR).min(before);
            Cut {
                before,
                level: if ours { level } else { now },
                percent,
            }
        });
        let level = self.kept.brightness.map_or(before, |c| c.level);
        if ours && level != now {
            // Kept first: a crash between the two must not lose `before`.
            self.save();
            self.machine.set_brightness(level);
        }
        false
    }

    fn save(&self) {
        let saved = if self.kept == Kept::default() {
            match std::fs::remove_file(&self.file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            serde_json::to_vec(&self.kept)
                .map_err(std::io::Error::other)
                .and_then(|json| posture_base_core::fs::write_atomic(&self.file, json))
        };
        if let Err(e) = saved {
            log::warn!("battery saver: {}: {e}", self.file.display());
        }
    }
}

/// The thread: a test run hears every wish and leaves the computer alone.
/// Otherwise the newest wish wins, so a slider's drag is a few steps.
pub(super) fn serve<M: Machine>(rx: &Receiver<Want>, mut levels: Levels<M>) {
    if posture_system::systemd::dry_session() {
        while let Ok(want) = rx.recv() {
            log::info!("battery saver: dry session, not done: {want:?}");
        }
        return;
    }
    let Ok(mut want) = rx.recv() else { return };
    loop {
        while let Ok(newer) = rx.try_recv() {
            want = newer;
        }
        let next = if levels.apply(want) {
            rx.recv_timeout(AGAIN)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(newer) => want = newer,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    struct Parts {
        brightness: Cell<u32>,
        idle_dims: Cell<bool>,
        profile: RefCell<Option<String>>,
    }

    #[derive(Clone)]
    struct Fake(Rc<Parts>);

    impl Fake {
        fn new(brightness: u32, profile: Option<&str>) -> Fake {
            Fake(Rc::new(Parts {
                brightness: Cell::new(brightness),
                idle_dims: Cell::new(false),
                profile: RefCell::new(profile.map(str::to_string)),
            }))
        }
    }

    impl Machine for Fake {
        fn brightness(&self) -> Option<u32> {
            Some(self.0.brightness.get())
        }
        fn set_brightness(&self, percent: u32) {
            self.0.brightness.set(percent);
        }
        fn dimmed_by_idle(&self) -> bool {
            self.0.idle_dims.get()
        }
        fn profile(&self) -> Option<String> {
            self.0.profile.borrow().clone()
        }
        fn set_profile(&self, profile: &str) -> bool {
            *self.0.profile.borrow_mut() = Some(profile.to_string());
            true
        }
    }

    const NOTHING: Want = Want {
        brightness: None,
        power_saver: false,
    };

    fn save(percent: u8) -> Want {
        Want {
            brightness: Some(percent),
            power_saver: true,
        }
    }

    fn file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("posture-saver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn it_cuts_and_puts_back() {
        let (fake, file) = (Fake::new(80, Some("balanced")), file("round"));
        let mut levels = Levels::new(fake.clone(), file.clone());
        assert!(!levels.apply(save(50)));
        assert_eq!(fake.brightness(), Some(40));
        assert_eq!(fake.profile().as_deref(), Some(POWER_SAVER));
        // The slider moves: from what it was, not from what it is.
        levels.apply(save(75));
        assert_eq!(fake.brightness(), Some(60));
        // The shell restarts in between.
        let mut levels = Levels::new(fake.clone(), file.clone());
        levels.apply(save(75));
        assert_eq!(fake.brightness(), Some(60), "not cut twice");
        levels.apply(NOTHING);
        assert_eq!(fake.brightness(), Some(80));
        assert_eq!(fake.profile().as_deref(), Some("balanced"));
        assert!(!file.exists());
    }

    #[test]
    fn what_a_person_sets_meanwhile_stays() {
        let fake = Fake::new(80, Some("balanced"));
        let mut levels = Levels::new(fake.clone(), file("person"));
        levels.apply(save(50));
        fake.set_brightness(90);
        fake.set_profile("performance");
        levels.apply(save(50));
        assert_eq!(fake.brightness(), Some(90));
        levels.apply(NOTHING);
        assert_eq!(fake.brightness(), Some(90));
        assert_eq!(fake.profile().as_deref(), Some("performance"));
    }

    #[test]
    fn it_waits_for_the_idle_manager_to_bring_the_screen_back() {
        let fake = Fake::new(80, None);
        let mut levels = Levels::new(fake.clone(), file("idle"));
        levels.apply(save(50));
        fake.0.idle_dims.set(true);
        fake.set_brightness(10);
        assert!(levels.apply(NOTHING), "asks again");
        assert_eq!(fake.brightness(), Some(10));
        fake.0.idle_dims.set(false);
        fake.set_brightness(40);
        assert!(!levels.apply(NOTHING));
        assert_eq!(fake.brightness(), Some(80));
        assert_eq!(fake.profile(), None, "no daemon, no profile");
    }

    #[test]
    fn a_dark_screen_gets_no_darker_than_the_floor() {
        let fake = Fake::new(8, None);
        let mut levels = Levels::new(fake.clone(), file("floor"));
        levels.apply(save(30));
        assert_eq!(fake.brightness(), Some(FLOOR));
        levels.apply(NOTHING);
        assert_eq!(fake.brightness(), Some(8));
        fake.set_brightness(3);
        levels.apply(save(30));
        assert_eq!(fake.brightness(), Some(3));
    }
}
