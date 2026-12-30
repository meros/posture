//! The page that was open last, in `$XDG_STATE_HOME/posture/settings-page`:
//! settings are dropped soon after they close, and open on it again.

fn file() -> std::path::PathBuf {
    posture_base_core::paths::app_state_dir("settings-page")
}

/// The stack name of the page that was open last. It may be one that this
/// computer or this version does not have.
pub(super) fn page() -> Option<String> {
    let name = std::fs::read_to_string(file()).ok()?;
    Some(name.trim().to_string())
}

/// Note that `name` was open last.
pub(super) fn keep(name: &str) {
    if page().as_deref() == Some(name) {
        return;
    }
    if let Err(e) = posture_base_core::fs::write_atomic(&file(), name) {
        log::warn!("settings: the page to open next time was not saved: {e}");
    }
}
