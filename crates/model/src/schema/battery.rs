//! The battery saver: when it saves, and on what.

use serde::{Deserialize, Serialize};

use super::yes;

/// When a battery saver that is switched on saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SaverWhen {
    /// While no charger is connected.
    #[default]
    Battery,
    /// While no charger is connected and the charge is low
    /// ([`BatterySaver::LOW_PCT`]).
    Low,
    /// On the charger too.
    Always,
}

impl SaverWhen {
    pub const ALL: [SaverWhen; 3] = [SaverWhen::Battery, SaverWhen::Low, SaverWhen::Always];

    pub fn label(self) -> &'static str {
        match self {
            SaverWhen::Battery => "On battery",
            SaverWhen::Low => "At 20 % and below",
            SaverWhen::Always => "All the time",
        }
    }
}

/// What the wallpaper does while the battery saver saves
/// (`posture_ambient::wallpaper_battery`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SaverWallpaper {
    /// Nothing changes.
    Keep,
    /// A video slows to a stop and holds its frame. A picture stays.
    #[default]
    Pause,
    /// The wallpaper fades to black, a video stops.
    Black,
}

impl SaverWallpaper {
    pub const ALL: [SaverWallpaper; 3] = [
        SaverWallpaper::Keep,
        SaverWallpaper::Pause,
        SaverWallpaper::Black,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SaverWallpaper::Keep => "No change",
            SaverWallpaper::Pause => "Stop a video",
            SaverWallpaper::Black => "Black",
        }
    }
}

/// The battery saver (`posture_ambient::saver`): one switch, when it saves,
/// and a switch for each thing it saves on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatterySaver {
    /// Off, nothing below happens.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub when: SaverWhen,
    #[serde(default)]
    pub wallpaper: SaverWallpaper,
    /// The shell in dark mode, whatever Look › Mode says.
    #[serde(default)]
    pub dark: bool,
    /// No animations, whatever Look › Motion says.
    #[serde(default = "yes")]
    pub stop_motion: bool,
    /// Opaque cards, with no glass for the compositor to draw.
    #[serde(default = "yes")]
    pub no_glass: bool,
    /// The screen's brightness, in percent of what it was. 100 leaves it.
    #[serde(default = "BatterySaver::default_brightness")]
    pub brightness: u8,
    /// The power-saver profile, where power-profiles-daemon runs.
    #[serde(default = "yes")]
    pub power_profile: bool,
}

impl BatterySaver {
    /// The charge that counts as low, in percent.
    pub const LOW_PCT: u8 = 20;
    /// The least the brightness may be cut to.
    pub const MIN_BRIGHTNESS: u8 = 30;

    fn default_brightness() -> u8 {
        70
    }

    pub(super) fn sanitized(self) -> BatterySaver {
        BatterySaver {
            brightness: self.brightness.clamp(Self::MIN_BRIGHTNESS, 100),
            ..self
        }
    }

    /// Whether it saves now. `was` is the last answer: a charge that wavers
    /// around the limit must not switch everything back and forth, so once
    /// saving it goes on until 5 % above it.
    pub fn saves(&self, on_battery: bool, charge: u8, was: bool) -> bool {
        if !self.enabled {
            return false;
        }
        match self.when {
            SaverWhen::Always => true,
            SaverWhen::Battery => on_battery,
            SaverWhen::Low => {
                let limit = Self::LOW_PCT + if was { 5 } else { 0 };
                on_battery && charge <= limit
            }
        }
    }
}

impl Default for BatterySaver {
    fn default() -> Self {
        BatterySaver {
            enabled: false,
            when: SaverWhen::default(),
            wallpaper: SaverWallpaper::default(),
            dark: false,
            stop_motion: true,
            no_glass: true,
            brightness: Self::default_brightness(),
            power_profile: true,
        }
    }
}
