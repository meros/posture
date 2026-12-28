//! The modules a computer describes (`posture_modules`).

use serde::{Deserialize, Serialize};

/// Which of them the user has switched off. The names of those that are off
/// and not of those on, so that a new module shows without being asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Modules {
    /// Their ids.
    #[serde(default)]
    pub off: Vec<String>,
}

impl Modules {
    pub fn is_on(&self, id: &str) -> bool {
        !self.off.iter().any(|o| o == id)
    }

    pub fn set_on(&mut self, id: &str, on: bool) {
        self.off.retain(|o| o != id);
        if !on {
            self.off.push(id.to_string());
            self.off.sort();
        }
    }
}
