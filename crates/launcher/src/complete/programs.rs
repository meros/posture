//! The options and subcommands of programs, from the completions that are
//! installed for a shell.
//!
//! | from | how | descriptions |
//! |---|---|---|
//! | fish | `fish --no-config -c 'complete -C …'` | yes |
//! | bash-completion | `ask.bash` calls the function bash would | no |
//!
//! zsh has no way to ask from outside but a terminal with a shell in it. The
//! folders of either one work without that shell being the user's.
//!
//! These completions are programs, and some start others (`git branch`,
//! `gh __complete`). So they run only when Tab is pressed, in a process group
//! of their own that ends with [`LIMIT`] or the next key. The words they get
//! are plain ones ([`is_plain`]): older completions `eval` theirs.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use posture_base_core::process;

use super::Setup;

/// A program that takes longer than this has no words.
const LIMIT: Duration = Duration::from_millis(1500);

/// How often a wait looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(10);

const MAX_OUTPUT: usize = 256 * 1024;

const ASK: &str = include_str!("ask.bash");

/// One word a program takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub word: String,
    pub note: String,
    /// More of the same word follows: `--color=`.
    pub open: bool,
}

/// Who knows the words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Fish(PathBuf),
    Bash { bash: PathBuf, library: PathBuf },
}

impl Source {
    /// The one on this computer, looked up once.
    pub fn here(setup: &Setup) -> Option<&'static Source> {
        static HERE: OnceLock<Option<Source>> = OnceLock::new();
        HERE.get_or_init(|| {
            let bashrc = std::fs::read_to_string("/etc/bashrc").unwrap_or_default();
            Source::find(setup, &bashrc)
        })
        .as_ref()
    }

    /// fish first: it has descriptions, and reads nothing of the user's.
    pub fn find(setup: &Setup, bashrc: &str) -> Option<Source> {
        let on_path = |name: &str| {
            std::env::split_paths(&setup.path)
                .map(|dir| dir.join(name))
                .find(|program| super::files::is_program(program))
        };
        if let Some(fish) = on_path("fish") {
            return Some(Source::Fish(fish));
        }
        let bash = on_path("bash")?;
        let shares = std::env::split_paths(&setup.path)
            .filter_map(|bin| Some(bin.parent()?.join("share")))
            .chain(std::env::split_paths(&setup.data))
            .chain(["/usr/local/share".into(), "/usr/share".into()]);
        let library = shares
            .map(|share| share.join("bash-completion/bash_completion"))
            .chain(library_in(bashrc))
            .find(|file| file.is_file())?;
        Some(Source::Bash { bash, library })
    }

    fn command(&self, words: &[String]) -> Command {
        let line = words.join(" ");
        match self {
            Source::Fish(fish) => {
                let mut c = Command::new(fish);
                c.args(["--no-config", "-c", "complete -C \"$argv[1]\"", &line]);
                c
            }
            Source::Bash { bash, library } => {
                let mut pieces: Vec<&str> = Vec::new();
                for word in words {
                    pieces.extend(split(word));
                }
                let mut c = Command::new(bash);
                c.args(["--norc", "--noprofile", "-c", ASK, "posture"])
                    .arg(library)
                    .arg((pieces.len() - 1).to_string())
                    .arg(&line)
                    .args(&pieces)
                    // What a bash without a terminal would read at its start.
                    .env_remove("BASH_ENV");
                c
            }
        }
    }

    /// What can stand in place of the last of `words`, in `folder`.
    pub fn ask(
        &self,
        words: &[String],
        folder: &Path,
        setup: &Setup,
        stop: &dyn Fn() -> bool,
    ) -> Vec<Offer> {
        let mut command = self.command(words);
        command
            .env("PATH", &setup.path)
            .env("XDG_DATA_DIRS", &setup.data)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: only calls the async-signal-safe `setpgid(0, 0)`.
        unsafe {
            command.pre_exec(process::become_process_group_leader);
        }
        let child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                log::debug!("complete: a shell did not start: {}", e.kind());
                return Vec::new();
            }
        };
        let mut group = Group(child);
        let Some(out) = group.0.stdout.take() else {
            return Vec::new();
        };
        let nul = matches!(self, Source::Bash { .. });
        let Some(out) = read(out, nul, stop) else {
            return Vec::new();
        };
        drop(group);
        let out = String::from_utf8_lossy(&out);
        let mut offers = match self {
            Source::Fish(_) => from_fish(&out, folder),
            Source::Bash { .. } => from_bash(&out),
        };
        offers.retain(|o| !o.word.is_empty() && !o.word.contains(char::is_control));
        // `--no-...` stands for more than one.
        offers.retain(|o| !o.word.ends_with("..."));
        offers.sort_by_cached_key(|o| (o.word.to_lowercase(), o.word.clone()));
        offers.dedup_by(|a, b| a.word == b.word);
        offers
    }
}

/// Ends with everything it started.
struct Group(Child);

impl Drop for Group {
    fn drop(&mut self) {
        // Not reaped yet, so the number is still its own.
        process::kill_process_group(self.0.id());
        let _ = self.0.wait();
    }
}

/// All that comes, until the end. None when it is too much, too late or no
/// longer wanted.
fn read(mut out: ChildStdout, nul: bool, stop: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(4);
    // Ends with the pipe, which ends with the process group.
    posture_base_core::spawn::spawn_thread("complete-out", move || {
        let mut chunk = [0u8; 8192];
        loop {
            match out.read(&mut chunk) {
                Ok(n) if n > 0 && tx.send(chunk[..n].to_vec()).is_ok() => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => return,
            }
        }
    });
    let until = Instant::now() + LIMIT;
    let mut all = Vec::new();
    loop {
        if stop() || Instant::now() > until || all.len() > MAX_OUTPUT {
            return None;
        }
        match rx.recv_timeout(LOOK) {
            Ok(chunk) => all.extend_from_slice(&chunk),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Some(all),
        }
        // A program left behind can keep the pipe open.
        if nul && all.ends_with(b"\0\0") {
            return Some(all);
        }
    }
}

fn from_bash(out: &str) -> Vec<Offer> {
    let mut words = out.split('\0');
    let options = words.next().unwrap_or_default();
    let has = |name| options.split(' ').any(|o| o == name);
    // Files and folders are listed here already, and written with quotes.
    if has("filenames") {
        return Vec::new();
    }
    let nospace = has("nospace");
    words
        .map(|word| {
            let whole = word.trim_end();
            Offer {
                word: whole.to_string(),
                note: String::new(),
                open: whole.ends_with('=') || (nospace && whole.len() == word.len()),
            }
        })
        .collect()
}

fn from_fish(out: &str, folder: &Path) -> Vec<Offer> {
    out.lines()
        .filter_map(|line| {
            let (word, note) = line.split_once('\t').unwrap_or((line, ""));
            let is_file = note.is_empty()
                && (word.ends_with('/') || folder.join(word).symlink_metadata().is_ok());
            (!is_file).then(|| Offer {
                word: word.to_string(),
                note: note.chars().filter(|c| !c.is_control()).take(120).collect(),
                open: word.ends_with('='),
            })
        })
        .collect()
}

/// Whether no shell finds anything in `word` to work out.
pub fn is_plain(word: &str) -> bool {
    word.chars()
        .all(|c| c.is_alphanumeric() || "_@%+=:,./-".contains(c))
}

/// The pieces of a word as bash splits it for a completion: `--sort=si` is
/// `--sort`, `=` and `si`.
fn split(word: &str) -> Vec<&str> {
    let breaks = |c: char| c == '=' || c == ':';
    let mut pieces = Vec::new();
    let mut rest = word;
    while let Some(first) = rest.chars().next() {
        let end = rest
            .find(|c| breaks(c) != breaks(first))
            .unwrap_or(rest.len());
        pieces.push(&rest[..end]);
        rest = &rest[end..];
    }
    if pieces.is_empty() {
        pieces.push("");
    }
    pieces
}

/// NixOS has the library in no common folder; its bashrc names it:
/// `. "/nix/store/…/etc/profile.d/bash_completion.sh"`.
fn library_in(bashrc: &str) -> Option<PathBuf> {
    let end = "/etc/profile.d/bash_completion.sh";
    let line = bashrc.lines().find(|line| line.contains(end))?;
    let before = &line[..line.find(end)?];
    let root = &before[before.rfind(['"', '\'', ' ']).map_or(0, |at| at + 1)..];
    root.starts_with('/')
        .then(|| Path::new(root).join("share/bash-completion/bash_completion"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_split_as_bash_splits_it() {
        assert_eq!(split("--sort=si"), ["--sort", "=", "si"]);
        assert_eq!(split("--sort="), ["--sort", "="]);
        assert_eq!(split("host::a"), ["host", "::", "a"]);
        assert_eq!(split(""), [""]);
    }

    #[test]
    fn only_words_without_a_meaning_to_a_shell_are_plain() {
        for word in ["", "--sort=si", "origin/main", "å-b", "HEAD@1"] {
            assert!(is_plain(word), "{word}");
        }
        for word in [
            "$(id)", "`id`", "a b", "~", "*", "a;b", "a\nb", "{a,b}", "'", "\\",
        ] {
            assert!(!is_plain(word), "{word}");
        }
    }

    #[test]
    fn the_library_is_found_in_the_bashrc_of_nixos() {
        let found = library_in("x\n  . \"/nix/store/a-b/etc/profile.d/bash_completion.sh\"\n");
        let library = "/nix/store/a-b/share/bash-completion/bash_completion";
        assert_eq!(found.as_deref(), Some(Path::new(library)));
        assert_eq!(library_in("nothing"), None);
    }

    #[test]
    fn descriptions_come_from_fish_and_files_do_not() {
        let out = "--guess\tGuess the branch\nsrc/\nplain\n--sort=\tOrder\n";
        let offers = from_fish(out, Path::new("/nonexistent"));
        let words: Vec<_> = offers.iter().map(|o| (o.word.as_str(), o.open)).collect();
        assert_eq!(
            words,
            [("--guess", false), ("plain", false), ("--sort=", true)]
        );
        assert_eq!(offers[0].note, "Guess the branch");
    }
}
