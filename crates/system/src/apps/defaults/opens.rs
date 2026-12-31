//! What really opens a type of file: the rules of the MIME applications
//! specification, as GIO, `xdg-open` and the desktop portal follow them.
//!
//! Read here and not asked of GIO, whose lists are kept until a file watch
//! says they are old, and which does not say which file decided.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where the lists are.
#[derive(Clone, Debug)]
pub struct Places {
    /// `~/.config`.
    pub config: PathBuf,
    /// `$XDG_CONFIG_DIRS`.
    pub system: Vec<PathBuf>,
    /// The `applications` folders, the most important first.
    pub apps: Vec<PathBuf>,
    /// `XDG_CURRENT_DESKTOP`'s names.
    pub desktops: Vec<String>,
}

impl Places {
    pub(super) fn mime_list(&self) -> PathBuf {
        self.config.join("mimeapps.list")
    }

    pub(super) fn terminal_list(&self) -> PathBuf {
        self.config.join("xdg-terminals.list")
    }

    /// `name` in `folder`, first as each desktop's own.
    pub(super) fn in_folder<'a>(
        &'a self,
        folder: &'a Path,
        name: &'a str,
    ) -> impl Iterator<Item = PathBuf> + 'a {
        self.desktops
            .iter()
            .map(move |d| folder.join(format!("{}-{name}", d.to_lowercase())))
            .chain(std::iter::once(folder.join(name)))
    }

    fn folders(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.config)
            .chain(&self.system)
            .chain(&self.apps)
    }
}

type Ids = HashMap<String, Vec<String>>;

/// One list as read.
struct List {
    path: PathBuf,
    defaults: Ids,
    /// Apps for a type that is in no `defaults`.
    added: Ids,
    removed: Ids,
}

/// Every list that says what opens something, the most important first.
pub(super) struct Lists(Vec<List>);

pub(super) fn group(file: &glib::KeyFile, name: &str) -> Ids {
    let Ok(keys) = file.keys(name) else {
        return Ids::new();
    };
    keys.iter()
        .filter_map(|key| {
            let ids = file.string_list(name, key).ok()?;
            Some((key.to_string(), ids.iter().map(|i| i.to_string()).collect()))
        })
        .collect()
}

/// A list as programs read it: all of it, or nothing after one bad line.
pub(super) fn load(path: &Path) -> Result<glib::KeyFile, glib::Error> {
    let file = glib::KeyFile::new();
    file.load_from_file(path, glib::KeyFileFlags::NONE)?;
    Ok(file)
}

impl Lists {
    pub(super) fn read(places: &Places) -> Lists {
        let mut lists = Vec::new();
        for folder in places.folders() {
            let general = folder.join("mimeapps.list");
            let paths = places
                .in_folder(folder, "mimeapps.list")
                .chain(["defaults.list", "mimeinfo.cache"].map(|n| folder.join(n)));
            for path in paths {
                let Ok(file) = load(&path) else { continue };
                // Only the general list adds and removes.
                let ids = |name| {
                    if path == general {
                        group(&file, name)
                    } else {
                        Ids::new()
                    }
                };
                let mut added = ids("Added Associations");
                if path.ends_with("mimeinfo.cache") {
                    added = group(&file, "MIME Cache");
                }
                lists.push(List {
                    defaults: group(&file, "Default Applications"),
                    added,
                    removed: ids("Removed Associations"),
                    path,
                });
            }
        }
        Lists(lists)
    }

    /// The app that opens `mime`, of those that are `there`, and the list
    /// that says so.
    pub(super) fn opens(&self, mime: &str, there: &dyn Fn(&str) -> bool) -> Option<(&str, &Path)> {
        let chosen = self.0.iter().flat_map(|l| {
            let ids = l.defaults.get(mime).into_iter().flatten();
            ids.map(|id| (id.as_str(), l.path.as_path()))
        });
        let mut removed: HashSet<&str> = HashSet::new();
        let mut offered = Vec::new();
        for list in &self.0 {
            for id in list.added.get(mime).into_iter().flatten() {
                if !removed.contains(id.as_str()) {
                    offered.push((id.as_str(), list.path.as_path()));
                }
            }
            removed.extend(
                list.removed
                    .get(mime)
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            );
        }
        chosen.chain(offered).find(|(id, _)| there(id))
    }
}

/// The terminal that `xdg-terminal-exec` opens, of those that are `there`,
/// and the list that says so. `None` when no list names one that is: it takes
/// any then. `more` are the folders with lists of the system's.
pub(super) fn terminal(
    places: &Places,
    more: &[PathBuf],
    there: &dyn Fn(&str) -> bool,
) -> Option<(String, PathBuf)> {
    let data = places.apps.iter().filter_map(|a| a.parent());
    let data = data
        .chain(more.iter().map(PathBuf::as_path))
        .map(|d| d.join("xdg-terminal-exec"));
    let folders: Vec<PathBuf> = std::iter::once(places.config.clone())
        .chain(places.system.iter().cloned())
        .chain(data)
        .collect();
    folders
        .iter()
        .flat_map(|f| places.in_folder(f, "xdg-terminals.list"))
        .find_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            super::lines::terminals(&text)
                .map(super::lines::terminal_id)
                .find(|id| there(id))
                .map(|id| (id.to_string(), path.clone()))
        })
}
