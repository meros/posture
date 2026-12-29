//! The commands there are: the programs on the PATH, and what the shell has
//! built in.
//!
//! Aliases are not among them. `zsh -c` and `bash -c` read no `.zshrc` or
//! `.bashrc`, so a command that is run from here does not know them. Fish
//! finds its functions in every shell, and they are files.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::files;
use super::quote::Shell;

const POSIX: &[&str] = &[
    "alias", "cd", "command", "echo", "eval", "exec", "export", "false", "printf", "pwd", "read",
    "set", "source", "test", "time", "trap", "true", "type", "ulimit", "umask", "unset", "wait",
];
const FISH: &[&str] = &[
    "and",
    "begin",
    "builtin",
    "cd",
    "command",
    "echo",
    "eval",
    "exec",
    "false",
    "functions",
    "math",
    "not",
    "or",
    "printf",
    "pwd",
    "random",
    "read",
    "set",
    "source",
    "string",
    "test",
    "time",
    "true",
    "type",
    "ulimit",
    "wait",
];

type Stamps = Vec<(PathBuf, Option<(u64, u64, i64, i64)>)>;

/// The commands on a PATH, kept until one of its folders changes.
#[derive(Default)]
pub struct Commands(Mutex<Option<(Stamps, Arc<Vec<String>>)>>);

impl Commands {
    /// Every command, in alphabetical order. Reads the disk.
    pub fn all(&self, path: &str, shell: Shell, config: Option<&Path>) -> Arc<Vec<String>> {
        let functions = (shell == Shell::Fish)
            .then(|| config.map(|c| c.join("fish/functions")))
            .flatten();
        let stamps: Stamps = path
            .split(':')
            // A relative folder on the PATH means another one in each place.
            .filter(|d| d.starts_with('/'))
            .map(PathBuf::from)
            .chain(functions.clone())
            .map(|d| {
                let stamp = files::stamp(&d);
                (d, stamp)
            })
            .collect();
        if let Some((then, all)) = &*self.0.lock().unwrap_or_else(|e| e.into_inner())
            && *then == stamps
        {
            return all.clone();
        }
        let built_in = if shell == Shell::Fish { FISH } else { POSIX };
        let mut all: Vec<String> = built_in.iter().map(|c| c.to_string()).collect();
        for (dir, _) in &stamps {
            let is_functions = Some(dir) == functions.as_ref();
            let Ok(listing) = files::read(dir, &|| false) else {
                continue;
            };
            for (name, _) in &listing.entries {
                let Ok(name) = std::str::from_utf8(name) else {
                    continue;
                };
                if is_functions {
                    all.extend(name.strip_suffix(".fish").map(str::to_string));
                } else if files::is_program(&dir.join(name)) {
                    all.push(name.to_string());
                }
            }
        }
        all.sort_unstable();
        all.dedup();
        let all = Arc::new(all);
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some((stamps, all.clone()));
        all
    }
}
