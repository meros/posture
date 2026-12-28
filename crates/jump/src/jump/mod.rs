//! Pictures of windows and workspaces, live: what the pins, the bar's peek, the window search, the
//! Displays page, the screenshot picker and the share chooser are made of.
//!
//! The workspace switcher on `Super+Tab` was here too. It is Poise's now
//! (`poise_workspace_switcher`), which moves the real windows; sway has none.

pub mod card;
pub mod feed;
#[cfg(test)]
mod fixture;
pub mod gpu;
pub mod live;
pub mod pace;
pub mod pin;
mod poise_pins;
pub mod scene;
pub mod spot;
pub mod view;
