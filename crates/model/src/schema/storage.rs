//! The disks.

use serde::{Deserialize, Serialize};

use super::yes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storage {
    /// Say so when a disk of the system or the home folder is nearly full.
    #[serde(default = "yes")]
    pub warn: bool,
}

impl Default for Storage {
    fn default() -> Self {
        Self { warn: true }
    }
}
