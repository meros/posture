//! Modules: what a computer adds to Posture without code in Posture. A file
//! describes one, and Posture gives it an icon in the bar, a page in the
//! panel, a place in the search and a switch in settings (docs/MODULES.md).
//!
//! Two files, strictly apart:
//!
//! - The **description** says what the module is and what its actions run. It
//!   is trusted: `/etc/posture/modules/<id>.json`, or the user's own in
//!   `~/.config/posture/modules/`.
//! - The **state** says how things are. Any script may write it, and nothing
//!   in it is ever run: it names actions, and only the description says what
//!   they do.
//!
//! | module | holds |
//! |---|---|
//! | `describe.rs` | the description, read and checked |
//! | `state.rs` | the state file, read and cut to size |
//! | `unit.rs` | the state of a systemd unit, over D-Bus |
//! | `job.rs` | an action that is a command: its unit and its log |
//! | `service.rs` | what follows all of it, for the bar and the panel |

mod describe;
pub mod job;
mod service;
mod state;
mod unit;

use std::path::PathBuf;
use std::sync::OnceLock;

pub use describe::{Action, Command, Module, Source, parse};
pub use service::{Live, Modules};
pub use state::{List, State, Status};

/// This computer's modules, by id. Read once per process, as what the host has
/// is: pages, prefixes and search entries have to agree.
pub fn all() -> &'static [Module] {
    static ALL: OnceLock<Vec<Module>> = OnceLock::new();
    ALL.get_or_init(|| describe::read_dirs(&dirs()))
}

/// Where descriptions are, the one that wins last.
fn dirs() -> Vec<PathBuf> {
    // A harness brings its own and must not show the computer's.
    if let Some(dir) = posture_base_core::demo::var("POSTURE_MODULES_DIR") {
        return vec![dir.into()];
    }
    let system = posture_base_core::paths::system_config_dir();
    let user = posture_base_core::paths::config_dir().map(|d| d.join("posture"));
    [system, user]
        .into_iter()
        .flatten()
        .map(|d| d.join("modules"))
        .collect()
}

/// Whether the user has the module on.
pub fn is_on(id: &str) -> bool {
    posture_model::store::with(|s| s.modules().is_on(id))
}
