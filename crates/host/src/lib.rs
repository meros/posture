//! The parts of the shell that only some machines can have: NixOS, a face
//! service, the presence sensor, the sudo card, a battery and the optional
//! mpvpaper. Where one is missing the shell must not mention it: no bar
//! segment, no settings row, no search hit.
//!
//! [`Host`] says what this machine has. Everything that draws one of these
//! parts asks it first. What a machine adds for itself is a module
//! (`posture_modules`), not a field here.

use std::path::Path;
use std::sync::OnceLock;

use posture_base_core::{auth_providers, face};
use posture_system::{power, presence::Presence, wallpaper};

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
    /// It has mpvpaper, which plays a video wallpaper.
    pub video_wallpaper: bool,
    /// It has a battery.
    pub battery: bool,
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
    };
    /// A machine with all of it.
    pub const FULL: Host = Host {
        nixos: true,
        face: true,
        presence: true,
        sudo_card: true,
        video_wallpaper: true,
        battery: true,
    };

    /// This machine. NixOS and the battery are read once per process, since a
    /// settings page and its search entries have to agree; the rest can come
    /// late and is looked up on every call.
    ///
    /// `POSTURE_HOST` replaces the reading, for a render or a test: a comma
    /// list of `nixos`, `face`, `presence`, `sudo-card`,
    /// `video-wallpaper` and `battery`, or `none`.
    pub fn here() -> Host {
        static NAMED: OnceLock<Option<Host>> = OnceLock::new();
        static FIXED: OnceLock<(bool, bool)> = OnceLock::new();
        if let Some(host) =
            NAMED.get_or_init(|| std::env::var("POSTURE_HOST").ok().map(|s| Host::named(&s)))
        {
            return *host;
        }
        let (nixos, battery) = *FIXED.get_or_init(|| {
            let nixos = Path::new("/etc/NIXOS").exists();
            let battery = power::find_battery_path().is_some();
            (nixos, battery)
        });
        Host {
            nixos,
            face: face::exists(),
            presence: Presence::exists(),
            sudo_card: auth_providers::get().sudo_card.is_some(),
            video_wallpaper: wallpaper::video_player().is_some(),
            battery,
        }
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
            Host::named("nixos, face, presence, sudo-card, video-wallpaper, battery"),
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
