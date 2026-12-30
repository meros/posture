//! The bar: its segments and its clock.

use serde::{Deserialize, Serialize};

use super::yes;

/// What the bar does that is a matter of taste rather than of state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bar {
    /// `14:05` rather than `2:05 PM`.
    #[serde(default = "yes")]
    pub clock_24h: bool,
    /// Put the date beside the time. Clicking the clock still flips to the
    /// ISO date on its own.
    #[serde(default)]
    pub clock_date: bool,
    /// Volume and brightness render in the bar's decision slot instead of
    /// as the center-screen card. Which one reads better depends on the
    /// material, which is why this is a setting and not a build flag.
    #[serde(default)]
    pub osd_in_bar: bool,
    /// Say on a card what a key did when the screen does not show it by
    /// itself: another layout, a pin that went, a key without effect here.
    #[serde(default = "yes")]
    pub osd_messages: bool,
    /// The other segments of the right cluster. Hidden, not removed: the
    /// widget is still built and its service still runs.
    #[serde(default = "yes")]
    pub media: bool,
    #[serde(default = "yes")]
    pub tray: bool,
    /// Slack, Teams, Discord and Telegram while they run or have messages
    /// waiting, with the unread count (`bar/messages.rs`).
    #[serde(default = "yes")]
    pub messages: bool,
    /// A mark for each window in the scratchpad (`bar/shelf.rs`).
    #[serde(default = "yes")]
    pub scratchpad: bool,
    #[serde(default = "yes")]
    pub battery: bool,
    #[serde(default = "yes")]
    pub presence: bool,
    /// The Look mode's glyph beside the clock: Auto, Dark or Light, and a
    /// click moves to the next (`bar/look_mode.rs`).
    #[serde(default = "yes")]
    pub look_mode: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Bar {
            clock_24h: true,
            clock_date: false,
            osd_in_bar: false,
            osd_messages: true,
            media: true,
            tray: true,
            messages: true,
            scratchpad: true,
            battery: true,
            presence: true,
            look_mode: true,
        }
    }
}
