//! The description of a module: `<id>.json`, checked as a whole. One that is
//! wrong in any way is logged and left out, because half a module is a button
//! that does something else than its author meant.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use posture_base_core::paths;
use posture_system::systemd::{Unit, Verb};

/// The format this build reads.
const VERSION: u32 = 1;
/// A description larger than this is something else.
const MAX_BYTES: u64 = 64 * 1024;

/// One module, as described. The strings live as long as the process: the
/// registries of pages, prefixes and search entries hold static ones.
#[derive(Debug, PartialEq)]
pub struct Module {
    pub id: &'static str,
    pub title: &'static str,
    /// A character of the icon font.
    pub icon: &'static str,
    /// What opens the page, `:id` always among them.
    pub prefixes: &'static [&'static str],
    /// Keep the icon in the bar while the status is idle.
    pub always_visible: bool,
    pub source: Source,
    /// How old a state file may be before it counts as a warning.
    pub stale_after_s: Option<u64>,
    /// Run when the page opens, to bring the state up to date.
    pub refresh: Option<Command>,
    pub actions: BTreeMap<String, Action>,
}

/// Where a module's state comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    File(PathBuf),
    Unit(Unit),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: String,
    pub command: Command,
    /// The question to ask before it runs.
    pub confirm: Option<String>,
}

/// What an action or a refresh does.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A program and its arguments. No shell reads them.
    Run(Vec<String>),
    /// Start or stop systemd units.
    Units(Vec<Unit>, Verb),
}

// ── The file ────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    id: String,
    title: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    prefixes: Vec<String>,
    #[serde(default)]
    always_visible: bool,
    state: StateFrom,
    #[serde(default)]
    stale_after_s: Option<u64>,
    #[serde(default)]
    refresh: Option<Does>,
    #[serde(default)]
    actions: BTreeMap<String, ActionFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateFrom {
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    user: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Does {
    #[serde(default)]
    run: Option<Vec<String>>,
    #[serde(default)]
    start: Option<OneOrMore>,
    #[serde(default)]
    stop: Option<OneOrMore>,
    #[serde(default)]
    user: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionFile {
    label: String,
    #[serde(default)]
    confirm: Option<String>,
    // Spelled out again: serde cannot flatten and deny unknown fields.
    #[serde(default)]
    run: Option<Vec<String>>,
    #[serde(default)]
    start: Option<OneOrMore>,
    #[serde(default)]
    stop: Option<OneOrMore>,
    #[serde(default)]
    user: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMore {
    One(String),
    More(Vec<String>),
}

impl OneOrMore {
    fn list(self) -> Vec<String> {
        match self {
            OneOrMore::One(name) => vec![name],
            OneOrMore::More(names) => names,
        }
    }
}

impl Does {
    fn command(self) -> Result<Command, String> {
        let units = |names: OneOrMore, verb| {
            let names = names.list();
            if names.is_empty() {
                return Err("names no unit".to_string());
            }
            let units: Result<Vec<_>, _> = names.iter().map(|n| unit(n, self.user)).collect();
            Ok(Command::Units(units?, verb))
        };
        match (self.run, self.start, self.stop) {
            (Some(argv), None, None) if argv.first().is_some_and(|p| !p.is_empty()) => {
                Ok(Command::Run(argv))
            }
            (None, Some(names), None) => units(names, Verb::Start),
            (None, None, Some(names)) => units(names, Verb::Stop),
            _ => Err("needs exactly one of run, start and stop".into()),
        }
    }
}

/// A unit by its whole name. `systemctl` would take a leading dash for an
/// option and a `*` for a pattern.
fn unit(name: &str, user: bool) -> Result<Unit, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || ":_.\\@-".contains(c);
    if name.starts_with('-') || !name.contains('.') || !name.chars().all(plain) {
        return Err(format!("`{name}` is not the full name of a unit"));
    }
    Ok(if user {
        Unit::user(name)
    } else {
        Unit::system(name)
    })
}

/// Lower case letters, digits and dashes: it names a file, a unit and a page.
fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The state file's path: absolute, `~/...`, or in the runtime directory.
fn state_path(path: &str) -> Result<PathBuf, String> {
    let full = match path.strip_prefix("$XDG_RUNTIME_DIR/") {
        Some(rest) => paths::runtime_dir()
            .ok_or("there is no $XDG_RUNTIME_DIR")?
            .join(rest),
        None => paths::expand_home(path),
    };
    if !full.is_absolute() {
        return Err(format!("the state file `{path}` is not a full path"));
    }
    Ok(full)
}

/// Read the description `text` of the module `id`.
pub fn parse(id: &str, text: &str) -> Result<Module, String> {
    let file: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if file.version != VERSION {
        return Err(format!(
            "version {} is not one this Posture reads ({VERSION})",
            file.version
        ));
    }
    if file.id != id || !is_id(id) {
        return Err(format!(
            "the id `{}` has to be the file's name, in a-z, 0-9 and -",
            file.id
        ));
    }
    let title = file.title.trim();
    if title.is_empty() || title.chars().any(char::is_control) {
        return Err("the title is empty or has control characters".into());
    }
    let source = match (file.state.file, file.state.unit) {
        (Some(path), None) => Source::File(state_path(&path)?),
        (None, Some(name)) => Source::Unit(unit(&name, file.state.user)?),
        _ => return Err("the state needs exactly one of file and unit".into()),
    };
    let mut prefixes = Vec::new();
    for prefix in file.prefixes.into_iter().chain([format!(":{id}")]) {
        if !prefix.strip_prefix(':').is_some_and(is_id) {
            return Err(format!("`{prefix}` is not a colon and a word"));
        }
        if !prefixes.contains(&prefix) {
            prefixes.push(prefix);
        }
    }
    let mut actions = BTreeMap::new();
    for (name, a) in file.actions {
        let does = Does {
            run: a.run,
            start: a.start,
            stop: a.stop,
            user: a.user,
        };
        let command = does
            .command()
            .map_err(|e| format!("the action `{name}` {e}"))?;
        let action = Action {
            label: a.label,
            command,
            confirm: a.confirm,
        };
        actions.insert(name, action);
    }
    let refresh = file
        .refresh
        .map(Does::command)
        .transpose()
        .map_err(|e| format!("the refresh {e}"))?;
    let kept: Vec<&'static str> = prefixes.into_iter().map(keep).collect();
    Ok(Module {
        id: keep(id.to_string()),
        title: keep(title.to_string()),
        icon: icon(file.icon.as_deref(), id),
        prefixes: kept.leak(),
        always_visible: file.always_visible,
        source,
        stale_after_s: file.stale_after_s,
        refresh,
        actions,
    })
}

fn keep(s: String) -> &'static str {
    s.leak()
}

/// The modules in `dirs`; one in a later directory replaces its namesake.
pub(crate) fn read_dirs(dirs: &[PathBuf]) -> Vec<Module> {
    let mut found = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for path in entries.flatten().map(|e| e.path()) {
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str()?.strip_suffix(".json"))
            else {
                continue;
            };
            match read(id, &path) {
                Ok(module) => {
                    found.insert(id.to_string(), module);
                }
                Err(e) => log::warn!("module {}: {e}; left out", path.display()),
            }
        }
    }
    found.into_values().collect()
}

fn read(id: &str, path: &Path) -> Result<Module, String> {
    let text = read_capped(path, MAX_BYTES).map_err(|e| e.to_string())?;
    parse(id, &text)
}

/// A regular file of at most `max` bytes. Anything else is refused before it
/// is opened: a pipe would hold the reader until somebody writes to it.
pub(crate) fn read_capped(path: &Path, max: u64) -> std::io::Result<String> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() || meta.len() > max {
        return Err(std::io::Error::other(format!(
            "not a regular file of at most {max} bytes"
        )));
    }
    std::fs::read_to_string(path)
}

// ── Icons ───────────────────────────────────────────────────────────────

/// The icons a description can name, Material Design ones of the Nerd Font.
pub const ICONS: &[(&str, &str)] = &[
    ("account", "\u{f0004}"),
    ("alert", "\u{f0026}"),
    ("backup", "\u{f006f}"),
    ("bell", "\u{f009a}"),
    ("bug", "\u{f00e4}"),
    ("calendar", "\u{f00ed}"),
    ("chart", "\u{f012a}"),
    ("clock", "\u{f0150}"),
    ("cloud", "\u{f015f}"),
    ("coffee", "\u{f0176}"),
    ("cog", "\u{f0493}"),
    ("database", "\u{f01bc}"),
    ("disk", "\u{f02ca}"),
    ("docker", "\u{f0868}"),
    ("download", "\u{f01da}"),
    ("email", "\u{f01ee}"),
    ("eye", "\u{f0208}"),
    ("flash", "\u{f0241}"),
    ("folder", "\u{f024b}"),
    ("git", "\u{f062c}"),
    ("heart", "\u{f02d1}"),
    ("home", "\u{f02dc}"),
    ("key", "\u{f0306}"),
    ("light", "\u{f0335}"),
    ("network", "\u{f0317}"),
    ("package", "\u{f03d6}"),
    ("printer", "\u{f042a}"),
    ("puzzle", PUZZLE),
    ("robot", "\u{f06a9}"),
    ("rocket", "\u{f14de}"),
    ("server", "\u{f048b}"),
    ("shield", "\u{f0565}"),
    ("sync", "\u{f04e6}"),
    ("temperature", "\u{f050f}"),
    ("upload", "\u{f0167}"),
    ("web", "\u{f059f}"),
    ("wrench", "\u{f05b7}"),
];

/// What a module without a known icon gets.
const PUZZLE: &str = "\u{f0431}";

fn icon(name: Option<&str>, id: &str) -> &'static str {
    let Some(name) = name else {
        return PUZZLE;
    };
    if let Some((_, glyph)) = ICONS.iter().find(|(n, _)| *n == name) {
        return glyph;
    }
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && !c.is_control()
        && !c.is_whitespace()
    {
        return keep(name.to_string());
    }
    log::warn!("module {id}: no icon is called `{name}`");
    PUZZLE
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in docs/MODULES.md, which is what people start from.
    fn example() -> String {
        let docs =
            Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../docs/MODULES.md");
        let docs = std::fs::read_to_string(docs).unwrap();
        let from = docs.find("```json\n").unwrap() + 8;
        let len = docs[from..].find("```").unwrap();
        docs[from..from + len].to_string()
    }

    fn with(change: impl Fn(&mut serde_json::Value)) -> Result<Module, String> {
        let mut value = serde_json::json!({
            "version": 1, "id": "m", "title": "M", "state": { "file": "/run/m.json" }
        });
        change(&mut value);
        parse("m", &value.to_string())
    }

    #[test]
    fn the_documented_example_is_read() {
        let m = parse("my-update", &example()).unwrap();
        assert_eq!(m.title, "System update");
        assert_eq!(m.icon, "\u{f01da}");
        assert_eq!(m.prefixes, [":update", ":my-update"]);
        assert_eq!(
            m.actions["apply"].command,
            Command::Units(vec![Unit::system("my-update.service")], Verb::Start)
        );
        assert!(matches!(m.refresh, Some(Command::Run(_))));
    }

    #[test]
    fn the_least_a_module_needs() {
        let m = with(|_| ()).unwrap();
        assert_eq!((m.icon, m.prefixes), (PUZZLE, &[":m"][..]));
        assert!(!m.always_visible && m.actions.is_empty() && m.refresh.is_none());
    }

    #[test]
    fn a_wrong_description_is_refused_whole() {
        use serde_json::json;
        type Change = fn(&mut serde_json::Value);
        let wrong: [(&str, Change); 14] = [
            ("another version", |v| v["version"] = json!(2)),
            ("another id", |v| v["id"] = json!("n")),
            ("an unknown field", |v| v["colour"] = json!("red")),
            ("no title", |v| v["title"] = json!(" ")),
            ("no state", |v| v["state"] = json!({})),
            ("two states", |v| {
                v["state"] = json!({"file": "/a", "unit": "a.service"})
            }),
            ("a relative file", |v| {
                v["state"] = json!({"file": "a.json"})
            }),
            ("an option as unit", |v| {
                v["state"] = json!({"unit": "--now.service"})
            }),
            ("a pattern as unit", |v| {
                v["state"] = json!({"unit": "*.service"})
            }),
            ("a prefix without colon", |v| v["prefixes"] = json!(["up"])),
            ("a bare colon", |v| v["prefixes"] = json!([":"])),
            ("an action that does nothing", |v| {
                v["actions"] = json!({"a": {"label": "A"}})
            }),
            (
                "an action that does two things",
                |v| v["actions"] = json!({"a": {"label": "A", "run": ["a"], "stop": "a.service"}}),
            ),
            ("an empty command", |v| v["refresh"] = json!({"run": []})),
        ];
        for (what, change) in wrong {
            assert!(with(change).is_err(), "{what}");
        }
        assert!(parse("../m", "{}").is_err() && parse("m", "").is_err());
    }

    #[test]
    fn an_action_can_start_several_units() {
        let m = with(|v| {
            v["actions"] = serde_json::json!({
                "a": {"label": "A", "start": ["a.service", "b.service"], "user": true}
            })
        });
        let units = vec![Unit::user("a.service"), Unit::user("b.service")];
        assert_eq!(
            m.unwrap().actions["a"].command,
            Command::Units(units, Verb::Start)
        );
    }

    #[test]
    fn a_users_module_replaces_the_systems_and_a_bad_one_is_left_out() {
        let base = std::env::temp_dir().join(format!("posture-modules-{}", std::process::id()));
        let (system, user) = (base.join("system"), base.join("user"));
        let write = |dir: &Path, id: &str, title: &str| {
            std::fs::create_dir_all(dir).unwrap();
            let text = serde_json::json!({
                "version": 1, "id": id, "title": title, "state": { "file": "/run/m.json" }
            });
            std::fs::write(dir.join(format!("{id}.json")), text.to_string()).unwrap();
        };
        write(&system, "a", "System's");
        write(&system, "b", "Only here");
        write(&user, "a", "User's");
        std::fs::write(user.join("broken.json"), "{").unwrap();
        std::fs::write(user.join("notes.txt"), "not one").unwrap();
        let found = read_dirs(&[system, user, base.join("missing")]);
        let titles: Vec<_> = found.iter().map(|m| (m.id, m.title)).collect();
        assert_eq!(titles, [("a", "User's"), ("b", "Only here")]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn an_icon_is_a_name_or_one_character() {
        assert_eq!(icon(Some("server"), "m"), "\u{f048b}");
        assert_eq!(icon(Some("λ"), "m"), "λ");
        for wrong in ["no such", "", " ", "\n"] {
            assert_eq!(icon(Some(wrong), "m"), PUZZLE, "{wrong:?}");
        }
    }
}
