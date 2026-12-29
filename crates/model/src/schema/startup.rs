//! What happens at login.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Startup {
    /// Do the apps that are set to open at login do so, from the next login?
    /// `None` until somebody has answered: nothing opens, and the shell asks
    /// when there is something to ask about (`posture_system::autostart`).
    #[serde(default)]
    pub apps: Option<bool>,
}
