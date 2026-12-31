//! The installed apps: which one a window is of, and its name and icon.
//!
//! The one place that knows. The bar, the launcher, the pictures of windows,
//! the sharing chooser and the notifications ask here, so they agree.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub mod defaults;
pub mod entries;

use entries::{Entry, Session};

/// The installed apps, and what their windows are known by.
#[derive(Debug, Clone, Default)]
pub struct Apps {
    /// The ones that menus show first, each part by name.
    entries: Vec<Entry>,
    /// How many of them menus show.
    shown: usize,
    exact: HashMap<String, usize>,
    ids: HashMap<String, usize>,
    classes: HashMap<String, usize>,
    tails: HashMap<String, usize>,
}

impl Apps {
    pub fn new(mut entries: Vec<Entry>) -> Self {
        entries.sort_by_key(|e| !e.shown);
        // Of several apps with one name, the first that menus show has it,
        // by id: not by name, which the language decides.
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by_key(|at| (!entries[*at].shown, &entries[*at].id));
        let mut apps = Self {
            shown: entries.iter().filter(|e| e.shown).count(),
            ..Self::default()
        };
        for at in order {
            let entry = &entries[at];
            let exact = entry.id.strip_suffix(".desktop").unwrap_or(&entry.id);
            let id = exact.to_lowercase();
            if let Some(tail) = tail(&id) {
                apps.tails.entry(tail.to_string()).or_insert(at);
            }
            if !entry.class.is_empty() {
                (apps.classes.entry(entry.class.to_lowercase())).or_insert(at);
            }
            apps.exact.entry(exact.to_string()).or_insert(at);
            apps.ids.entry(id).or_insert(at);
        }
        apps.entries = entries;
        apps
    }

    /// The apps that menus show, by name.
    pub fn shown(&self) -> &[Entry] {
        &self.entries[..self.shown]
    }

    /// Every app, also those that menus do not show.
    pub fn all(&self) -> &[Entry] {
        &self.entries
    }

    /// The app a window is of, by its `app_id` or its X11 class: the one with
    /// that id, then with that id in another case, then the one that says its
    /// windows are called so, then the one with the same last word
    /// (`org.mozilla.firefox` is `firefox`).
    pub fn find(&self, app_id: &str) -> Option<&Entry> {
        let id = app_id.to_lowercase();
        let by_tail = || {
            // A web app's last word is the end of its site's name, which
            // says nothing.
            if web_host(&id).is_some() {
                return None;
            }
            let last = tail(&id).unwrap_or(&id);
            self.ids.get(last).or_else(|| self.tails.get(last))
        };
        let at = (self.exact.get(app_id))
            .or_else(|| self.ids.get(&id))
            .or_else(|| self.classes.get(&id))
            .or_else(by_tail)?;
        self.entries.get(*at)
    }
}

/// The last word of a reverse-DNS id, if it is one.
fn tail(id: &str) -> Option<&str> {
    if web_host(id).is_some() {
        return None;
    }
    // Neither a version (`gimp-2.10`) nor `org.telegram.desktop`'s.
    id.rsplit_once('.')
        .map(|(_, tail)| tail)
        .filter(|tail| tail.starts_with(char::is_alphabetic) && *tail != "desktop")
}

/// The site of a web app's window. Chromium and the browsers made from it
/// call one `<browser>-<host>_<path>-<profile>`, the slashes of the path as
/// underscores: `chrome-app.example.com__-Default`.
fn web_host(app_id: &str) -> Option<&str> {
    let (site, rest) = app_id.split_once("__")?;
    let (browser, host) = site.split_once('-')?;
    let is_one = !browser.is_empty()
        && browser.chars().all(|c| c.is_ascii_alphanumeric())
        && !host.is_empty()
        && !host.contains('_')
        && rest.contains('-');
    is_one.then_some(host)
}

/// Whether two names are of one app: the same, or with the same last word.
/// For a name that is not a desktop file's, such as an icon's; [`Apps::find`]
/// has the rest.
pub fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || tail(&a).unwrap_or(&a) == tail(&b).unwrap_or(&b)
}

/// A name to read for a window of no installed app: its own word for
/// itself, or the site of a web app.
pub fn own_word(app_id: &str) -> String {
    if let Some(host) = web_host(app_id) {
        return host.strip_prefix("www.").unwrap_or(host).to_string();
    }
    if is_installed_web_app(app_id) {
        return "Web app".to_string();
    }
    let id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    let word = tail(id).unwrap_or(id).replace(['-', '_'], " ");
    let word = word.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// `<browser>-<32 letters>-<profile>`: a web app by the number the browser gave
/// it.
fn is_installed_web_app(app_id: &str) -> bool {
    let mut parts = app_id.splitn(3, '-').skip(1);
    let number = parts.next().unwrap_or_default();
    number.len() == 32 && number.bytes().all(|b| b.is_ascii_lowercase()) && parts.next().is_some()
}

/// The name and the icon for a window's `app_id`.
pub fn of(apps: &Apps, app_id: &str) -> (String, String) {
    match apps.find(app_id) {
        Some(app) => (app.name.clone(), app.icon.clone()),
        // Not installed: an icon of its own name, if the theme has one.
        None => (own_word(app_id), app_id.to_lowercase()),
    }
}

// ── The process's list ──────────────────────────────────────────────────

static LIST: List = List {
    kept: Mutex::new(None),
    missing: Mutex::new(None),
};

/// How long an app that was not there is taken not to be there.
pub const FRESH: Duration = Duration::from_secs(10);

struct List {
    /// The apps as last read, and when that began. Never held for long.
    kept: Mutex<Option<(Instant, Arc<Apps>)>>,
    /// The ids that the last reads did not have, and when. Held while the
    /// apps are read, so windows that ask at once share one read.
    missing: Mutex<Option<HashMap<String, Instant>>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

impl List {
    fn read(&self, read: impl FnOnce() -> Apps) -> Arc<Apps> {
        let began = Instant::now();
        let apps = Arc::new(read());
        *lock(&self.kept) = Some((began, apps.clone()));
        apps
    }

    fn for_windows(&self, app_ids: &[&str], read: impl FnOnce() -> Apps) -> Arc<Apps> {
        let asked = Instant::now();
        let mut missing = lock(&self.missing);
        let missing = missing.get_or_insert_default();
        missing.retain(|_, at| at.elapsed() < FRESH);
        let kept = lock(&self.kept).clone();
        if let Some((began, apps)) = kept
            && (began >= asked
                || (app_ids.iter()).all(|id| apps.find(id).is_some() || missing.contains_key(*id)))
        {
            return apps;
        }
        let apps = self.read(read);
        for id in app_ids.iter().filter(|id| apps.find(id).is_none()) {
            missing.insert(id.to_string(), Instant::now());
        }
        apps
    }
}

fn installed() -> Apps {
    Apps::new(entries::scan(&Session::current()))
}

/// The apps as last read, `None` before that. It neither reads nor waits.
pub fn kept() -> Option<Arc<Apps>> {
    lock(&LIST.kept).as_ref().map(|(_, apps)| apps.clone())
}

/// Take `apps` for what is installed: for the tests.
pub fn keep(apps: Apps) {
    LIST.read(|| apps);
}

/// Read the desktop entries again. Blocking: a file per app.
pub fn refresh() -> Arc<Apps> {
    LIST.read(installed)
}

/// The apps, to look these windows up in: read again when one is of an app
/// that is not among them, as it may have been installed since. Blocking, for
/// a worker.
pub fn for_windows(app_ids: &[&str]) -> Arc<Apps> {
    LIST.for_windows(app_ids, installed)
}

/// [`of`] for one window, by [`for_windows`]. Blocking, for a worker.
pub fn look_up(app_id: &str) -> (String, String) {
    of(&for_windows(&[app_id]), app_id)
}

/// The name for a window's `app_id` from what is read so far, for the main
/// thread.
pub fn name_now(app_id: &str) -> String {
    kept().map_or_else(|| own_word(app_id), |apps| of(&apps, app_id).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, class: &str, shown: bool) -> Entry {
        Entry {
            id: format!("{id}.desktop"),
            class: class.into(),
            shown,
            name: format!("The {id}"),
            icon: format!("{id}-icon"),
            ..Entry::default()
        }
    }

    /// The id of the app that `app_id` is found to be of, whatever order the
    /// apps are read in.
    fn found(apps: &[Entry], app_id: &str) -> Option<String> {
        let ask = |apps: Vec<Entry>| {
            let id = Apps::new(apps).find(app_id)?.id.clone();
            Some(id.strip_suffix(".desktop")?.to_string())
        };
        let forward = ask(apps.to_vec());
        assert_eq!(forward, ask(apps.iter().rev().cloned().collect()));
        forward
    }

    #[test]
    fn a_window_is_named_by_its_app_or_by_its_own_word() {
        let apps = Apps::new(vec![entry("org.mozilla.firefox", "", true)]);
        let firefox = (
            "The org.mozilla.firefox".to_string(),
            "org.mozilla.firefox-icon".to_string(),
        );
        assert_eq!(of(&apps, "org.mozilla.Firefox"), firefox);
        assert_eq!(of(&apps, "firefox"), firefox);
        // Not installed.
        assert_eq!(of(&apps, "com.example.notes").0, "Notes");
        assert_eq!(of(&apps, "").0, "");
    }

    #[test]
    fn the_id_then_its_other_case_then_the_class_then_the_last_word() {
        let exact = entry("Notes", "", true);
        let case = entry("notes", "", true);
        let class = entry("a-file", "nOTES", true);
        let tail = entry("com.example.notes", "", true);
        let mut all = vec![exact, case, class, tail];
        for id in ["Notes", "notes", "a-file", "com.example.notes"] {
            assert_eq!(found(&all, "Notes").as_deref(), Some(id));
            all.remove(0);
        }
        assert_eq!(found(&[entry("x", "", true)], ""), None);
    }

    #[test]
    fn an_x11_window_is_found_by_its_class() {
        let apps = [
            entry("gimp", "Gimp-2.10", true),
            entry("other.10", "", true),
        ];
        assert_eq!(found(&apps, "Gimp-2.10").as_deref(), Some("gimp"));
        assert_eq!(found(&apps, "gimp-2.10").as_deref(), Some("gimp"));
        // The end of a version is no name.
        assert_eq!(found(&apps, "Tool-3.10"), None);
    }

    #[test]
    fn of_several_apps_with_one_class_a_shown_one_has_it() {
        let hidden = entry("a", "same", false);
        let (first, second) = (entry("b", "same", true), entry("c", "Same", true));
        let all = [hidden.clone(), first, second];
        assert_eq!(found(&all, "same").as_deref(), Some("b"));
        // One that menus do not show is still an app.
        assert_eq!(found(&[hidden], "same").as_deref(), Some("a"));
        let edits = [entry("org.b.edit", "", true), entry("org.a.edit", "", true)];
        assert_eq!(found(&edits, "edit").as_deref(), Some("org.a.edit"));
    }

    #[test]
    fn menus_have_only_the_apps_that_are_shown() {
        let apps = Apps::new(vec![entry("a", "", false), entry("b", "", true)]);
        let ids: Vec<_> = apps.shown().iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["b.desktop"]);
    }

    #[test]
    fn a_web_app_is_found_by_its_class_and_never_by_the_end_of_its_site() {
        let class = "chrome-app.example.com__-Default";
        // Each has the last word that the window's id seems to have.
        let mut apps = vec![
            entry("org.other.com__-default", "", true),
            entry("chrome-other.com__-Default", "", true),
            entry("com__-default", "", true),
        ];
        assert_eq!(found(&apps, class), None);
        apps.push(entry("a-file", class, true));
        assert_eq!(found(&apps, class).as_deref(), Some("a-file"));
        assert!(!same_name(class, "chrome-other.com__-Default"));
        assert!(same_name(class, &class.to_lowercase()));
    }

    #[test]
    fn a_window_of_no_app_has_a_name_to_read() {
        for (id, word) in [
            ("chrome-example.com__-Default", "example.com"),
            ("chrome-www.example.com__-Default", "example.com"),
            ("chrome-app.localhost__-Default", "app.localhost"),
            (
                "msedge-my-app.example.com__a_b-Profile 1",
                "my-app.example.com",
            ),
            ("chrome-abcdefghijklmnopabcdefghijklmnop-Default", "Web app"),
            ("org.example.my_notes", "My notes"),
            ("org.example.desktop", "Example"),
            ("some-tool", "Some tool"),
            ("Tool-3.10", "Tool 3.10"),
        ] {
            assert_eq!(own_word(id), word);
        }
    }

    #[test]
    fn an_app_that_is_installed_later_is_found_and_a_missing_one_is_not_read_for_twice() {
        let list = List {
            kept: Mutex::new(None),
            missing: Mutex::new(None),
        };
        let (old, new) = (entry("old", "", true), entry("new", "", true));
        let has = |apps: Arc<Apps>, id: &str| apps.find(id).is_some();
        let no_read = || -> Apps { panic!("read again") };
        assert!(has(
            list.for_windows(&["old"], || Apps::new(vec![old.clone()])),
            "old"
        ));
        assert!(has(list.for_windows(&["old"], no_read), "old"));
        let both = || Apps::new(vec![old.clone(), new.clone()]);
        assert!(has(list.for_windows(&["old", "new"], both), "new"));
        assert!(!has(list.for_windows(&["none"], both), "none"));
        assert!(!has(list.for_windows(&["none", "new"], no_read), "none"));
    }
}
