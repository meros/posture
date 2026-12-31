//! Which app opens a link, a folder, a picture: what it is now, and choosing
//! another.
//!
//! The one place that knows. The settings read and write it here, and
//! whatever in Posture opens something goes through [`open`], so it opens
//! where any other program would open it.
//!
//! The choice is in `~/.config/mimeapps.list`, and for the terminal in
//! `~/.config/xdg-terminals.list`. Neither file is Posture's. So:
//!
//! - Only the lines of the chosen types change ([`lines`]). A link stays a
//!   link, and one into the Nix store is never written ([`Hold`]).
//! - What a line said before is noted first, in [`RECORD`], so that a reset
//!   takes back what was chosen here and nothing else. When it cannot be
//!   noted, nothing is changed.
//! - After a change everything is read again, all lists there are: a list for
//!   one desktop (`sway-mimeapps.list`) wins over the general one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use posture_base_core::fs::{self as files, Hold};

use super::entries::{Entry, Session, is_program};

mod lines;
mod open;
mod opens;
#[cfg(test)]
mod tests;

use lines::Change;
pub use open::{open, open_now};
pub use opens::Places;

/// In `~/.local/state/posture`.
const RECORD: &str = "default-apps.json";

// ── What can be chosen ──────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Web,
    Email,
    Folders,
    Pictures,
    Videos,
    Music,
    Pdf,
    Text,
    Terminal,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Web,
        Kind::Email,
        Kind::Folders,
        Kind::Pictures,
        Kind::Videos,
        Kind::Music,
        Kind::Pdf,
        Kind::Text,
        Kind::Terminal,
    ];

    /// The types it is about. The first says which apps can be chosen, and
    /// which one is.
    fn types(self) -> &'static [&'static str] {
        match self {
            Kind::Web => &[
                "x-scheme-handler/https",
                "x-scheme-handler/http",
                "text/html",
            ],
            Kind::Email => &["x-scheme-handler/mailto"],
            Kind::Folders => &["inode/directory"],
            Kind::Pictures => &["image/png", "image/jpeg", "image/gif", "image/webp"],
            Kind::Videos => &[
                "video/mp4",
                "video/x-matroska",
                "video/webm",
                "video/quicktime",
            ],
            Kind::Music => &[
                "audio/mpeg",
                "audio/flac",
                "audio/x-vorbis+ogg",
                "audio/x-wav",
            ],
            Kind::Pdf => &["application/pdf"],
            Kind::Text => &["text/plain"],
            Kind::Terminal => &[],
        }
    }

    /// What `app` is chosen for: with a family of types, those of it that it
    /// says it can open.
    fn chosen_for(self, app: &Entry) -> Vec<String> {
        let family = match self {
            Kind::Pictures => "image/",
            Kind::Videos => "video/",
            Kind::Music => "audio/",
            _ => return self.types().iter().map(|t| t.to_string()).collect(),
        };
        let mut types: Vec<String> = Vec::new();
        for of in app.types.iter().filter(|t| t.starts_with(family)) {
            if !types.contains(of) {
                types.push(of.clone());
            }
        }
        types
    }
}

/// An app that can be chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: String,
}

/// Why a row cannot be changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lock {
    /// Home Manager keeps the list.
    Store,
    /// This list wins over the one that a choice goes to.
    Wins(PathBuf),
    /// The list cannot be written.
    Closed(PathBuf),
    /// The list has a line that no program can read, so none reads it at all.
    Broken(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: Kind,
    /// By name.
    pub apps: Vec<App>,
    /// The one of `apps` that opens it now.
    pub now: Option<usize>,
    /// The name of another app, which opens some of it.
    pub partly: Option<String>,
    pub lock: Option<Lock>,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The terminal has none when nothing would read the choice.
    pub rows: Vec<Row>,
    /// Something was chosen here, and a reset takes it back.
    pub chosen: bool,
    /// The choices as Home Manager options.
    pub nix: String,
}

// ── What was chosen here ────────────────────────────────────────────────

/// What was changed in one list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    /// The whole list before and after, for as long as nobody else writes it.
    whole: Option<Whole>,
    /// By type. The list of terminals has one, without a name.
    lines: BTreeMap<String, Change>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Whole {
    /// `None`: there was no such file.
    before: Option<String>,
    after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    mime: Kept,
    #[serde(default)]
    terminal: Kept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Mime,
    Terminal,
}

impl Record {
    fn of(&mut self, which: Which) -> &mut Kept {
        match which {
            Which::Mime => &mut self.mime,
            Which::Terminal => &mut self.terminal,
        }
    }
}

/// What a reset took away.
#[derive(Clone, Debug, Default)]
pub struct Undo {
    record: Record,
    lists: Vec<Taken>,
    /// Why not everything could be taken back: a sentence to show.
    pub left: Option<String>,
}

#[derive(Clone, Debug)]
struct Taken {
    which: Which,
    was: Option<String>,
    is: Option<String>,
}

// ── Reading and writing ─────────────────────────────────────────────────

/// A computer and a home, as far as this goes: the tests make their own.
struct Here {
    places: Places,
    apps: Vec<Entry>,
    /// Where programs are.
    path: Vec<PathBuf>,
    record: PathBuf,
    store: PathBuf,
}

/// One change at a time.
static ONE: Mutex<()> = Mutex::new(());

fn here() -> Option<Here> {
    let session = Session::current();
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let system = var("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    Some(Here {
        apps: super::refresh().all().to_vec(),
        places: Places {
            config: posture_base_core::paths::config_dir()?,
            system: std::env::split_paths(&system).collect(),
            apps: session.dirs,
            desktops: session.desktops,
        },
        path: session.path,
        record: posture_base_core::paths::app_state_dir(RECORD),
        store: "/nix/store".into(),
    })
}

/// The files that decide what [`read`] says and that change while a page is
/// open.
pub fn watched() -> Vec<PathBuf> {
    let Some(config) = posture_base_core::paths::config_dir() else {
        return Vec::new();
    };
    let places = Places {
        system: Vec::new(),
        apps: Vec::new(),
        desktops: Session::current().desktops,
        config,
    };
    ["mimeapps.list", "xdg-terminals.list"]
        .iter()
        .flat_map(|name| places.in_folder(&places.config, name).collect::<Vec<_>>())
        .collect()
}

/// What opens what now. Reads files: for a worker.
pub fn read() -> State {
    here().map(|h| h.read()).unwrap_or_default()
}

/// Have `kind` open in the app `id`. For a worker. An error is a sentence to
/// show.
pub fn choose(kind: Kind, id: &str) -> Result<(), String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    home()?.choose(kind, id)
}

/// Take back what was chosen here. For a worker.
pub fn reset() -> Result<Undo, String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    home()?.reset()
}

/// Put back what a reset took. For a worker.
pub fn undo(taken: &Undo) -> Result<(), String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    home()?.undo(taken)
}

fn home() -> Result<Here, String> {
    here().ok_or_else(|| "Not saved: there is no home folder".to_string())
}

/// Whether anything here reads which terminal was chosen.
pub fn has_terminal_choice() -> bool {
    is_program(&Session::current().path, TERMINAL_EXEC)
}

const TERMINAL_EXEC: &str = "xdg-terminal-exec";

impl Here {
    /// Whether the app `id` is installed, its program too.
    fn there(&self, id: &str) -> bool {
        self.apps.iter().any(|a| a.id == id && self.runs(a))
    }

    fn runs(&self, app: &Entry) -> bool {
        app.exec.first().is_some_and(|p| is_program(&self.path, p))
    }

    fn list(&self, which: Which) -> PathBuf {
        match which {
            Which::Mime => self.places.mime_list(),
            Which::Terminal => self.places.terminal_list(),
        }
    }

    fn lock(&self, which: Which) -> Option<Lock> {
        let list = self.list(which);
        match files::hold_in(&list, &self.store) {
            Hold::Store => Some(Lock::Store),
            Hold::Closed => Some(Lock::Closed(list)),
            Hold::Free(real) => match std::fs::read_to_string(&real) {
                Ok(text) if which == Which::Mime && !is_readable(&text) => Some(Lock::Broken(list)),
                Ok(_) => None,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Some(Lock::Broken(list)),
                Err(_) => Some(Lock::Closed(list)),
            },
        }
    }

    fn read(&self) -> State {
        let lists = opens::Lists::read(&self.places);
        let there = |id: &str| self.there(id);
        let mime_lock = self.lock(Which::Mime);
        let mut rows: Vec<Row> = Kind::ALL
            .into_iter()
            .filter(|k| *k != Kind::Terminal)
            .map(|kind| {
                let main = kind.types()[0];
                let now = lists.opens(main, &there);
                let can = |a: &Entry| a.types.iter().any(|t| t == main);
                let partly = kind.types()[1..]
                    .iter()
                    .filter_map(|t| lists.opens(t, &there))
                    .find(|(id, _)| now.is_some_and(|(main, _)| main != *id))
                    .and_then(|(id, _)| self.apps.iter().find(|a| a.id == id))
                    .map(|a| a.name.clone());
                self.row(kind, can, now, partly, mime_lock.clone())
            })
            .collect();
        if let Some(more) = self.terminal_exec() {
            let now = opens::terminal(&self.places, &more, &|id| {
                self.apps
                    .iter()
                    .any(|a| a.id == id && a.is_terminal && self.runs(a))
            });
            let now = now.as_ref().map(|(id, path)| (id.as_str(), path.as_path()));
            let lock = self.lock(Which::Terminal);
            rows.push(self.row(Kind::Terminal, |a| a.is_terminal, now, None, lock));
        }
        State {
            chosen: self.is_chosen(),
            nix: self.nix(&rows),
            rows,
        }
    }

    /// The folders with the system's lists of terminals, when there is a
    /// `xdg-terminal-exec` to read any.
    fn terminal_exec(&self) -> Option<Vec<PathBuf>> {
        let program = self
            .path
            .iter()
            .map(|d| d.join(TERMINAL_EXEC))
            .find(|p| is_program(&[], &p.to_string_lossy()))?;
        // It reads the one beside it too.
        let beside = program.canonicalize().ok();
        let beside = beside.and_then(|p| Some(p.parent()?.parent()?.join("share")));
        Some(beside.into_iter().collect())
    }

    fn row(
        &self,
        kind: Kind,
        can: impl Fn(&Entry) -> bool,
        now: Option<(&str, &Path)>,
        partly: Option<String>,
        lock: Option<Lock>,
    ) -> Row {
        let is_now = |a: &Entry| now.is_some_and(|(id, _)| a.id == id);
        // Also one that menus hide, or that does not say it can, if it does.
        let mut entries: Vec<&Entry> = self
            .apps
            .iter()
            .filter(|a| is_now(a) || (a.shown && can(a) && self.runs(a)))
            .collect();
        entries.sort_by_key(|a| a.name.to_lowercase());
        let twice = |name: &str| entries.iter().filter(|a| a.name == name).count() > 1;
        let apps = entries
            .iter()
            .map(|a| App {
                id: a.id.clone(),
                name: if twice(&a.name) {
                    format!("{} ({})", a.name, a.id.trim_end_matches(".desktop"))
                } else {
                    a.name.clone()
                },
                icon: a.icon.clone(),
            })
            .collect();
        let own = self.list(match kind {
            Kind::Terminal => Which::Terminal,
            _ => Which::Mime,
        });
        // Beside the list that a choice goes to, only another desktop's is
        // more important than it.
        let wins = now
            .map(|(_, path)| path)
            .filter(|p| p.parent() == own.parent() && *p != own)
            .map(|p| Lock::Wins(p.to_path_buf()));
        Row {
            kind,
            now: entries.iter().position(|a| is_now(a)),
            apps,
            partly,
            lock: lock.or(wins),
        }
    }

    fn record(&self) -> Record {
        std::fs::read(&self.record)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self, record: &Record) -> Result<(), String> {
        serde_json::to_vec_pretty(record)
            .map_err(std::io::Error::from)
            .and_then(|text| files::write_atomic(&self.record, text))
            .map_err(|e| format!("Not saved: what was there before could not be noted ({e})"))
    }

    /// Whether anything a reset would take back is still there.
    fn is_chosen(&self) -> bool {
        let record = self.record();
        [
            (Which::Mime, &record.mime),
            (Which::Terminal, &record.terminal),
        ]
        .into_iter()
        .any(|(which, kept)| {
            !kept.lines.is_empty()
                && self
                    .open_list(which)
                    .is_ok_and(|(_, now)| taken_back(&now, kept, which) != now)
        })
    }

    /// The list to write and what it says, `None` when it is not there.
    fn open_list(&self, which: Which) -> Result<(PathBuf, Option<String>), String> {
        let name = posture_base_core::paths::shown(&self.list(which));
        match self.lock(which) {
            Some(Lock::Store) => {
                return Err(format!("Not saved: Home Manager keeps {name}"));
            }
            Some(Lock::Broken(_)) => {
                return Err(format!(
                    "Not saved: {name} has a line that programs cannot read"
                ));
            }
            Some(_) => return Err(format!("Not saved: {name} cannot be written")),
            None => {}
        }
        let Hold::Free(real) = files::hold_in(&self.list(which), &self.store) else {
            return Err(format!("Not saved: {name} cannot be written"));
        };
        match std::fs::read_to_string(&real) {
            Ok(text) => Ok((real, Some(text))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((real, None)),
            Err(e) => Err(format!("Not saved: {name}: {e}")),
        }
    }

    /// Write `new` where the list says `old`; no text is no file.
    fn write(
        &self,
        which: Which,
        real: &Path,
        old: Option<&str>,
        new: Option<&str>,
    ) -> Result<(), String> {
        let done = match (old, new) {
            _ if old == new => Ok(()),
            (Some(old), None) => files::remove_theirs(real, old.as_bytes()),
            (old, Some(new)) => files::replace_theirs(real, old.map(str::as_bytes), new.as_bytes()),
            (None, None) => Ok(()),
        };
        done.map_err(|e| {
            let name = posture_base_core::paths::shown(&self.list(which));
            format!("Not saved: {name}: {e}")
        })
    }

    fn choose(&self, kind: Kind, id: &str) -> Result<(), String> {
        let app = self
            .apps
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| "Not saved: this app is no longer installed".to_string())?;
        let which = match kind {
            Kind::Terminal => Which::Terminal,
            _ => Which::Mime,
        };
        let (real, old) = self.open_list(which)?;
        let was = self.record();
        let mut record = was.clone();
        let kept = record.of(which);
        let mut text = old.clone().unwrap_or_default();
        let first = kept.lines.is_empty();
        let types = match kind {
            Kind::Terminal => vec![String::new()],
            _ => kind.chosen_for(app),
        };
        for mime in types {
            // From what was there before the last choice, not from that.
            if let Some(change) = kept.lines.remove(&mime)
                && let Some(before) = undo_one(&text, &mime, &change, which)
            {
                text = before;
            }
            let (new, change) = match which {
                Which::Mime => lines::set_default(&text, &mime, id),
                Which::Terminal => lines::set_terminal(&text, id),
            };
            text = new;
            if change.before != change.wrote {
                kept.lines.insert(mime, change);
            }
        }
        if old.as_deref().unwrap_or_default() == text {
            return Ok(());
        }
        kept.whole = if first {
            Some(old.clone())
        } else {
            kept.whole
                .take()
                .filter(|w| Some(&w.after) == old.as_ref())
                .map(|w| w.before)
        }
        .map(|before| Whole {
            before,
            after: text.clone(),
        });
        self.save(&record)?;
        self.write(which, &real, old.as_deref(), Some(&text))
            .inspect_err(|_| {
                let _ = self.save(&was);
            })
    }

    fn reset(&self) -> Result<Undo, String> {
        let record = self.record();
        let mut undo = Undo {
            record: record.clone(),
            lists: Vec::new(),
            left: None,
        };
        let mut left = record.clone();
        for which in [Which::Mime, Which::Terminal] {
            let kept = left.of(which);
            if kept.lines.is_empty() {
                continue;
            }
            // One that fails must not cost the other its way back.
            let done = self.open_list(which).and_then(|(real, was)| {
                let is = taken_back(&was, kept, which);
                self.write(which, &real, was.as_deref(), is.as_deref())?;
                Ok(Taken { which, was, is })
            });
            match done {
                Ok(taken) => {
                    *kept = Kept::default();
                    undo.lists.push(taken);
                    // After the list: a note about nothing does no harm.
                    let _ = self.save(&left);
                }
                Err(e) => undo.left = Some(e),
            }
        }
        match undo.left.take() {
            Some(why) if undo.lists.is_empty() => Err(why),
            why => {
                undo.left = why;
                Ok(undo)
            }
        }
    }

    fn undo(&self, undo: &Undo) -> Result<(), String> {
        let mut record = self.record();
        for taken in &undo.lists {
            let (real, now) = self.open_list(taken.which)?;
            if now != taken.is {
                let name = posture_base_core::paths::shown(&self.list(taken.which));
                return Err(format!("Not undone: {name} was changed since"));
            }
            let was = record.clone();
            *record.of(taken.which) = undo.record.clone().of(taken.which).clone();
            self.save(&record)?;
            self.write(taken.which, &real, now.as_deref(), taken.was.as_deref())
                .inspect_err(|_| {
                    let _ = self.save(&was);
                })?;
        }
        Ok(())
    }

    /// The whole list as Home Manager options, since Home Manager takes the
    /// file over, with what opens the rows.
    fn nix(&self, rows: &[Row]) -> String {
        use serde_json::{Map, Value, json};
        let file = opens::load(&self.places.mime_list()).ok();
        let read = |name: &str| -> Map<String, Value> {
            let ids = file.as_ref().map(|f| opens::group(f, name));
            let ids = ids.unwrap_or_default().into_iter();
            ids.filter(|(_, ids)| !ids.is_empty())
                .map(|(mime, ids)| match &ids[..] {
                    [one] => (mime, json!(one)),
                    _ => (mime, json!(ids)),
                })
                .collect()
        };
        let mut defaults = read("Default Applications");
        let mut terminal = None;
        for row in rows {
            let Some(app) = row.now.map(|at| &row.apps[at]) else {
                continue;
            };
            if row.kind == Kind::Terminal {
                terminal = Some(app.id.clone());
            } else if !defaults.contains_key(row.kind.types()[0]) {
                defaults.insert(row.kind.types()[0].into(), json!(app.id));
            }
        }
        let mut apps = Map::new();
        apps.insert("enable".into(), json!(true));
        apps.insert("defaultApplications".into(), Value::Object(defaults));
        let mut associations = Map::new();
        for (key, name) in [
            ("added", "Added Associations"),
            ("removed", "Removed Associations"),
        ] {
            let read = read(name);
            if !read.is_empty() {
                associations.insert(key.into(), Value::Object(read));
            }
        }
        if !associations.is_empty() {
            apps.insert("associations".into(), Value::Object(associations));
        }
        let literal = |v: &Value| posture_model::nix::literal(v, 0);
        let mut out = format!("xdg.mimeApps = {};\n", literal(&Value::Object(apps)));
        if let Some(id) = terminal {
            let value = json!({ "enable": true, "settings": { "default": [id] } });
            out.push_str(&format!("xdg.terminal-exec = {};\n", literal(&value)));
        }
        out
    }
}

/// Whether programs can read the list: one line they do not know makes them
/// leave out all of it.
fn is_readable(text: &str) -> bool {
    text.is_empty()
        || glib::KeyFile::new()
            .load_from_data(text, glib::KeyFileFlags::NONE)
            .is_ok()
}

fn undo_one(text: &str, mime: &str, change: &Change, which: Which) -> Option<String> {
    match which {
        Which::Mime => lines::undo_default(text, mime, change),
        Which::Terminal => lines::undo_terminal(text, change),
    }
}

/// The list without what was chosen here: as it was, if nobody else wrote it
/// since, else each line of ours that still says what we wrote.
fn taken_back(now: &Option<String>, kept: &Kept, which: Which) -> Option<String> {
    let text = now.as_ref()?;
    if let Some(whole) = kept.whole.as_ref().filter(|w| w.after == *text) {
        return whole.before.clone();
    }
    let mut text = text.clone();
    for (mime, change) in &kept.lines {
        if let Some(before) = undo_one(&text, mime, change, which) {
            text = before;
        }
    }
    Some(text)
}
