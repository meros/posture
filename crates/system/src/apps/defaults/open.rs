//! Opening something in the app chosen for it.

use posture_base_core::spawn::spawn_work;
use posture_base_core::sway::ipc::{exec_line, run_command_blocking, sh_quote};

use super::{Kind, State};

/// Open `what`, an address or a file, which is of `kind`. `failed` hears a
/// sentence to show; the log has it already.
pub fn open(kind: Kind, what: &str, failed: impl FnOnce(&str) + 'static) {
    let what = what.to_string();
    spawn_work(
        move || open_now(kind, &what),
        |done| {
            if let Err(e) = done {
                log::warn!("open: {e}");
                failed(&e);
            }
        },
    );
}

/// [`open`] for a worker.
///
/// `xdg-open` goes by the same lists as the settings page. The compositor
/// starts it, as it starts what the launcher opens: the app outlives a
/// restart of the shell.
pub fn open_now(kind: Kind, what: &str) -> Result<(), String> {
    can_open(&super::read(), kind)?;
    let program = glib::find_program_in_path("xdg-open")
        .ok_or_else(|| "Not opened: xdg-open is not installed".to_string())?;
    let command = format!(
        "exec {} {}",
        sh_quote(&program.to_string_lossy()),
        sh_quote(what)
    );
    run_command_blocking(&exec_line("sh", &command)).map_err(|e| format!("Not opened: {e}"))
}

/// `xdg-open` fails where nobody sees it, so the common reason is said here.
pub(super) fn can_open(state: &State, kind: Kind) -> Result<(), String> {
    let row = state.rows.iter().find(|r| r.kind == kind);
    if row.is_none_or(|r| r.now.is_some()) {
        return Ok(());
    }
    let what = match kind {
        Kind::Web => "links",
        Kind::Email => "email addresses",
        Kind::Folders => "folders",
        Kind::Pictures => "pictures",
        Kind::Videos => "videos",
        Kind::Music => "music",
        Kind::Pdf => "PDF files",
        Kind::Text => "text files",
        Kind::Terminal => "commands",
    };
    Err(format!(
        "Not opened: no app is chosen for {what} (Settings, Apps)"
    ))
}
