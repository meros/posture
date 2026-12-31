//! What Posture does for the network beyond what NetworkManager keeps.

use serde::{Deserialize, Serialize};

use super::yes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    /// Ask for the password when a network or a VPN needs one
    /// (`posture polkit-agent`). Off, another program can.
    #[serde(default = "yes")]
    pub ask_passwords: bool,
}

impl Default for Network {
    fn default() -> Self {
        Network {
            ask_passwords: true,
        }
    }
}
