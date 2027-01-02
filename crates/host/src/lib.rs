//! The parts of the shell that only some machines can have: NixOS, a face
//! service, the presence sensor, the sudo card, a battery, a
//! backlight, a Bluetooth adapter, a chooser of terminals and the player of video wallpapers. Where one is missing the shell must not mention it: no bar
//! segment, no settings row, no search hit.
//!
//! [`Host`] says what this machine has. Everything that draws one of these
//! parts asks it first. What a machine adds for itself is a module
//! (`posture_modules`), not a field here.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use posture_base_core::{auth_providers, demo, face, logind};
use posture_system::{apps, brightness, power, presence::Presence, rfkill, video_wallpaper};

/// What this machine has. Reading it costs a few `stat` calls and the names
/// of the kernel's sensors, and starts no process, so it is fine on the main
/// thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Host {
    /// It runs NixOS.
    pub nixos: bool,
    /// The system configuration names a face service, and it is there.
    pub face: bool,
    /// It has a sensor that sees whether somebody is there.
    pub presence: bool,
    /// The system configuration says that `sudo` asks on the elevation card.
    pub sudo_card: bool,
    /// This Posture was built with its player of video wallpapers.
    pub video_wallpaper: bool,
    /// It has a battery.
    pub battery: bool,
    /// logind is there and can suspend it.
    pub suspend: bool,
    /// It has a screen whose brightness it can set.
    pub backlight: bool,
    /// It has a Bluetooth adapter, turned on or not.
    pub bluetooth: bool,
    /// It has `xdg-terminal-exec`, which opens the terminal that was chosen.
    pub terminal_choice: bool,
}

impl Host {
    /// A machine with none of it.
    pub const BARE: Host = Host {
        nixos: false,
        face: false,
        presence: false,
        sudo_card: false,
        video_wallpaper: false,
        battery: false,
        suspend: false,
        backlight: false,
        bluetooth: false,
        terminal_choice: false,
    };
    /// A machine with all of it.
    pub const FULL: Host = Host {
        nixos: true,
        face: true,
        presence: true,
        sudo_card: true,
        video_wallpaper: true,
        battery: true,
        suspend: true,
        backlight: true,
        bluetooth: true,
        terminal_choice: true,
    };

    /// This machine. NixOS, the battery and the backlight are read once per process, since a
    /// settings page and its search entries have to agree; the rest can come
    /// late and is looked up on every call.
    ///
    /// `POSTURE_HOST` replaces the reading, for a render or a test: a comma
    /// list of `nixos`, `face`, `presence`, `sudo-card`,
    /// `video-wallpaper`, `battery`, `suspend`, `backlight`, `bluetooth` and
    /// `terminal-choice`, or `none`.
    pub fn here() -> Host {
        static NAMED: OnceLock<Option<Host>> = OnceLock::new();
        static FIXED: OnceLock<(bool, bool, bool)> = OnceLock::new();
        if let Some(host) =
            NAMED.get_or_init(|| std::env::var("POSTURE_HOST").ok().map(|s| Host::named(&s)))
        {
            return *host;
        }
        let (nixos, battery, backlight) = *FIXED.get_or_init(|| {
            let nixos = Path::new("/etc/NIXOS").exists();
            let battery = power::find_battery_path().is_some();
            let backlight = brightness::exists();
            (nixos, battery, backlight)
        });
        Host {
            nixos,
            face: face::exists(),
            presence: Presence::exists(),
            sudo_card: auth_providers::get().sudo_card.is_some(),
            video_wallpaper: video_wallpaper::player().is_some(),
            battery,
            suspend: Self::suspends(),
            backlight,
            bluetooth: demo::var("POSTURE_FAKE_BLUETOOTH").is_some() || rfkill::bluetooth_adapter(),
            terminal_choice: apps::defaults::has_terminal_choice(),
        }
    }

    /// Asked on the system bus, once per process.
    fn suspends() -> bool {
        static SUSPENDS: OnceLock<bool> = OnceLock::new();
        *SUSPENDS.get_or_init(|| logind::can_suspend(Duration::from_millis(500)))
    }

    /// The host `list` names.
    fn named(list: &str) -> Host {
        let has = |part: &str| list.split(',').any(|p| p.trim() == part);
        Host {
            nixos: has("nixos"),
            face: has("face"),
            presence: has("presence"),
            sudo_card: has("sudo-card"),
            video_wallpaper: has("video-wallpaper"),
            battery: has("battery"),
            suspend: has("suspend"),
            backlight: has("backlight"),
            bluetooth: has("bluetooth"),
            terminal_choice: has("terminal-choice"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_host_has_what_the_list_says() {
        assert_eq!(Host::named("none"), Host::BARE);
        assert_eq!(Host::named(""), Host::BARE);
        assert_eq!(
            Host::named(
                "nixos, face, presence, sudo-card, video-wallpaper, battery, suspend, backlight, \
                 bluetooth, terminal-choice"
            ),
            Host::FULL
        );
        assert_eq!(
            Host::named("nixos"),
            Host {
                nixos: true,
                ..Host::BARE
            }
        );
    }
}
