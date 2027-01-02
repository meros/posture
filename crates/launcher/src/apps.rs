//! The installed applications (`posture_system::apps`) as the launcher lists
//! and starts them, with no daemon beside it.
//!
//! An entry is named by its desktop file id (`org.gnome.clocks.desktop`),
//! the name elephant gave it too, so what `frecency.rs` remembers from
//! before still counts. The list is read on a worker when the launcher opens
//! ([`search`]) and kept for the keystrokes after it.
//!
//! An app is started by the compositor (`exec`), not by the panel: it
//! outlives a panel restart, and gets the session's environment.

use std::path::PathBuf;

use posture_system::apps;
use posture_system::apps::entries::{Entry as App, Session, is_program};

use crate::elephant::SearchResult;
use crate::sources::{self, sh_quote};

/// The provider of an application row. Elephant's word for it, which the
/// launch history is keyed by.
pub const PROVIDER: &str = "desktopapplications";

/// An app as a row of the launcher.
fn row(app: &App) -> SearchResult {
    let subtext = if app.generic.is_empty() {
        &app.comment
    } else {
        &app.generic
    };
    SearchResult {
        identifier: app.id.clone(),
        text: app.name.clone(),
        subtext: subtext.clone(),
        icon: app.icon.clone(),
        provider: PROVIDER.into(),
        score: 0,
        actions: vec!["start".into()],
    }
}

/// The shell line that starts it. `terminal` is the command a program without
/// a window of its own runs under.
fn command_line(app: &App, terminal: &[String]) -> String {
    let wrap: &[String] = if app.terminal { terminal } else { &[] };
    let words: Vec<String> = wrap.iter().chain(&app.exec).map(|a| sh_quote(a)).collect();
    let run = format!("exec {}", words.join(" "));
    if app.dir.is_empty() {
        run
    } else {
        format!("cd {} && {run}", sh_quote(&app.dir))
    }
}

// ── Finding one ─────────────────────────────────────────────────────────

/// From here a word fits the app's name.
const NAMED: u32 = 55;
/// From here it fits what the app calls itself otherwise: its kind, its
/// keywords, its program. Under it, only its description.
const KIND: u32 = 40;

/// What a query found: the apps it names, and those it only describes.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub named: Vec<SearchResult>,
    pub described: Vec<SearchResult>,
}

fn words_of(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

/// How well one lowercased query word fits `app`; `None` when it does not.
fn word_score(app: &App, word: &str) -> Option<u32> {
    let name = app.name.to_lowercase();
    let starts = |s: &str| {
        let s = s.to_lowercase();
        s.starts_with(word) || words_of(&s).any(|w| w.starts_with(word))
    };
    let program = app
        .exec
        .first()
        .map(|p| p.rsplit('/').next().unwrap_or(p))
        .unwrap_or_default();
    if name.starts_with(word) {
        Some(90)
    } else if starts(&name) {
        Some(80)
    } else if name.contains(word) {
        Some(60)
    } else if starts(&app.generic) || app.keywords.iter().any(|k| starts(k)) {
        Some(50)
    } else if starts(app.id.trim_end_matches(".desktop")) || starts(program) {
        Some(45)
    } else if starts(&app.comment) {
        Some(20)
    } else if initials(&name).starts_with(word) && word.chars().count() >= 2 {
        Some(55)
    } else {
        None
    }
}

/// The first letter of each word: "vsc" for Visual Studio Code. No looser
/// than that: letters in order anywhere in the name made "blur" find
/// Bluetooth Manager, and a setting's query that also finds an app does not
/// open its controls (`Phase::GradingRail`).
fn initials(name: &str) -> String {
    words_of(name).filter_map(|w| w.chars().next()).collect()
}

/// The apps that have every word of `query`, best first. All of them, as
/// named, for an empty query, by name.
fn find(apps: &[App], query: &str) -> Found {
    let query = query.trim().to_lowercase();
    let mut hits: Vec<(u32, &App)> = apps
        .iter()
        .filter_map(|a| {
            let worst = query
                .split_whitespace()
                .map(|w| word_score(a, w))
                .try_fold(100, |worst, s| Some(worst.min(s?)))?;
            // The whole name typed out comes before one that goes on.
            let exact = !query.is_empty() && a.name.to_lowercase() == query;
            Some((if exact { 101 } else { worst }, a))
        })
        .collect();
    // Stable, so equals stay in name order.
    hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    // A word of a description counts only when no app fits better.
    if hits.first().is_some_and(|(s, _)| *s >= KIND) {
        hits.retain(|(s, _)| *s >= KIND);
    }
    let (named, described): (Vec<_>, Vec<_>) = hits.into_iter().partition(|(s, _)| *s >= NAMED);
    let rows = |hits: Vec<(u32, &App)>| hits.into_iter().map(|(_, a)| row(a)).collect();
    Found {
        named: rows(named),
        described: rows(described),
    }
}

/// The installed app that a setting called `setting` is named after, when
/// `query` means the app: the setting's name has the app's whole name in it
/// ("foot colours", Foot), and every word of the query starts a word of the
/// app's ("fo", "chrome" for Google Chrome, but not "foot colours"). `None`
/// until the apps are read. Compares strings only, for the key's own frame.
pub(crate) fn namesake(setting: &str, query: &str) -> Option<SearchResult> {
    namesake_in(apps::kept()?.shown(), setting, query)
}

fn namesake_in(apps: &[App], setting: &str, query: &str) -> Option<SearchResult> {
    let words = |s: &str| -> Vec<String> { words_of(&s.to_lowercase()).map(Into::into).collect() };
    let (setting, query) = (words(setting), words(query));
    if query.is_empty() {
        return None;
    }
    apps.iter()
        .find(|a| {
            let name = words(&a.name);
            !name.is_empty()
                && setting.windows(name.len()).any(|w| w == name)
                && query.iter().all(|q| name.iter().any(|n| n.starts_with(q)))
        })
        .map(row)
}

/// This many apps before the first of elephant's rows, so a short query
/// that many apps match still shows the other kinds.
const APPS_FIRST: usize = 7;

/// The apps' rows and elephant's as one list, best first. `rank` moves up
/// what is used most, and only within its own part: an app the query names
/// stays above one it describes ("cl" is Claude before Slack, "Slack Client
/// for Linux", however often Slack is started).
pub fn with_others(
    found: Found,
    others: Vec<SearchResult>,
    rank: impl Fn(Vec<SearchResult>) -> Vec<SearchResult>,
) -> Vec<SearchResult> {
    let mut out = rank(found.named);
    let more_named = out.split_off(out.len().min(APPS_FIRST));
    let mut described = found.described;
    let more_described = described.split_off(described.len().min(APPS_FIRST - out.len()));
    described.extend(others);
    out.extend(rank(described));
    out.extend(more_named);
    out.extend(more_described);
    out
}

// ── The process's list ──────────────────────────────────────────────────

/// Install these apps, each an id and a name, in place of the computer's.
#[cfg(test)]
pub(crate) fn install_for_test(apps: &[(&str, &str)]) {
    let app = |&(id, name): &(&str, &str)| App {
        id: id.into(),
        name: name.into(),
        shown: true,
        exec: vec!["true".into()],
        ..App::default()
    };
    apps::keep(apps::Apps::new(apps.iter().map(app).collect()));
}

/// The apps for `query`, from a worker. The empty query is the launcher
/// opening, so it reads what is installed now.
pub fn search(query: &str) -> Found {
    let apps = match apps::kept() {
        Some(apps) if !query.trim().is_empty() => apps,
        _ => apps::refresh(),
    };
    find(apps.shown(), query)
}

/// The installed app a window with `app_id` is of, as its row. From a worker.
pub(crate) fn of_window(app_id: &str) -> Option<SearchResult> {
    let apps = apps::for_windows(&[app_id]);
    apps.find(app_id).map(row).or_else(|| {
        (apps.shown().iter())
            .map(row)
            .find(|r| crate::windows::is_named(r, app_id))
    })
}

/// Whether the app `id` is the one that a window with `app_id` is of. For the
/// key's own frame: `false` until the apps are read.
pub(crate) fn owns_window(id: &str, app_id: &str) -> bool {
    apps::kept().is_some_and(|apps| apps.find(app_id).is_some_and(|a| a.id == id))
}

/// Whether the app `id` is known to be gone. False until the list is read.
pub fn is_gone(id: &str) -> bool {
    apps::kept().is_some_and(|apps| !apps.shown().iter().any(|a| a.id == id))
}

/// Terminals to run a terminal program in when the session names none, with
/// what each takes before the command.
const TERMINALS: &[(&str, &[&str])] = &[
    ("alacritty", &["-e"]),
    ("ghostty", &["-e"]),
    ("kitty", &[]),
    ("foot", &[]),
    ("wezterm", &["start", "--"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("xterm", &["-e"]),
];

/// The command a terminal program runs under: `xdg-terminal-exec`, then
/// `$TERMINAL`, then the first installed of [`TERMINALS`].
fn terminal(path: &[PathBuf], preferred: Option<&str>) -> Vec<String> {
    let with = |program: &str, args: &[&str]| {
        std::iter::once(program)
            .chain(args.iter().copied())
            .map(str::to_string)
            .collect()
    };
    if is_program(path, "xdg-terminal-exec") {
        return with("xdg-terminal-exec", &[]);
    }
    if let Some(t) = preferred.filter(|t| is_program(path, t)) {
        let base = t.rsplit('/').next().unwrap_or(t);
        let args = TERMINALS.iter().find(|(n, _)| *n == base);
        return with(t, args.map_or(&["-e"], |(_, a)| a));
    }
    TERMINALS
        .iter()
        .find(|(n, _)| is_program(path, n))
        .map(|(n, a)| with(n, a))
        .unwrap_or_default()
}

/// Start a program in a terminal. Blocking, for a worker.
pub fn launch_in_terminal(program: &str, args: &[&str]) -> Result<(), String> {
    let exec = std::iter::once(program).chain(args.iter().copied());
    let app = App {
        exec: exec.map(str::to_string).collect(),
        terminal: true,
        ..App::default()
    };
    start(&app, program)
}

/// Whether there is a terminal to start a program in.
pub fn has_terminal() -> bool {
    let preferred = std::env::var("TERMINAL").ok();
    !terminal(&Session::current().path, preferred.as_deref()).is_empty()
}

/// Start the app `id`. Blocking, for a worker.
pub fn launch(id: &str) -> Result<(), String> {
    let of = |apps: &[App]| apps.iter().find(|a| a.id == id).cloned();
    let app = apps::kept()
        .and_then(|apps| of(apps.shown()))
        .or_else(|| of(apps::refresh().shown()))
        .ok_or_else(|| format!("no application {id}"))?;
    start(&app, id)
}

fn start(app: &App, id: &str) -> Result<(), String> {
    let preferred = std::env::var("TERMINAL").ok();
    let terminal = terminal(&Session::current().path, preferred.as_deref());
    if app.terminal && terminal.is_empty() {
        return Err(format!("{id} needs a terminal, and none was found"));
    }
    posture_base_core::sway::ipc::run_command_blocking(&sources::exec_line(
        "sh",
        &command_line(app, &terminal),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, generic: &str, keywords: &[&str]) -> App {
        App {
            id: format!("{id}.desktop"),
            name: name.into(),
            generic: generic.into(),
            keywords: keywords.iter().map(|k| k.to_string()).collect(),
            exec: vec![id.into()],
            shown: true,
            ..App::default()
        }
    }

    #[test]
    fn the_command_line_is_quoted_and_wrapped() {
        let mut a = app("top", "Top", "", &[]);
        a.exec = vec!["top".into(), "it's; $HOME".into()];
        let term = ["foot".to_string()];
        assert_eq!(command_line(&a, &term), r"exec 'top' 'it'\''s; $HOME'");
        a.terminal = true;
        a.dir = "/my dir".into();
        assert_eq!(
            command_line(&a, &term),
            r"cd '/my dir' && exec 'foot' 'top' 'it'\''s; $HOME'"
        );
    }

    #[test]
    fn the_better_match_comes_first() {
        let apps = [
            app("blueman-manager", "Bluetooth Manager", "", &[]),
            app("campfire", "Campfire", "Chat", &[]),
            app("firefox", "Firefox", "Web Browser", &["internet"]),
            app("firewall", "Firewall", "", &[]),
            app("org.gnome.clocks", "Clocks", "", &["timer"]),
            App {
                comment: "Slack Client for Linux".into(),
                ..app("slack", "Slack", "", &[])
            },
        ];
        let named = |q: &str| texts(find(&apps, q).named);
        let described = |q: &str| texts(find(&apps, q).described);
        assert_eq!(named("fire"), ["Firefox", "Firewall", "Campfire"]);
        assert_eq!(named("bm"), ["Bluetooth Manager"]);
        assert_eq!(described("browser"), ["Firefox"]);
        assert_eq!(described("web fire"), ["Firefox"]);
        assert_eq!(described("TIMER"), ["Clocks"]);
        // By its description, only when nothing fits better.
        assert_eq!(described("linux"), ["Slack"]);
        assert!(described("cl").is_empty());
        for none in ["blur", "5 usd in sek"] {
            assert!(
                named(none).is_empty() && described(none).is_empty(),
                "{none}"
            );
        }
        assert_eq!(named("").len(), 6);
    }

    #[test]
    fn a_setting_named_after_an_app_knows_it() {
        let apps = [
            app("foot", "Foot", "", &[]),
            app("footclient", "Foot Client", "", &[]),
            app("chrome", "Google Chrome", "", &[]),
            app("darktable", "Darktable", "", &[]),
        ];
        let of = |setting, query| namesake_in(&apps, setting, query).map(|r| r.text);
        // The rule does not lean on what else the setting's name says.
        for setting in ["foot", "foot colours", "Colours of Foot"] {
            assert_eq!(of(setting, "foot").as_deref(), Some("Foot"));
            assert_eq!(of(setting, "FO").as_deref(), Some("Foot"));
            assert_eq!(of(setting, "foot colours"), None);
        }
        for query in ["chrome", "goo", "google chr"] {
            assert_eq!(of("Google Chrome", query).as_deref(), Some("Google Chrome"));
        }
        // Part of an app's name is not the app.
        assert_eq!(of("Chrome", "chrome"), None);
        assert_eq!(of("Mode", "dark"), None);
        assert_eq!(of("kitty colours", "kitty"), None);
        assert_eq!(of("foot", ""), None);
    }

    fn texts(rows: Vec<SearchResult>) -> Vec<String> {
        rows.into_iter().map(|r| r.text).collect()
    }

    #[test]
    fn use_moves_an_app_only_among_its_equals() {
        let row = |t: &str| row(&app(t, t, "", &[]));
        let found = Found {
            named: vec![row("claude"), row("clocks")],
            described: vec![row("altair"), row("slack")],
        };
        // The last of each part is the one used most.
        let all = with_others(found, Vec::new(), |mut v| {
            v.reverse();
            v
        });
        assert_eq!(texts(all), ["clocks", "claude", "slack", "altair"]);
    }

    #[test]
    fn other_kinds_are_not_pushed_out_by_many_apps() {
        let row = |t: &str| row(&app(t, t, "", &[]));
        let found = Found {
            named: (0..9).map(|i| row(&format!("s{i}"))).collect(),
            described: vec![row("kind")],
        };
        let all = texts(with_others(found, vec![row("other")], |v| v));
        assert_eq!(all[6..], ["s6", "other", "s7", "s8", "kind"]);
    }
}
