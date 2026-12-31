//! Commands: on a worker, in order, or in place.

use std::cell::RefCell;

use swayipc::Connection;

use super::connect::connect;
use crate::logring::unnamed;

/// Fire a sway command (workspace switch on bar click, etc.) without
/// blocking the GTK thread. Each call opens a throwaway connection —
/// commands arrive at click rate, and a fresh socket can't be left wedged
/// by a sway restart the way a cached one could.
pub fn run_command(cmd: &str) {
    run_command_then(cmd, || {});
}

/// [`run_command`] plus a completion hook that runs on the GTK thread once
/// sway has replied — the ordering guarantee callers need when a command has
/// to land *before* the next thing they do (see `anim::set_layer_blur`).
/// `then` runs on failure too, so a wedged socket can never strand a caller.
pub fn run_command_then(cmd: &str, then: impl FnOnce() + 'static) {
    let cmd = cmd.to_string();
    crate::spawn::spawn_work(
        move || run_command_blocking(&cmd),
        |result| {
            if let Err(msg) = result {
                log::warn!("{msg}");
            }
            then();
        },
    );
}

/// Run `cmds` in order on one connection, each on its own: a command sway
/// rejects does not stop the ones after it, where a `;`-separated list would
/// end at the first unknown command.
pub fn run_commands(cmds: Vec<String>) {
    crate::spawn::spawn_work(
        move || {
            let Ok(mut c) = connect() else { return };
            for cmd in cmds {
                match c.run_command(&cmd) {
                    Ok(outcomes) => {
                        if let Some(Err(e)) = outcomes.into_iter().find(Result::is_err) {
                            log::debug!("sway ipc: `{cmd}`: {e}");
                        }
                    }
                    Err(e) => log::warn!("sway ipc: `{}` failed: {e}", shown(&cmd)),
                }
            }
        },
        |()| {},
    );
}

/// A serialized FIFO Sway IPC queue backed by a single lazily-spawned worker
/// thread and a reconnecting socket.
///
/// Use this instead of [`run_commands`] when rapid state transitions must
/// never overtake each other (for example Desktop Z-Recede's `workspace_transform`
/// apply/restore transitions): every command batch and workspace lookup queued
/// through one [`OrderedQueue`] executes in exact submission order. Dropping
/// the queue closes the channel so the worker drains pending commands and exits.
pub struct OrderedQueue {
    pub(super) name: &'static str,
    pub(super) tx: RefCell<Option<std::sync::mpsc::Sender<Vec<String>>>>,
}

impl OrderedQueue {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            tx: RefCell::new(None),
        }
    }

    /// Queue `cmds` to run in exact FIFO order on the worker thread.
    pub fn run_commands(&self, cmds: Vec<String>) {
        if !cmds.is_empty() {
            self.send(cmds);
        }
    }

    pub(super) fn send(&self, mut msg: Vec<String>) {
        let mut slot = self.tx.borrow_mut();
        if let Some(tx) = slot.as_ref() {
            match tx.send(msg) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(unsent)) => {
                    msg = unsent;
                    *slot = None;
                }
            }
        }
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        if tx.send(msg).is_ok() {
            crate::spawn::spawn_thread(self.name, move || ordered_worker_loop(rx));
            *slot = Some(tx);
        }
    }
}

fn ordered_worker_loop(rx: std::sync::mpsc::Receiver<Vec<String>>) {
    let mut conn: Option<Connection> = None;
    ordered_worker_loop_with(rx, &mut conn, run_one_with_reconnect);
}

pub(super) fn ordered_worker_loop_with<S>(
    rx: std::sync::mpsc::Receiver<Vec<String>>,
    state: &mut S,
    mut run_cmd: impl FnMut(&mut S, &str),
) {
    while let Ok(cmds) = rx.recv() {
        for cmd in cmds {
            run_cmd(state, &cmd);
        }
    }
}

fn run_one_with_reconnect(conn: &mut Option<Connection>, cmd: &str) {
    for attempt in 0..2 {
        if conn.is_none() {
            match connect() {
                Ok(c) => *conn = Some(c),
                Err(_) => return,
            }
        }
        let Some(c) = conn.as_mut() else { return };
        match c.run_command(cmd) {
            Ok(outcomes) => {
                if let Some(Err(e)) = outcomes.into_iter().find(Result::is_err) {
                    log::debug!("sway ipc: `{cmd}`: {e}");
                }
                return;
            }
            Err(e) => {
                *conn = None;
                if attempt == 1 {
                    log::warn!("sway ipc: `{}` failed: {e}", shown(cmd));
                }
            }
        }
    }
}

/// Ask whether the compositor is a sway that refuses `cmd`, for a question
/// put as a command whose refusal is the answer. Only sway is asked: what a
/// refusal means is its own, and another compositor may refuse a command it
/// does not know at all. `false` for any other, and when nothing answers.
pub fn sway_refuses(cmd: &str, then: impl FnOnce(bool) + 'static) {
    let cmd = cmd.to_string();
    crate::spawn::spawn_work(
        move || {
            let ask = || {
                let mut c = connect()?;
                let version = c.get_version()?.human_readable;
                if !names_sway(&version) {
                    log::info!("sway ipc: not asked `{}`: this is {version}", shown(&cmd));
                    return Ok(false);
                }
                Ok(c.run_command(&cmd)?.iter().any(Result::is_err))
            };
            ask().unwrap_or_else(|e: swayipc::Error| {
                log::info!("sway ipc: no answer to `{}`: {e}", shown(&cmd));
                false
            })
        },
        then,
    );
}

/// Whether a `get_version` text is sway's or swayfx's: a bare version, or one
/// that says so. Another compositor puts its own name there ("poise 0.9.0").
pub(super) fn names_sway(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit()) || version.contains("sway")
}

/// One command on a fresh connection, from a worker thread: sway's refusal
/// of the command is an error like a dead socket is.
pub fn run_command_blocking(cmd: &str) -> Result<(), String> {
    connect()
        .and_then(|mut c| c.run_command(cmd))
        .and_then(|outcomes| outcomes.into_iter().find(Result::is_err).unwrap_or(Ok(())))
        .map_err(|e| {
            let why = unnamed(&e.to_string());
            format!("sway ipc: command `{}` failed: {why}", shown(cmd))
        })
}

/// `cmd` for the log: without what it runs (a command typed in the launcher,
/// a web search) and without what it quotes (a wallpaper, a workspace).
fn shown(cmd: &str) -> String {
    let cmd = unnamed(cmd);
    let runs = if cmd.starts_with("exec ") {
        Some("exec".len())
    } else {
        cmd.find(" exec ").map(|at| at + " exec".len())
    };
    match runs {
        Some(end) => format!("{} …", &cmd[..end]),
        None => cmd,
    }
}

/// `cmd` as one word of a POSIX shell line: single-quoted, with each
/// single quote closed, escaped and reopened.
pub fn sh_quote(cmd: &str) -> String {
    format!("'{}'", cmd.replace('\'', r"'\''"))
}

/// The sway command that runs `cmd` in `shell`, in the home folder. Sway
/// leaves an `exec` line's quotes alone and hands it to `sh -c`; the command
/// is then the compositor's child, not the panel's, and outlives a panel
/// restart.
///
/// Before that it splits its command list at `;` and `,` and fills in its
/// own `$variables`, and it does not read an escaped quote as a shell does:
/// `'it'\''s; x'` became two commands. A line with any of that in it goes
/// as octal escapes, which `printf` turns back in the shell.
pub fn exec_line(shell: &str, cmd: &str) -> String {
    use std::fmt::Write as _;
    let run = format!("cd && exec {} -c {}", sh_quote(shell), sh_quote(cmd));
    if !cmd.contains(['\'', '"', '\\', '$', '\n']) {
        return format!("exec {run}");
    }
    let mut octal = String::with_capacity(run.len() * 5);
    for b in run.bytes() {
        let _ = write!(octal, "\\0{b:03o}");
    }
    format!("exec eval \"$(printf %b '{octal}')\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_reaches_the_shell_as_typed() {
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(
            exec_line("/bin/zsh", "make; ls"),
            "exec cd && exec '/bin/zsh' -c 'make; ls'"
        );
        // Nothing the compositor would split at or fill in is left, and the
        // shell it hands the line to runs the command as typed.
        let line = exec_line("sh", "x='a; b, å'; printf '%s|%s' \"$x\" 'it'\\''s'");
        let line = line.strip_prefix("exec ").unwrap();
        assert!(!line.contains([';', ',']) && !line.contains("$x"), "{line}");
        let ran = std::process::Command::new("sh")
            .args(["-c", line])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "a; b, å|it's");
        // What sh makes of the quoted word is the command, byte for byte.
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("printf %s {}", sh_quote("a 'b' $HOME \"c\"")))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a 'b' $HOME \"c\"");
    }

    #[test]
    fn a_logged_command_says_neither_what_it_runs_nor_what_it_names() {
        for (cmd, logged) in [
            ("exec xdg-open https://example.org/?q=rash", "exec …"),
            ("[con_id=7] exec secret-tool", "[con_id=7] exec …"),
            (
                "output * bg \"/home/ada/x.png\" fill",
                "output * bg \"…\" fill",
            ),
            (
                "workspace \"Acme\"; [con_id=7] focus",
                "workspace \"…\"; [con_id=7] focus",
            ),
            ("[con_id=7] focus", "[con_id=7] focus"),
        ] {
            assert_eq!(shown(cmd), logged);
        }
    }
}
