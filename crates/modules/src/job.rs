//! An action that is a command. It runs as a user unit of its own, so it
//! outlives this process: an update restarts Posture halfway through. Its
//! output goes to a file, which also tells a Posture that has just started how
//! the run ended.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use posture_system::systemd::{Output, Transient, Unit};

/// The lines the script writes around the command's output.
const START: &str = "posture-module: start ";
const EXIT: &str = "posture-module: exit ";
/// How many lines of the log a [`Job`] keeps.
const TAIL: usize = 12;
/// How much of the log's end is read for them.
const TAIL_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Job {
    /// Nothing has run since the session began.
    #[default]
    None,
    Running(Log),
    Done(Log, i32),
    /// The unit is gone and the log does not say how it ended.
    Lost(Log),
}

impl Job {
    pub fn running(&self) -> bool {
        matches!(self, Job::Running(_))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Log {
    /// The action, by name.
    pub action: String,
    /// The last lines, without terminal codes.
    pub tail: Vec<String>,
}

/// One unit for each module, so systemd refuses a second run beside the first.
fn unit(id: &str) -> String {
    format!("posture-module-{id}")
}

pub(crate) fn log_path(id: &str) -> PathBuf {
    posture_base_core::paths::runtime_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("posture/modules")
        .join(format!("{id}.log"))
}

/// What a command gets of the session: the user manager's own environment
/// lacks these.
const FROM_SESSION: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "SSH_AUTH_SOCK",
    "XDG_SESSION_ID",
    "WAYLAND_DISPLAY",
    "SWAYSOCK",
];

/// `argv` with the marker lines around its output. The arguments go in as
/// arguments, so the shell never reads them.
fn wrapped(action: &str, argv: &[String]) -> Vec<String> {
    let script =
        format!(r#"echo "{START}$1"; shift; "$@" 2>&1; code=$?; echo; echo "{EXIT}$code""#);
    ["/bin/sh", "-c", &script, "sh", action]
        .into_iter()
        .map(String::from)
        .chain(argv.iter().cloned())
        .collect()
}

/// Start `argv` as the action `action` of the module `id`. Blocks until
/// systemd has it, or has refused it because one is running.
pub(crate) fn start(id: &str, action: &str, argv: &[String]) -> Result<(), String> {
    let log = log_path(id);
    make_log_dir(&log)?;
    Transient::new(unit(id), wrapped(action, argv))
        .description(format!("Posture module {id}: {action}"))
        .output(&log, Output::Truncate)
        .env_from_session(FROM_SESSION)
        .start()
}

pub(crate) fn make_log_dir(log: &Path) -> Result<(), String> {
    let Some(dir) = log.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Run the refresh `argv`. A unit too, so one that hangs holds up nothing here
/// and systemd ends it after a minute.
pub(crate) fn refresh(id: &str, argv: &[String]) -> Result<(), String> {
    Transient::new(format!("{}-refresh", unit(id)), argv.iter().cloned())
        .description(format!("Posture module {id}: refresh"))
        .property("RuntimeMaxSec=60")
        .env_from_session(FROM_SESSION)
        .start()
}

/// The job as its log tells it. `active` is asked only when the log does not
/// say how the run ended.
pub(crate) fn read(id: &str) -> Job {
    match read_log(&log_path(id)) {
        Some((head, tail)) => judge(&head, &tail, || Unit::user(unit(id)).is_active()),
        None => Job::None,
    }
}

/// The first line and the end of the file.
fn read_log(path: &Path) -> Option<(String, String)> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 200];
    let n = file.read(&mut head).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;
    let head = String::from_utf8_lossy(&head[..n]);
    Some((
        head.lines().next().unwrap_or_default().to_string(),
        String::from_utf8_lossy(&tail).into_owned(),
    ))
}

fn judge(head: &str, tail: &str, active: impl FnOnce() -> bool) -> Job {
    let mut exit = None;
    let mut lines = Vec::new();
    for line in tail.lines().map(plain) {
        if let Some(code) = line.strip_prefix(EXIT) {
            exit = code.trim().parse().ok();
        } else if !line.starts_with(START) && !line.trim().is_empty() {
            lines.push(line);
        }
    }
    let log = Log {
        action: head.strip_prefix(START).unwrap_or_default().trim().into(),
        tail: lines.split_off(lines.len().saturating_sub(TAIL)),
    };
    match exit {
        Some(code) => Job::Done(log, code),
        None if active() => Job::Running(log),
        None => Job::Lost(log),
    }
}

/// A line of terminal output as text: no escape codes, and of a line that was
/// drawn over itself (a progress bar) the last drawing.
fn plain(line: &str) -> String {
    let line = line.trim_end_matches('\r');
    let line = line.rsplit('\r').next().unwrap_or(line);
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next_if_eq(&'[').is_some() {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_and_the_unit_say_how_it_went() {
        let head = "posture-module: start apply";
        let never = || panic!("a log with an end needs no question");
        let done = judge(head, "x\nposture-module: exit 3\n", never);
        assert!(
            matches!(done, Job::Done(ref log, 3) if log.action == "apply" && log.tail == ["x"])
        );
        assert!(judge(head, head, || true).running());
        assert!(matches!(judge(head, "x", || false), Job::Lost(_)));
    }

    #[test]
    fn the_tail_is_the_last_lines_as_text() {
        let text: String = (0..40).map(|i| format!("line {i}\n\n")).collect();
        let Job::Running(log) = judge("", &text, || true) else {
            panic!("it runs");
        };
        assert_eq!(log.tail.len(), TAIL);
        assert_eq!(log.tail.last().map(String::as_str), Some("line 39"));
        assert_eq!(plain("\u{1b}[1mbold\u{1b}[0m\r"), "bold");
        assert_eq!(plain("10%\r50%\r100%"), "100%");
    }

    /// Run for real, without systemd: the arguments arrive as they are and the
    /// markers are the ones that are read back.
    #[test]
    fn the_script_brackets_the_command_and_never_reads_its_arguments() {
        let argv = ["printf", "%s|", "a b", "$(id)", "; exit 9"].map(String::from);
        let argv = wrapped("go", &argv);
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let head = text.lines().next().unwrap();
        let Job::Done(log, 0) = judge(head, &text, || false) else {
            panic!("{text}");
        };
        assert_eq!(log.action, "go");
        assert_eq!(log.tail, ["a b|$(id)|; exit 9|"]);
    }
}
