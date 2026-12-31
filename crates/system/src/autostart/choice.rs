//! Choosing which apps open at login: the entries with who put them there,
//! turning one off, and adding one.
//!
//! The files are in `~/.config/autostart`, and are not Posture's: apps write
//! them, and people do. So:
//!
//! - Off is one line, `Hidden=true`, in the file that is there, or a file
//!   with only that in front of one of the system. No app's file is deleted.
//! - What the file said before is noted first, in [`RECORD`], and the next
//!   press puts exactly that back. When it cannot be noted, nothing changes.
//! - Only what was added here can be removed here, while it still says what
//!   was written, and a removal can be undone.
//! - Nothing in the Nix store is written, nor a link's app itself.
//! - After a change everything is read again, and an entry that did not turn
//!   out as asked is an error.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use posture_base_core::fs::{self as files, Hold};
use posture_base_core::paths;

use super::{Places, Read, Starts, listed_in, read};
use crate::apps::defaults::App;
use crate::apps::entries::{Entry as Installed, Session, is_program};

/// In `~/.local/state/posture`.
const RECORD: &str = "login-apps.json";

/// The file that turns off an entry of the system.
const MASK: &str = "[Desktop Entry]\nHidden=true\n";

// ── What the page shows ─────────────────────────────────────────────────

/// Who put an entry there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    App,
    You,
    System,
}

/// Why an entry cannot be turned on or off here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// Home Manager keeps it.
    Store,
    /// It cannot be written.
    Closed(PathBuf),
    /// It is a link to the app itself, which a change would hide everywhere.
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The name of its file, by which it is chosen.
    pub file: String,
    pub name: String,
    pub icon: String,
    pub who: Who,
    pub on: bool,
    /// Added here, so it can be removed here.
    pub added: bool,
    pub fixed: Option<Fixed>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub starts: Starts,
    /// Why nothing in the folder can be changed.
    pub fixed: Option<Fixed>,
    pub rows: Vec<Row>,
    /// The installed apps that are not among the rows, by name.
    pub more: Vec<App>,
}

// ── What was changed here ───────────────────────────────────────────────

/// A file before and after the last switch. `None`: there was no file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Switched {
    before: Option<String>,
    after: Option<String>,
}

/// By the name of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    switched: BTreeMap<String, Switched>,
    /// What was added, and what it said.
    #[serde(default)]
    added: BTreeMap<String, String>,
}

impl Record {
    /// Whether `file`, which says `now`, is what was added here, turned off
    /// or not.
    fn has_added(&self, file: &str, now: &str) -> bool {
        self.added.get(file).is_some_and(|added| {
            added == now
                || self.switched.get(file).is_some_and(|s| {
                    s.after.as_deref() == Some(now) && s.before.as_ref() == Some(added)
                })
        })
    }
}

/// What a removal took away.
#[derive(Clone, Debug)]
pub struct Removed {
    file: String,
    text: String,
    added: String,
    switched: Option<Switched>,
}

// ── Reading and writing ─────────────────────────────────────────────────

/// A home and a computer, as far as this goes: the tests make their own.
struct Here {
    places: Places,
    apps: Vec<Installed>,
    path: Vec<PathBuf>,
    record: PathBuf,
    store: PathBuf,
}

/// One change at a time.
static ONE: Mutex<()> = Mutex::new(());

fn here() -> Option<Here> {
    Some(Here {
        places: super::places(super::own_folder()?),
        apps: crate::apps::refresh().all().to_vec(),
        path: Session::current().path,
        record: paths::app_state_dir(RECORD),
        store: "/nix/store".into(),
    })
}

fn change<T>(f: impl FnOnce(&Here) -> Result<T, String>) -> Result<T, String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    f(&here().ok_or("Not saved: there is no home folder")?)
}

/// What opens at login. Reads files and asks systemd: for a worker.
pub fn state() -> State {
    let state = here().map(|h| h.state()).unwrap_or_default();
    State {
        starts: super::who_starts(),
        ..state
    }
}

/// Turn the entry `file` on or off. For a worker. An error is a sentence to
/// show, here and below.
pub fn set(file: &str, on: bool) -> Result<(), String> {
    change(|h| h.set(file, on))
}

/// Have the app `id` open at login. For a worker.
pub fn add(id: &str) -> Result<(), String> {
    change(|h| h.add(id))
}

/// Take away the entry `file`, which was added here. For a worker.
pub fn remove(file: &str) -> Result<Removed, String> {
    change(|h| h.remove(file))
}

/// Put back what [`remove`] took. For a worker.
pub fn undo_remove(removed: &Removed) -> Result<(), String> {
    change(|h| h.undo_remove(removed))
}

/// Bring the files that were added here up to date with their apps. An app's
/// file can name its program with the version in the path, as on NixOS, and
/// a copy would go on naming one that is gone.
pub(super) fn refresh() {
    let _ = change(|h| {
        h.refresh();
        Ok(())
    });
}

impl Here {
    fn path(&self, file: &str) -> PathBuf {
        self.places.own.join(file)
    }

    /// Why nothing can be put in the folder.
    fn folder(&self) -> Option<Fixed> {
        match files::hold_in(&self.path("posture-new.desktop"), &self.store) {
            Hold::Free(_) => None,
            Hold::Store => Some(Fixed::Store),
            Hold::Closed => Some(Fixed::Closed(self.places.own.clone())),
        }
    }

    /// The file to write for `file`: behind its links, there or not yet.
    fn real(&self, file: &str) -> Result<PathBuf, Fixed> {
        let path = self.path(file);
        match files::hold_in(&path, &self.store) {
            Hold::Store => Err(Fixed::Store),
            Hold::Closed => Err(Fixed::Closed(path)),
            Hold::Free(real) => {
                let in_apps = real
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|folder| folder == "applications");
                if path.is_symlink() && in_apps {
                    return Err(Fixed::Link);
                }
                Ok(real)
            }
        }
    }

    /// The file to write for `file`, and what it says: `None` when it is not
    /// there.
    fn open(&self, file: &str) -> Result<(PathBuf, Option<String>), String> {
        let name = paths::shown(&self.path(file));
        let real = self.real(file).map_err(|why| match why {
            Fixed::Store => format!("Not saved: Home Manager keeps {name}"),
            Fixed::Closed(_) => format!("Not saved: {name} cannot be written"),
            Fixed::Link => format!("Not saved: {name} is a link to the app itself"),
        })?;
        match std::fs::read_to_string(&real) {
            Ok(text) => Ok((real, Some(text))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((real, None)),
            Err(e) => Err(format!("Not saved: {name}: {e}")),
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

    /// Note `new`, then have `file` say `to` where it says `from`. The note
    /// is as it was when the file is.
    fn write(
        &self,
        file: &str,
        real: &Path,
        (from, to): (Option<&str>, Option<&str>),
        new: &Record,
    ) -> Result<(), String> {
        let was = self.record();
        self.save(new)?;
        let done = match (from, to) {
            (None, None) => Ok(()),
            // A link would be left leading nowhere.
            (Some(_), None) if self.path(file).is_symlink() => {
                Err(std::io::Error::other("it is a link"))
            }
            (Some(from), None) => files::remove_theirs(real, from.as_bytes()),
            (from, Some(to)) => files::replace_theirs(real, from.map(str::as_bytes), to.as_bytes()),
        };
        done.map_err(|e| {
            let _ = self.save(&was);
            format!("Not saved: {}: {e}", paths::shown(&self.path(file)))
        })
    }

    fn state(&self) -> State {
        let record = self.record();
        let fixed = self.folder();
        let rows: Vec<Row> = listed_in(&self.places)
            .into_iter()
            .filter_map(|(entry, on)| {
                let file = entry.path.file_name()?.to_str()?.to_string();
                let text = std::fs::read_to_string(&entry.path).unwrap_or_default();
                let added = entry.own && record.has_added(&file, &text);
                let who = if !entry.own || self.is_of_system(&file) {
                    Who::System
                } else if added
                    || self.is_copy(&file, &text)
                    || entry.path.is_symlink()
                    || fixed == Some(Fixed::Store)
                {
                    Who::You
                } else {
                    Who::App
                };
                Some(Row {
                    name: entry.name,
                    icon: entry.icon,
                    who,
                    on,
                    added,
                    fixed: fixed.clone().or_else(|| self.real(&file).err()),
                    file,
                })
            })
            .collect();
        let taken: HashSet<&str> = rows.iter().map(|r| r.file.as_str()).collect();
        let more = self
            .apps
            .iter()
            .filter(|a| {
                a.shown
                    // It would start without a terminal, and end.
                    && !a.terminal
                    && a.exec.first().is_some_and(|p| is_program(&self.path, p))
                    && !taken.contains(a.id.as_str())
            })
            .map(|a| App {
                id: a.id.clone(),
                name: a.name.clone(),
                icon: a.icon.clone(),
            })
            .collect();
        State {
            starts: Starts::default(),
            fixed,
            rows,
            more,
        }
    }

    fn is_of_system(&self, file: &str) -> bool {
        self.places.system.iter().any(|d| d.join(file).is_file())
    }

    /// Whether it is an installed app's own file, copied: some other tool's
    /// way to add one.
    fn is_copy(&self, file: &str, text: &str) -> bool {
        let app = self.apps.iter().find(|a| a.id == file);
        app.and_then(|a| std::fs::read_to_string(&a.file).ok())
            .is_some_and(|own| own == text || with_hidden(&own, true) == text)
    }

    /// Whether `file` is listed, and on.
    fn is_on(&self, file: &str) -> Option<bool> {
        listed_in(&self.places)
            .into_iter()
            .find(|(e, _)| e.path.file_name().is_some_and(|n| n == file))
            .map(|(_, on)| on)
    }

    fn set(&self, file: &str, on: bool) -> Result<(), String> {
        match self.is_on(file) {
            None => return Err("Not saved: it is no longer there".into()),
            Some(now) if now == on => return Ok(()),
            Some(_) => {}
        }
        let (real, now) = self.open(file)?;
        let mut record = self.record();
        let last = record.switched.remove(file).filter(|s| s.after == now);
        let new = match last {
            // The last switch, taken back.
            Some(last) => last.before,
            None => {
                let new = match (&now, on) {
                    (None, _) => Some(MASK.to_string()),
                    // Its only word is that nothing starts.
                    (Some(_), true) if self.is_mask(file) => None,
                    (Some(text), _) => Some(with_hidden(text, !on)),
                };
                record.switched.insert(
                    file.to_string(),
                    Switched {
                        before: now.clone(),
                        after: new.clone(),
                    },
                );
                new
            }
        };
        self.write(file, &real, (now.as_deref(), new.as_deref()), &record)?;
        if self.is_on(file) == Some(on) {
            return Ok(());
        }
        let name = paths::shown(&self.path(file));
        Err(format!("{name} is written, but something else decides"))
    }

    fn is_mask(&self, file: &str) -> bool {
        let path = self.path(file);
        matches!(read(&path, true, &self.places.desktops), Read::Mask)
    }

    fn add(&self, id: &str) -> Result<(), String> {
        let gone = || "Not added: this app is no longer installed".to_string();
        let app = self.apps.iter().find(|a| a.id == id).ok_or_else(gone)?;
        let text = std::fs::read_to_string(&app.file).map_err(|_| gone())?;
        let (real, None) = self.open(id)? else {
            let name = paths::shown(&self.path(id));
            return Err(format!(
                "Not added: {name} is there already, and does not open here"
            ));
        };
        let before = self.record();
        let mut record = before.clone();
        record.added.insert(id.to_string(), text.clone());
        record.switched.remove(id);
        self.write(id, &real, (None, Some(&text)), &record)?;
        if self.is_on(id) == Some(true) {
            return Ok(());
        }
        // Not for this desktop, or no program that systemd would find.
        self.write(id, &real, (Some(&text), None), &before)?;
        Err(format!("Not added: {} cannot open at login", app.name))
    }

    fn remove(&self, file: &str) -> Result<Removed, String> {
        let (real, now) = self.open(file)?;
        let mut record = self.record();
        let (Some(text), Some(added)) = (now, record.added.get(file).cloned()) else {
            return Err("Not removed: it is no longer there".into());
        };
        if !record.has_added(file, &text) {
            let name = paths::shown(&self.path(file));
            return Err(format!("Not removed: {name} was changed since"));
        }
        record.added.remove(file);
        let switched = record.switched.remove(file);
        self.write(file, &real, (Some(&text), None), &record)?;
        Ok(Removed {
            file: file.to_string(),
            text,
            added,
            switched,
        })
    }

    fn undo_remove(&self, removed: &Removed) -> Result<(), String> {
        let file = &removed.file;
        let (real, None) = self.open(file)? else {
            let name = paths::shown(&self.path(file));
            return Err(format!("Not undone: {name} is there again"));
        };
        let mut record = self.record();
        record.added.insert(file.clone(), removed.added.clone());
        if let Some(switched) = &removed.switched {
            record.switched.insert(file.clone(), switched.clone());
        }
        self.write(file, &real, (None, Some(&removed.text)), &record)
    }

    fn refresh(&self) {
        for (file, old) in self.record().added {
            let Some(app) = self.apps.iter().find(|a| a.id == file) else {
                continue;
            };
            let Ok(new) = std::fs::read_to_string(&app.file) else {
                continue;
            };
            // One that is off is brought up to date once it is on again.
            let (real, now) = match self.open(&file) {
                Ok((real, now)) if now.as_ref() == Some(&old) && new != old => (real, now),
                _ => continue,
            };
            let mut record = self.record();
            record.added.insert(file.clone(), new.clone());
            if let Err(e) = self.write(&file, &real, (now.as_deref(), Some(&new)), &record) {
                log::warn!("autostart: {e}");
            }
        }
    }
}

/// The desktop entry `text` with `Hidden` as given, every other line as it is.
fn with_hidden(text: &str, hidden: bool) -> String {
    let ends = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let new = format!("Hidden={hidden}{ends}");
    let mut out = String::with_capacity(text.len() + new.len());
    let (mut inside, mut name_ends, mut done) = (false, None, false);
    for line in text.split_inclusive('\n') {
        let words = line.trim();
        if words.starts_with('[') {
            inside = words == "[Desktop Entry]";
            out.push_str(line);
            if inside && name_ends.is_none() {
                name_ends = Some(out.len());
            }
        } else if inside
            && line
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == "Hidden")
        {
            out.push_str(&new);
            done = true;
        } else {
            out.push_str(line);
        }
    }
    if let (Some(at), false) = (name_ends, done) {
        out.insert_str(at, &new);
    }
    out
}

#[cfg(test)]
mod tests;
