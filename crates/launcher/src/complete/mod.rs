//! Completing a word of the command line (`>`): commands, files, folders and
//! variables.
//!
//! | module | holds |
//! |---|---|
//! | `line.rs` | reading the line: the word at the cursor and what it may be |
//! | `quote.rs` | writing a name so that the shell reads it back, and showing one |
//! | `files.rs` | what is in a folder |
//! | `commands.rs` | the programs on the PATH |
//! | `programs.rs` | the options and subcommands of a program, when Tab asks |
//!
//! What is typed is never run, and nothing in it is evaluated but `~` and the
//! variables of the environment. [`Completer::ask`] answers from a worker,
//! since any folder may be on a network that does not answer: the worker then
//! waits alone, and no other one is sent to that folder until it is back.

mod commands;
mod files;
mod line;
mod programs;
mod quote;
#[cfg(test)]
mod tests;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use commands::Commands;
use files::{FileKind, LastFolder, Listing};
use line::{Context, Place, Word};
use programs::{Offer, Source};
use quote::{Quote, Shell};

/// Rows an answer has at most; [`Answer::total`] says how many there are.
pub const MAX_LISTED: usize = 50;

/// Links looked up for one answer. The rest are listed as what they are.
const MAX_LINKS: usize = 500;

/// A folder that has kept a worker this long gets no second one.
const STUCK_AFTER: Duration = Duration::from_millis(250);

/// Workers that may wait at once, whatever for.
const MAX_WORKERS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Program,
    Folder,
    File,
    Variable,
    /// An option or another word that the program takes.
    Argument,
}

/// One way to complete the word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    name: Vec<u8>,
    pub kind: Kind,
    /// The name as it can be shown.
    pub shown: String,
    /// What it does, when the program's completions say so.
    pub note: String,
    /// More of the word follows it.
    open: bool,
}

/// A change to the line: `text` in place of the bytes `from..to`, and then
/// the cursor at `cursor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub from: usize,
    pub to: usize,
    pub text: String,
    pub cursor: usize,
}

impl Edit {
    pub fn apply(&self, line: &str) -> String {
        format!("{}{}{}", &line[..self.from], self.text, &line[self.to..])
    }
}

/// What can stand at the cursor of `line`.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub line: String,
    pub cursor: usize,
    pub list: Vec<Match>,
    pub total: usize,
    /// How many characters of each name are typed already.
    pub typed: usize,
    /// Nothing of the word is typed: a list to show only when asked for.
    pub quiet: bool,
    /// What Tab does first: all that the matches have in common.
    pub common: Option<Edit>,
    /// The same as text to show after the cursor, at the end of the line.
    pub hint: Option<String>,
    /// Another answer follows, when the links among the matches are followed.
    pub more: bool,
    /// The program may know more ([`Completer::ask_program`]).
    pub can_ask: bool,
    word: Option<Word>,
    shell: Option<Shell>,
}

impl Answer {
    /// The change that takes match `index` of the list.
    pub fn take(&self, index: usize) -> Option<Edit> {
        let m = self.list.get(index)?;
        edit(self.word.as_ref()?, &self.line, self.shell?, m)
    }
}

/// Where and by what a command is run.
#[derive(Clone, Debug)]
pub struct Setup {
    pub shell: String,
    pub path: String,
    /// The home folder, in which every command starts.
    pub home: PathBuf,
    /// Where shared files are, `XDG_DATA_DIRS`.
    pub data: String,
}

impl Setup {
    /// What a command run from the launcher gets. Asks the compositor, so
    /// once, and not on the main thread.
    pub fn here() -> &'static Setup {
        static HERE: OnceLock<Setup> = OnceLock::new();
        HERE.get_or_init(|| Setup {
            shell: crate::user_shell(),
            path: posture_base_core::sway::ipc::compositor_var("PATH")
                .or_else(|| std::env::var("PATH").ok())
                .unwrap_or_default(),
            // A command cannot start in a folder that is not there.
            home: posture_base_core::paths::home()
                .filter(|home| home.is_dir())
                .unwrap_or_else(|| "/".into()),
            data: posture_base_core::sway::ipc::compositor_var("XDG_DATA_DIRS")
                .or_else(|| std::env::var("XDG_DATA_DIRS").ok())
                .unwrap_or_default(),
        })
    }
}

/// What a program offered last. Typing on goes through these, and starts
/// nothing.
struct Offers {
    /// The line up to the part of the word that they complete.
    before: String,
    typed: String,
    list: Vec<Offer>,
}

type Read = dyn Fn(&Path, &dyn Fn() -> bool) -> io::Result<Listing> + Send + Sync;

struct Shared {
    latest: AtomicU64,
    /// The folders being read, and since when.
    reading: Mutex<Vec<(PathBuf, Instant)>>,
    workers: Mutex<usize>,
    last: LastFolder,
    commands: Commands,
    read: Box<Read>,
    setup: Option<Setup>,
    /// Who knows the words of programs; None for the one on this computer.
    source: Option<Source>,
    offers: Mutex<Option<Offers>>,
}

/// Finds completions on a worker. One for each command line.
#[derive(Clone)]
pub struct Completer {
    shared: Arc<Shared>,
}

impl Default for Completer {
    fn default() -> Self {
        Self::with(None, Box::new(files::read))
    }
}

/// Counts a worker for as long as it runs.
struct Working(Arc<Shared>);

impl Drop for Working {
    fn drop(&mut self) {
        *self.0.workers.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    }
}

/// Holds a folder in [`Shared::reading`].
struct Reading<'a>(&'a Shared, PathBuf);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        let mut reading = self.0.reading.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = reading.iter().position(|(d, _)| *d == self.1) {
            reading.swap_remove(at);
        }
    }
}

impl Completer {
    fn with(setup: Option<Setup>, read: Box<Read>) -> Self {
        Completer {
            shared: Arc::new(Shared {
                latest: AtomicU64::new(0),
                reading: Mutex::default(),
                workers: Mutex::default(),
                last: LastFolder::default(),
                commands: Commands::default(),
                read,
                setup,
                source: None,
                offers: Mutex::default(),
            }),
        }
    }

    /// Complete `line` at the byte `cursor`. Whoever asked before gets no
    /// further answer. No answer at all comes while a folder does not answer.
    pub fn ask(&self, line: &str, cursor: usize) -> async_channel::Receiver<Answer> {
        self.work(line, cursor, false)
    }

    /// Ask the program of `line` itself what can stand at `cursor`, because
    /// Tab was pressed. Its completions are a program that runs for a moment.
    /// The answer has no matches when it knows none.
    pub fn ask_program(&self, line: &str, cursor: usize) -> async_channel::Receiver<Answer> {
        self.work(line, cursor, true)
    }

    fn work(&self, line: &str, cursor: usize, program: bool) -> async_channel::Receiver<Answer> {
        let (tx, rx) = async_channel::bounded(2);
        let shared = self.shared.clone();
        let turn = shared.latest.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut workers = shared.workers.lock().unwrap_or_else(|e| e.into_inner());
            if *workers >= MAX_WORKERS {
                log::debug!("complete: every worker waits for a folder");
                return rx;
            }
            *workers += 1;
        }
        let line = line.to_string();
        let working = Working(shared);
        posture_base_core::spawn::spawn_thread("complete", move || {
            let working = working;
            let shared = &*working.0;
            let stop = || shared.latest.load(Ordering::Acquire) != turn;
            shared.answer(&line, cursor, program, &stop, &mut |answer| {
                if !stop() {
                    let _ = tx.send_blocking(answer);
                }
            });
        });
        rx
    }

    /// Stop looking, and forget the folder read last.
    pub fn rest(&self) {
        self.shared.latest.fetch_add(1, Ordering::AcqRel);
        self.shared.last.forget();
        *self.shared.offers() = None;
    }

    /// Read the commands now, so that the first letter finds them.
    pub fn warm(&self) {
        let _ = self.ask("a", 1);
    }
}

/// What was found for a word: the word as it was read, and all that matches.
struct Found {
    word: Word,
    matches: Vec<(Vec<u8>, FoundKind)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FoundKind {
    Program,
    File(FileKind),
}

impl Shared {
    fn answer(
        &self,
        line: &str,
        cursor: usize,
        program: bool,
        stop: &dyn Fn() -> bool,
        send: &mut dyn FnMut(Answer),
    ) {
        let setup = self.setup.as_ref().unwrap_or_else(|| Setup::here());
        let shell = Shell::of(&setup.shell);
        let home = setup.home.to_string_lossy().into_owned();
        let context = Context {
            shell,
            folder: &setup.home,
            var: &|name| match name {
                "HOME" => Some(home.clone()),
                "PATH" => Some(setup.path.clone()),
                _ => std::env::var(name).ok(),
            },
            home_of: &home_of,
        };
        let mut none = Answer {
            line: line.to_string(),
            cursor,
            shell: Some(shell),
            ..Answer::default()
        };
        let Some(word) = line::word_at(line, cursor, &context) else {
            return send(none);
        };
        if word.variable.is_some() {
            return send(variables(none, word));
        }
        if word.tilde {
            return send(home_folder(none, word));
        }
        let question = question(line, &word);
        if program {
            let offers = question.as_ref().and_then(|words| {
                let folder = word.folder.as_deref()?;
                let source = self.source.as_ref().or_else(|| Source::here(setup))?;
                Some(source.ask(words, folder, setup, stop))
            });
            if !stop() {
                *self.offers() = offers.and_then(|list| Offers::new(line, &word, list));
                send(self.offered(&none, &word).unwrap_or(none));
            }
            return;
        }
        none.can_ask =
            question.is_some() && (self.source.is_some() || Source::here(setup).is_some());
        if question.is_some()
            && let Some(answer) = self.offered(&none, &word)
        {
            return send(answer);
        }
        let mut found = match self.look(word.clone(), setup, stop) {
            Ok(found) => found,
            Err(Stuck) => return,
        };
        if found.matches.is_empty()
            && let Some(value) = word.after_equals()
        {
            found = match self.look(value, setup, stop) {
                Ok(found) => found,
                Err(Stuck) => return,
            };
        }
        if stop() {
            return;
        }
        let links = |f: &Found| {
            let is_link = |(_, k): &&(Vec<u8>, FoundKind)| *k == FoundKind::File(FileKind::Link);
            f.matches.iter().take(MAX_LISTED).any(|m| is_link(&m))
        };
        if !links(&found) {
            return send(files_answer(none, found, false));
        }
        // The names now, and what the links lead to when that is known.
        let mut first = files_answer(none.clone(), Found { ..clone(&found) }, true);
        first.more = true;
        send(first);
        let Some(dir) = files::folder_of(found.word.dir(), found.word.folder.as_deref()) else {
            return;
        };
        let Ok(_reading) = self.begin_reading(&dir) else {
            return;
        };
        for (name, kind) in found.matches.iter_mut().take(MAX_LISTED) {
            if *kind == FoundKind::File(FileKind::Link) {
                *kind = FoundKind::File(files::follow(&files::path_of(&dir, name)));
            }
        }
        send(files_answer(none, found, false));
    }

    fn offers(&self) -> std::sync::MutexGuard<'_, Option<Offers>> {
        self.offers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The program's words from last time that still fit, if any do.
    fn offered(&self, none: &Answer, word: &Word) -> Option<Answer> {
        let offers = self.offers();
        let offers = offers.as_ref()?;
        let typed = none.line[..none.cursor].strip_prefix(offers.before.as_str())?;
        if !typed.starts_with(offers.typed.as_str()) || !programs::is_plain(typed) {
            return None;
        }
        let fit = |o: &&Offer| o.word.starts_with(typed);
        let list: Vec<Match> = offers.list.iter().filter(fit).map(offer_match).collect();
        if list.is_empty() {
            return None;
        }
        let mut word = word.clone();
        let at = word.text.len() - typed.len();
        (word.path_at, word.name_at, word.of_program) = (at, at, true);
        word.name_raw = Some((offers.before.len(), Quote::None));
        Some(offers_answer(none.clone(), word, list))
    }

    fn look(&self, word: Word, setup: &Setup, stop: &dyn Fn() -> bool) -> Result<Found, Stuck> {
        let none = |word| {
            Ok(Found {
                word,
                matches: Vec::new(),
            })
        };
        let own_word = word.path_at == 0;
        if own_word && word.text.starts_with(b"-") {
            return none(word);
        }
        let is_command = word.place == Place::Command && own_word;
        if is_command && word.dir().is_empty() {
            if word.text.is_empty() {
                return none(word);
            }
            let config = posture_base_core::paths::config_dir();
            let all = self
                .commands
                .all(&setup.path, Shell::of(&setup.shell), config.as_deref());
            let names = all.iter().map(|n| (n.as_bytes(), FoundKind::Program));
            let matches = matching(names, word.name());
            return Ok(Found { word, matches });
        }
        let Some(dir) = files::folder_of(word.dir(), word.folder.as_deref()) else {
            return none(word);
        };
        let reading = self.begin_reading(&dir)?;
        let listing = match self.listing(&dir, stop) {
            Ok(listing) => listing,
            Err(e) => {
                log::debug!("complete: cannot read a folder: {}", e.kind());
                return none(word);
            }
        };
        let shell = Shell::of(&setup.shell);
        let hidden = word.name().starts_with(b".");
        let names = listing
            .entries
            .iter()
            .filter(|(name, _)| hidden || !name.starts_with(b"."))
            .filter(|(name, _)| quote::write(name, shell, Quote::None, true).is_some())
            .map(|(name, kind)| (name.as_slice(), FoundKind::File(*kind)));
        let mut matches = matching(names, word.name());
        if word.name() == b".." {
            matches.insert(0, (b"..".to_vec(), FoundKind::File(FileKind::Folder)));
        }
        let folders_only = own_word
            && matches!(&word.place, Place::Argument(words)
                if matches!(words[0].as_deref(), Some("cd" | "pushd" | "rmdir")));
        if folders_only || is_command {
            let mut looked = 0;
            matches.retain_mut(|(name, kind)| {
                if stop() || looked > MAX_LINKS {
                    return *kind != FoundKind::File(FileKind::File);
                }
                let path = files::path_of(&dir, name);
                if *kind == FoundKind::File(FileKind::Link) {
                    looked += 1;
                    *kind = FoundKind::File(files::follow(&path));
                }
                if *kind == FoundKind::File(FileKind::Folder) {
                    return true;
                }
                looked += usize::from(is_command);
                let runs = is_command && files::is_program(&path);
                if runs {
                    *kind = FoundKind::Program;
                }
                runs
            });
        }
        drop(reading);
        Ok(Found { word, matches })
    }

    /// Note that `dir` is being read, unless it, a folder in it or one above
    /// it already keeps a worker waiting.
    fn begin_reading(&self, dir: &Path) -> Result<Reading<'_>, Stuck> {
        let mut reading = self.reading.lock().unwrap_or_else(|e| e.into_inner());
        let stuck = reading.iter().any(|(other, since)| {
            since.elapsed() > STUCK_AFTER && (other.starts_with(dir) || dir.starts_with(other))
        });
        if stuck {
            return Err(Stuck);
        }
        reading.push((dir.to_path_buf(), Instant::now()));
        Ok(Reading(self, dir.to_path_buf()))
    }

    fn listing(&self, dir: &Path, stop: &dyn Fn() -> bool) -> io::Result<Arc<Listing>> {
        let stamp = files::stamp(dir);
        if let Some(stamp) = stamp
            && let Some(kept) = self.last.get(dir, stamp)
        {
            return Ok(kept);
        }
        let listing = Arc::new((self.read)(dir, stop)?);
        if let Some(stamp) = stamp {
            self.last.keep(dir, stamp, &listing);
        }
        Ok(listing)
    }
}

/// The words up to the cursor, to ask their program about the last one. None
/// when they are not for a program, or say more than they are.
fn question(line: &str, word: &Word) -> Option<Vec<String>> {
    let Place::Argument(before) = &word.place else {
        return None;
    };
    let mut words: Vec<String> = before.iter().cloned().collect::<Option<_>>()?;
    let typed = std::str::from_utf8(&word.text).ok()?;
    // As it stands in the line: no quotes, no variable.
    let written = line[..word.cursor].ends_with(typed) && word.quote == Quote::None;
    let own = matches!(words[0].as_str(), "cd" | "pushd" | "rmdir");
    words.push(typed.to_string());
    let plain = words.iter().all(|w| programs::is_plain(w)) && !words[0].starts_with('-');
    (written && !own && plain && !words[0].is_empty()).then_some(words)
}

impl Offers {
    fn new(line: &str, word: &Word, mut list: Vec<Offer>) -> Option<Offers> {
        let typed = std::str::from_utf8(&word.text).ok()?;
        // They complete the word, or what stands after its last `=` or `:`.
        let whole = list.iter().any(|o| o.word.starts_with(typed));
        let at = if whole {
            0
        } else {
            typed.rfind(['=', ':']).map_or(0, |at| at + 1)
        };
        let typed = &typed[at..];
        list.retain(|o| o.word.starts_with(typed));
        (!list.is_empty()).then(|| Offers {
            before: line[..word.cursor - typed.len()].to_string(),
            typed: typed.to_string(),
            list,
        })
    }
}

fn offer_match(offer: &Offer) -> Match {
    Match {
        name: offer.word.clone().into_bytes(),
        kind: Kind::Argument,
        shown: offer.word.clone(),
        note: offer.note.clone(),
        open: offer.open,
    }
}

fn offers_answer(none: Answer, word: Word, mut list: Vec<Match>) -> Answer {
    let shell = none.shell.unwrap_or(Shell::Sh);
    let common = match list.as_slice() {
        [one] => edit(&word, &none.line, shell, one),
        many => {
            let names: Vec<_> = many
                .iter()
                .map(|m| (m.name.clone(), FoundKind::Program))
                .collect();
            let common = in_common(&names);
            (common.len() > word.name().len())
                .then(|| place(&word, &none.line, shell, common, Tail::Open))
                .flatten()
        }
    };
    let total = list.len();
    list.truncate(MAX_LISTED);
    Answer {
        hint: common.as_ref().and_then(|edit| hint_of(edit, &none, &word)),
        typed: String::from_utf8_lossy(word.name()).chars().count(),
        total,
        list,
        common,
        word: Some(word),
        ..none
    }
}

/// A folder that has not answered another worker.
struct Stuck;

fn clone(found: &Found) -> Found {
    Found {
        word: found.word.clone(),
        matches: found.matches.clone(),
    }
}

/// The names that begin with `typed`, in alphabetical order; with no regard to
/// upper and lower case when none does as it is written.
fn matching<'a>(
    names: impl Iterator<Item = (&'a [u8], FoundKind)> + Clone,
    typed: &[u8],
) -> Vec<(Vec<u8>, FoundKind)> {
    let mut found: Vec<(Vec<u8>, FoundKind)> = names
        .clone()
        .filter(|(name, _)| name.starts_with(typed))
        .map(|(name, kind)| (name.to_vec(), kind))
        .collect();
    if found.is_empty()
        && let Ok(typed) = std::str::from_utf8(typed)
    {
        found = names
            .filter(|(name, _)| {
                std::str::from_utf8(name).is_ok_and(|n| same_start(n, typed).is_some())
            })
            .map(|(name, kind)| (name.to_vec(), kind))
            .collect();
    }
    found.sort_by_cached_key(|(name, _)| {
        (String::from_utf8_lossy(name).to_lowercase(), name.clone())
    });
    found
}

/// The bytes of `name` that are `typed` but for upper and lower case.
fn same_start(name: &str, typed: &str) -> Option<usize> {
    let mut chars = name.char_indices();
    for t in typed.chars() {
        let (_, n) = chars.next()?;
        if n != t && !n.to_lowercase().eq(t.to_lowercase()) {
            return None;
        }
    }
    Some(chars.next().map_or(name.len(), |(at, _)| at))
}

/// What every name begins with, in whole characters.
fn in_common(matches: &[(Vec<u8>, FoundKind)]) -> &[u8] {
    let Some(((first, _), rest)) = matches.split_first() else {
        return b"";
    };
    let mut length = first.len();
    for (name, _) in rest {
        let same = first.iter().zip(name).take_while(|(a, b)| a == b).count();
        length = length.min(same);
    }
    // The next byte continues a character: that one is not whole.
    while length > 0 && first.get(length).is_some_and(|b| b & 0xc0 == 0x80) {
        length -= 1;
    }
    &first[..length]
}

fn to_match((name, kind): (Vec<u8>, FoundKind)) -> Match {
    Match {
        shown: quote::shown(&name),
        name,
        kind: match kind {
            FoundKind::Program => Kind::Program,
            FoundKind::File(FileKind::Folder) => Kind::Folder,
            FoundKind::File(_) => Kind::File,
        },
        note: String::new(),
        open: false,
    }
}

/// `waiting`: a link among the matches may still turn out to be a folder.
fn files_answer(none: Answer, found: Found, waiting: bool) -> Answer {
    let Found { word, matches } = found;
    let shell = none.shell.unwrap_or(Shell::Sh);
    let common = match matches.as_slice() {
        [] => None,
        [_] if waiting => None,
        [one] => edit(&word, &none.line, shell, &to_match(one.clone())),
        many => {
            let common = in_common(many);
            let adds = common.len() >= word.name().len() && common != word.name();
            adds.then(|| place(&word, &none.line, shell, common, Tail::Open))
                .flatten()
        }
    };
    let hint = common.as_ref().and_then(|edit| hint_of(edit, &none, &word));
    Answer {
        total: matches.len(),
        typed: String::from_utf8_lossy(word.name()).chars().count(),
        quiet: word.name().is_empty() && word.dir().is_empty(),
        list: matches.into_iter().take(MAX_LISTED).map(to_match).collect(),
        common,
        hint,
        word: Some(word),
        ..none
    }
}

/// What `edit` adds, when all it does is to add at the end of the line.
fn hint_of(edit: &Edit, answer: &Answer, word: &Word) -> Option<String> {
    let adds = edit.from == answer.cursor && answer.cursor == answer.line.len();
    let text = edit.text.trim_end();
    (adds && !text.is_empty() && !(word.name().is_empty() && word.dir().is_empty()))
        .then(|| text.to_string())
}

fn variables(none: Answer, word: Word) -> Answer {
    let typed = word.variable.clone().unwrap_or_default();
    let mut names: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| name.starts_with(&typed))
        .filter(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    names.sort_unstable();
    let matches: Vec<_> = names
        .into_iter()
        .map(|n| (n.into_bytes(), FoundKind::Program))
        .collect();
    let list: Vec<Match> = matches
        .iter()
        .take(MAX_LISTED)
        .map(|m| Match {
            kind: Kind::Variable,
            ..to_match(m.clone())
        })
        .collect();
    let common = match list.as_slice() {
        [] => None,
        [one] => variable_edit(&word, &none.line, one),
        _ => {
            let common = in_common(&matches);
            let text = String::from_utf8_lossy(&common[typed.len()..]).into_owned();
            (!text.is_empty()).then(|| insert(&none, text))
        }
    };
    let hint = common.as_ref().and_then(|edit| hint_of(edit, &none, &word));
    Answer {
        total: matches.len(),
        typed: typed.len(),
        list,
        common,
        hint,
        word: Some(word),
        ..none
    }
}

fn insert(answer: &Answer, text: String) -> Edit {
    Edit {
        from: answer.cursor,
        to: answer.cursor,
        cursor: answer.cursor + text.len(),
        text,
    }
}

/// A folder's variable goes on with a slash; any other ends the word.
fn variable_edit(word: &Word, line: &str, m: &Match) -> Option<Edit> {
    let typed = word.variable.as_deref()?.len();
    let mut text = String::from_utf8(m.name.get(typed..)?.to_vec()).ok()?;
    let next = line[word.cursor..].chars().next();
    let name = std::str::from_utf8(&m.name).ok()?;
    let is_path = std::env::var(name).is_ok_and(|v| v.starts_with('/') && !v.contains(':'));
    if is_path && next != Some('/') {
        text.push('/');
    } else if !is_path && word.quote == Quote::None && next.is_none() {
        text.push(' ');
    }
    Some(Edit {
        from: word.cursor,
        to: word.cursor,
        cursor: word.cursor + text.len(),
        text,
    })
}

/// `~` is the home folder: Tab goes into it.
fn home_folder(none: Answer, word: Word) -> Answer {
    if word.end != word.cursor {
        return none;
    }
    let edit = insert(&none, "/".to_string());
    Answer {
        hint: hint_of(&edit, &none, &word),
        common: Some(edit),
        ..none
    }
}

/// How a completed name goes on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    /// More of the name is to come.
    Open,
    /// More of the path is.
    Folder,
    /// The word is done.
    End,
}

fn edit(word: &Word, line: &str, shell: Shell, m: &Match) -> Option<Edit> {
    match m.kind {
        Kind::Variable => variable_edit(word, line, m),
        Kind::Folder => place(word, line, shell, &m.name, Tail::Folder),
        Kind::Argument if m.open => place(word, line, shell, &m.name, Tail::Open),
        Kind::Program | Kind::File | Kind::Argument => place(word, line, shell, &m.name, Tail::End),
    }
}

/// Write `name` in place of the last part of the word's path.
fn place(word: &Word, line: &str, shell: Shell, name: &[u8], tail: Tail) -> Option<Edit> {
    let typed = word.name();
    // Only what is missing, or the name again when it is written otherwise.
    let (from, quote, missing) = match name.strip_prefix(typed) {
        Some(missing) => (word.cursor, word.quote, missing),
        None => {
            let (at, quote) = word.name_raw?;
            (at, quote, name)
        }
    };
    let whole = missing.len() == name.len();
    let at_start = whole && word.name_at == word.path_at;
    let mut text = String::new();
    // A name that would read as an option.
    if at_start && name.starts_with(b"-") && !word.of_program && word.place != Place::Command {
        text.push_str("./");
    }
    text.push_str(&quote::write(missing, shell, quote, at_start)?);

    let after = line[word.cursor..word.end].to_string();
    let mut goes_on = missing.to_vec();
    if tail == Tail::Folder {
        goes_on.push(b'/');
    }
    let rest: Option<Vec<u8>> = word
        .rest
        .as_ref()
        .map(|rest| rest.iter().map(|(b, _)| *b).collect());
    // What stands after the cursor already says it: go past that.
    if from == word.cursor
        && !goes_on.is_empty()
        && let (Some(rest), Some(said)) = (&word.rest, &rest)
        && said.starts_with(&goes_on)
        && said.len() > goes_on.len()
    {
        let past = rest[goes_on.len() - 1].1;
        return Some(Edit {
            from: past,
            to: past,
            text: String::new(),
            cursor: past,
        });
    }
    let replaces = rest.is_some_and(|rest| goes_on.starts_with(&rest));
    if !replaces {
        // Something else follows in the same word: it stays.
        if from != word.cursor && quote != word.quote {
            return None;
        }
        let slash_follows = tail == Tail::Folder && after.starts_with('/');
        if tail == Tail::Folder && !slash_follows {
            text.push('/');
        }
        return Some(Edit {
            from,
            to: word.cursor + usize::from(slash_follows),
            cursor: from + text.len() + usize::from(slash_follows),
            text: if slash_follows { text + "/" } else { text },
        });
    }
    if tail == Tail::Folder {
        text.push('/');
    }
    let mut cursor = from + text.len();
    let mut to = word.end;
    let closed = !after.is_empty();
    if tail == Tail::End || closed {
        text.push_str(quote.closer());
    }
    if tail == Tail::End {
        match line[word.end..].chars().next() {
            // Past the space that is there.
            Some(c @ (' ' | '\t')) => {
                text.push(c);
                to += 1;
            }
            Some(')' | '`' | ';') => {}
            _ => text.push(' '),
        }
        cursor = from + text.len();
    }
    Some(Edit {
        from,
        to,
        text,
        cursor,
    })
}

/// The home folder of `user`, from the computer's own list of users.
fn home_of(user: &str) -> Option<String> {
    let users = std::fs::read_to_string("/etc/passwd").ok()?;
    users.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next() == Some(user)).then(|| fields.nth(4).map(str::to_string))?
    })
}
