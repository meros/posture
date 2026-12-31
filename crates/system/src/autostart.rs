//! Apps that are set to open at login: the entries in `~/.config/autostart`
//! and in the system's folders.
//!
//! systemd makes a unit of each entry, all wanted by
//! `xdg-desktop-autostart.target`, which nothing in a sway or Poise session
//! starts. Posture does, through a unit of its own ([`UNIT`]), under three
//! rules:
//!
//! - **Not before a yes** (`startup.apps`). Until then [`first_look`] says that
//!   the shell may ask.
//! - **Not twice.** When the session starts systemd's target itself, Posture
//!   leaves it alone.
//! - **Only at a login.** The first shell of a session decides and writes down
//!   that it did, with what tells the session apart ([`Login`]). A restart or an update of the shell
//!   finds that note and starts nothing, whatever the setting says by then.
//!
//! systemd starts all entries or none, the system's with the user's, so
//! [`entries`] lists both. It follows the rules of
//! `systemd-xdg-autostart-generator`, not those of other desktops: what it
//! lists is what systemd will start.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::systemd::{self, Unit, Verb};

pub mod choice;

/// The unit that keeps systemd's target wanted for the whole session. A
/// computer without it (an older config, or one that writes its units itself)
/// gets no question and no apps.
pub const UNIT: &str = "posture-autostart.target";
const SYSTEMD_TARGET: &str = "xdg-desktop-autostart.target";
const SESSION: &str = "graphical-session.target";

/// How old a session may be when its first shell decides. Older, and this is
/// no login: a version of Posture that knows about these apps came into a
/// session that was already running.
const LOGIN: Duration = Duration::from_secs(120);

// ── The entries ─────────────────────────────────────────────────────────

/// An entry that systemd would start in this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its file.
    pub path: PathBuf,
    /// In the user's language.
    pub name: String,
    /// A name in the icon theme, or a file; empty for none.
    pub icon: String,
    /// In the user's own folder, not the system's.
    pub own: bool,
    /// A part of the system with no window of its own (`NoDisplay`).
    pub background: bool,
}

const GROUP: &str = "Desktop Entry";

/// Where the entries are, and for which desktop.
struct Places {
    /// The user's folder.
    own: PathBuf,
    /// The system's folders, the most important first.
    system: Vec<PathBuf>,
    /// `XDG_CURRENT_DESKTOP`'s names.
    desktops: Vec<String>,
}

/// The user's folder of entries.
pub fn own_folder() -> Option<PathBuf> {
    Some(posture_base_core::paths::config_dir()?.join("autostart"))
}

/// Every entry that systemd would start in this session, by name. Reads
/// files: not for the main thread.
pub fn entries() -> Vec<Entry> {
    let Some(own) = own_folder() else {
        return Vec::new();
    };
    entries_in(&places(own))
}

fn places(own: PathBuf) -> Places {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let system = var("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    Places {
        own,
        system: std::env::split_paths(&system)
            .map(|d| d.join("autostart"))
            .collect(),
        desktops: var("XDG_CURRENT_DESKTOP")
            .map(|d| d.split(':').map(str::to_string).collect())
            .unwrap_or_default(),
    }
}

fn entries_in(places: &Places) -> Vec<Entry> {
    let all = listed_in(places).into_iter();
    all.filter(|(_, on)| *on).map(|(entry, _)| entry).collect()
}

/// Every entry that would start, and every one that would but for a
/// `Hidden=true` in the user's own folder: whether it is on.
fn listed_in(places: &Places) -> Vec<(Entry, bool)> {
    // A file hides those of the same name in later folders, also when it is
    // itself hidden: that is how a user turns off an entry of the system.
    let mut seen = HashSet::new();
    // The user's files that only turn off one of the system.
    let mut masks = HashSet::new();
    let mut out = Vec::new();
    let folders =
        std::iter::once((&places.own, true)).chain(places.system.iter().map(|d| (d, false)));
    for (folder, own) in folders {
        let Ok(files) = std::fs::read_dir(folder) else {
            continue;
        };
        for path in files.flatten().map(|f| f.path()) {
            let Some(file) = path.file_name().filter(|_| path.is_file()) else {
                continue;
            };
            let file = file.to_owned();
            let masked = !seen.insert(file.clone());
            if masked && !masks.remove(&file) {
                continue;
            }
            match read(&path, own, &places.desktops) {
                Read::Entry(entry, on) if on || own => out.push((entry, on && !masked)),
                Read::Mask if own => {
                    masks.insert(file);
                }
                // Not even what a later folder has.
                _ => {}
            }
        }
    }
    out.sort_by_cached_key(|(e, _)| (e.name.to_lowercase(), e.path.clone()));
    out
}

/// What a file says to systemd.
enum Read {
    /// An entry that it could start here, and does unless it is hidden.
    Entry(Entry, bool),
    /// Only that nothing of this name starts.
    Mask,
    Nothing,
}

fn read(path: &Path, own: bool, desktops: &[String]) -> Read {
    let file = glib::KeyFile::new();
    if let Err(e) = file.load_from_file(path, glib::KeyFileFlags::NONE) {
        log::debug!("autostart: {}: {e}", path.display());
        return Read::Nothing;
    }
    let hidden = file
        .string(GROUP, "Hidden")
        .is_ok_and(|v| is_yes(v.as_str()));
    match startable(&file, path, own, desktops) {
        Some(entry) => Read::Entry(entry, !hidden),
        None if hidden => Read::Mask,
        None => Read::Nothing,
    }
}

fn is_yes(value: &str) -> bool {
    ["true", "yes", "on", "1"].contains(&value.trim().to_lowercase().as_str())
}

/// The entry in `file`, hidden or not, or `None` for one that systemd does
/// not start.
fn startable(file: &glib::KeyFile, path: &Path, own: bool, desktops: &[String]) -> Option<Entry> {
    let text = |key: &str| file.string(GROUP, key).ok().map(String::from);
    let on = |key: &str| text(key).is_some_and(|v| is_yes(&v));
    // `None` without the key, or with an empty one.
    let names_us = |key: &str| {
        let list: Vec<String> = text(key)?
            .split(';')
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .collect();
        (!list.is_empty()).then(|| list.iter().any(|d| desktops.contains(d)))
    };

    if text("Type").as_deref() != Some("Application")
        || on("X-systemd-skip")
        || names_us("OnlyShowIn") == Some(false)
        || names_us("NotShowIn") == Some(true)
    {
        return None;
    }
    let there = |program: &str| glib::find_program_in_path(program).is_some();
    if text("TryExec").is_some_and(|p| !p.is_empty() && !there(&p)) {
        return None;
    }
    let command = glib::shell_parse_argv(text("Exec")?).ok()?;
    if !there(command.first()?.to_str()?) {
        return None;
    }
    let name = file
        .locale_string(GROUP, "Name", None)
        .map(String::from)
        .ok()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()))?;
    Some(Entry {
        path: path.to_path_buf(),
        name,
        icon: text("Icon").unwrap_or_default(),
        own,
        background: on("NoDisplay"),
    })
}

// ── The decision ────────────────────────────────────────────────────────

/// What tells one login from another. The runtime folder can outlive a logout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Login {
    /// The `InvocationID` of the session's target.
    session: String,
    /// logind's id of the session on the screen.
    #[serde(default)]
    logind: String,
    /// The compositor's socket, which sway names after its process.
    #[serde(default)]
    socket: String,
}

impl Login {
    /// The target can stay up from one login to the next: sway does not always
    /// get to stop it, and with linger the user's manager stays. Then a new
    /// login has another logind session and another compositor. One of them
    /// alone is not enough: Poise can be replaced in a running session.
    fn is(&self, other: &Login) -> bool {
        let moved = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a != b;
        self.session == other.session
            && !(moved(&self.logind, &other.logind) && moved(&self.socket, &other.socket))
    }
}

/// What the shells of a session leave for the next one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Note {
    #[serde(flatten)]
    login: Login,
    /// Posture has started the apps in this session.
    #[serde(default)]
    opened: bool,
    /// The question has been put in this session.
    #[serde(default)]
    asked: bool,
}

/// What systemd says.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    /// [`UNIT`] is there, and not masked.
    unit: bool,
    /// `None` when the session's target is not up.
    login: Option<Login>,
    /// How long the session's target has been up.
    age: Duration,
    /// How long the compositor's socket has been there.
    socket_age: Duration,
    /// systemd's target is up or on its way.
    running: bool,
    /// A unit that is not ours wants it: the session starts them itself.
    wanted: bool,
}

/// What there is to do about these apps when a shell starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Nothing, for as long as this shell runs.
    Nothing,
    /// Nobody has answered yet: ask, once there is an entry. `asked`: a
    /// shell before this one did, in the same session.
    MayAsk { asked: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    /// `again`: ours is still up from the login before.
    Start {
        again: bool,
    },
    Look(Look),
}

/// The rules at the top of this module. `answer` is the setting.
fn decide(seen: &Seen, note: Option<&Note>, answer: Option<bool>) -> Decision {
    let nothing = Decision::Look(Look::Nothing);
    let (true, Some(login)) = (seen.unit, &seen.login) else {
        return nothing;
    };
    let ours = note.filter(|n| n.login.is(login));
    // The target is the one of the login before, and so is what it started.
    let left = note.filter(|n| ours.is_none() && n.login.session == login.session);
    let again = left.is_some_and(|n| n.opened);
    if seen.wanted || (seen.running && !again) {
        return nothing;
    }
    let age = if left.is_some() {
        seen.socket_age
    } else {
        seen.age
    };
    match answer {
        Some(true) if ours.is_none() && age < LOGIN => Decision::Start { again },
        Some(_) => nothing,
        None => Decision::Look(Look::MayAsk {
            asked: ours.is_some_and(|n| n.asked),
        }),
    }
}

/// Ask systemd. `None` when it cannot be asked.
fn see() -> Option<Seen> {
    let ask = |unit: &str, props: &[&str]| {
        Unit::user(unit)
            .show(props)
            .inspect_err(|e| log::warn!("autostart: {e}"))
            .ok()
    };
    let unit = ask(UNIT, &["LoadState"])?;
    // A unit that is not there says so. Without a word systemd did not answer.
    if unit.get("LoadState").is_empty() {
        return None;
    }
    let session = ask(
        SESSION,
        &[
            "ActiveState",
            "InvocationID",
            "ActiveEnterTimestampMonotonic",
        ],
    )?;
    let mut props = vec!["ActiveState", "Job"];
    props.extend(WANTING);
    let target = ask(SYSTEMD_TARGET, &props)?;
    let mut seen = seen(&unit, &session, &target, monotonic()?);
    if let Some(login) = &mut seen.login {
        login.logind = logind_session();
        // Not `$SWAYSOCK`: a Posture that systemd restarts between two logins
        // is given the one of the compositor that is gone.
        login.socket = posture_base_core::sway::ipc::live_socket()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        seen.socket_age = std::fs::metadata(&login.socket)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|made| made.elapsed().ok())
            .unwrap_or(Duration::MAX);
    }
    Some(seen)
}

/// logind's id of the user's session on the screen, or nothing.
fn logind_session() -> String {
    // SAFETY: no arguments, and it cannot fail.
    let user = unsafe { libc::getuid() }.to_string();
    std::process::Command::new("loginctl")
        .args(["show-user", &user, "--property=Display", "--value"])
        .stdin(std::process::Stdio::null())
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .inspect_err(|e| log::warn!("autostart: loginctl: {e}"))
        .unwrap_or_default()
}

/// The units that pull systemd's target in, as its properties name them. Only
/// units of this session are loaded, so another desktop's are not among them.
const WANTING: [&str; 4] = ["WantedBy", "RequiredBy", "BoundBy", "UpheldBy"];

fn seen(
    unit: &systemd::Properties,
    session: &systemd::Properties,
    target: &systemd::Properties,
    now: Duration,
) -> Seen {
    let id = session.get("InvocationID");
    let since: u64 = session
        .get("ActiveEnterTimestampMonotonic")
        .parse()
        .unwrap_or(0);
    Seen {
        unit: unit.get("LoadState") == "loaded",
        login: (session.get("ActiveState") == "active" && !id.is_empty()).then(|| Login {
            session: id.to_string(),
            ..Login::default()
        }),
        age: now.saturating_sub(Duration::from_micros(since)),
        socket_age: Duration::MAX,
        running: ["active", "activating", "reloading"].contains(&target.get("ActiveState"))
            // Not up yet, but on its way with the rest of the session. No job
            // is an empty line, or a zero.
            || !["", "0"].contains(&target.get("Job")),
        // The unit that will pull it in may only start after this look (uwsm,
        // Home Manager).
        wanted: WANTING
            .iter()
            .flat_map(|by| target.get(by).split_whitespace())
            .any(|by| by != UNIT),
    }
}

/// The clock of systemd's monotonic timestamps.
fn monotonic() -> Option<Duration> {
    // SAFETY: a zeroed timespec is a valid one, and the call only writes it.
    let mut now: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return None;
    }
    Some(Duration::new(now.tv_sec as u64, now.tv_nsec as u32))
}

/// Who starts the apps in this session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Starts {
    #[default]
    Posture,
    /// The session, by itself (Home Manager, uwsm).
    Session,
    /// Nobody: [`UNIT`] is not on this computer.
    Nobody,
}

fn starts(seen: &Seen, note: Option<&Note>) -> Starts {
    let ours = note.is_some_and(|n| {
        n.opened
            && seen
                .login
                .as_ref()
                .is_some_and(|l| n.login.session == l.session)
    });
    if seen.wanted || (seen.running && !ours) {
        Starts::Session
    } else if seen.unit {
        Starts::Posture
    } else {
        Starts::Nobody
    }
}

/// [`Starts`] now. Blocks on `systemctl`.
fn who_starts() -> Starts {
    // The pictures' session has no systemd of its own.
    if let Some(who) = posture_base_core::demo::var("POSTURE_DEMO_LOGIN_APPS") {
        return match who.as_str() {
            "session" => Starts::Session,
            "nobody" => Starts::Nobody,
            _ => Starts::Posture,
        };
    }
    let note = note_path().and_then(|p| read_note(&p));
    see().map(|s| starts(&s, note.as_ref())).unwrap_or_default()
}

fn note_path() -> Option<PathBuf> {
    Some(posture_base_core::paths::runtime_dir()?.join("posture/autostart.json"))
}

fn read_note(path: &Path) -> Option<Note> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_note(path: &Path, note: &Note) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            posture_base_core::fs::create_private_dir(dir)?;
        }
        posture_base_core::fs::write_atomic_private(path, serde_json::to_vec(note)?)
    };
    write().map_err(|e| format!("{}: {e}", path.display()))
}

/// Start the apps if this is a login and the user has said yes, else say
/// whether to ask. Once for each start of the shell, when the bar and its tray
/// are up. Blocks on `systemctl`: for a worker thread.
///
/// A test run leaves the user's session alone.
pub fn first_look(answer: Option<bool>) -> Look {
    if systemd::dry_session() {
        return Look::Nothing;
    }
    let (Some(seen), Some(path)) = (see(), note_path()) else {
        return Look::Nothing;
    };
    // Before systemd reads them.
    choice::refresh();
    let note = read_note(&path);
    let decision = decide(&seen, note.as_ref(), answer);
    // Before anything starts: without the note, the next shell would decide
    // once more.
    if let (true, Some(login)) = (seen.unit, &seen.login)
        && note.is_none_or(|n| !n.login.is(login))
    {
        let note = Note {
            login: login.clone(),
            opened: matches!(decision, Decision::Start { .. }),
            asked: false,
        };
        if let Err(e) = write_note(&path, &note) {
            log::warn!("autostart: nothing opens, for this could not be noted: {e}");
            return Look::Nothing;
        }
    }
    match decision {
        Decision::Look(look) => {
            log::info!("autostart: {look:?}");
            look
        }
        Decision::Start { again } => {
            if again {
                // Down first, or starting it does nothing. An app that is still
                // open stays: systemd's target only wants them.
                for unit in [UNIT, SYSTEMD_TARGET] {
                    if let Err(e) = Unit::user(unit).run(Verb::Stop) {
                        log::warn!("autostart: {e}");
                    }
                }
            }
            // The user's manager can be older than this login, and then knows
            // neither an entry that has come since nor that one has gone.
            if let Err(e) = systemd::reload_user() {
                log::warn!("autostart: {e}");
            }
            match Unit::user(UNIT).queue(Verb::Start) {
                Ok(()) => log::info!("autostart: the apps that open at login are starting"),
                Err(e) => log::error!("autostart: {e}"),
            }
            Look::Nothing
        }
    }
}

/// What to ask about now: every entry that would start. Empty when the user
/// has none of their own, and when the session has started them after all.
/// Blocks: for a worker thread.
pub fn to_ask_about() -> Vec<Entry> {
    let entries = entries();
    if !entries.iter().any(|e| e.own) || see().is_none_or(|s| s.running || s.wanted) {
        return Vec::new();
    }
    entries
}

/// Note that the question has been put, so that a restart does not repeat it.
pub fn asked() {
    let Some(path) = note_path() else { return };
    let Some(note) = read_note(&path) else { return };
    if let Err(e) = write_note(
        &path,
        &Note {
            asked: true,
            ..note
        },
    ) {
        log::warn!("autostart: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Which entries ───────────────────────────────────────────────────

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let dir = std::env::temp_dir()
                .join(format!("posture-autostart-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for sub in ["own", "system"] {
                std::fs::create_dir_all(dir.join(sub)).unwrap();
            }
            Home(dir)
        }
        /// An entry whose program is there, with `lines` added.
        fn entry(&self, file: &str, name: &str, lines: &str) {
            let program = std::env::current_exe().unwrap();
            self.raw(
                file,
                &format!(
                    "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{}\" --quiet %U\n{lines}\n",
                    program.display()
                ),
            );
        }
        fn raw(&self, file: &str, text: &str) {
            std::fs::write(self.0.join(file), text).unwrap();
        }
        fn found(&self) -> Vec<Entry> {
            entries_in(&Places {
                own: self.0.join("own"),
                system: vec![self.0.join("system"), self.0.join("missing")],
                desktops: vec!["poise".into(), "sway".into(), "wlroots".into()],
            })
        }
        fn names(&self) -> Vec<String> {
            self.found().into_iter().map(|e| e.name).collect()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_opens_is_listed_by_name_with_where_it_comes_from() {
        let home = Home::new("list");
        home.entry("own/notes.desktop", "notes", "");
        home.entry("own/chat.desktop", "Chat", "X-GNOME-Autostart-enabled=true");
        home.entry("system/keys.desktop", "Keyring", "NoDisplay=true");
        let found: Vec<_> = home
            .found()
            .into_iter()
            .map(|e| (e.name, e.own, e.background))
            .collect();
        assert_eq!(
            found,
            [
                ("Chat".to_string(), true, false),
                ("Keyring".to_string(), false, true),
                ("notes".to_string(), true, false)
            ]
        );
    }

    #[test]
    fn hidden_and_other_desktops_entries_do_not_open() {
        let home = Home::new("not-here");
        home.entry("own/hidden.desktop", "Hidden", "Hidden=true");
        home.entry("own/gnome.desktop", "GNOME's", "OnlyShowIn=GNOME;KDE;");
        home.entry("own/not-sway.desktop", "Not sway's", "NotShowIn=KDE;sway;");
        home.entry("own/skip.desktop", "Skipped", "X-systemd-skip=true");
        assert_eq!(home.names(), [""; 0]);
        home.entry("own/ours.desktop", "Ours", "OnlyShowIn=GNOME;sway;");
        home.entry("own/not-kde.desktop", "Not KDE's", "NotShowIn=KDE;");
        home.entry("own/empty.desktop", "Everybody's", "OnlyShowIn=");
        assert_eq!(home.names(), ["Everybody's", "Not KDE's", "Ours"]);
    }

    #[test]
    fn a_users_file_stands_in_for_the_systems() {
        let home = Home::new("mask");
        home.entry("system/applet.desktop", "Applet", "");
        home.entry("system/other.desktop", "Other", "");
        home.raw("own/applet.desktop", "[Desktop Entry]\nHidden=true\n");
        assert_eq!(home.names(), ["Other"]);
        // One that nobody can read still does.
        home.raw("own/other.desktop", "not an entry");
        assert_eq!(home.names(), [""; 0]);
    }

    #[test]
    fn a_program_that_is_gone_does_not_open() {
        let home = Home::new("gone");
        home.entry("own/try.desktop", "Try", "TryExec=/nonexistent/app");
        home.raw(
            "own/exec.desktop",
            "[Desktop Entry]\nType=Application\nName=Gone\nExec=/nonexistent/app --tray\n",
        );
        home.raw(
            "own/none.desktop",
            "[Desktop Entry]\nType=Application\nName=None\n",
        );
        home.raw(
            "own/link.desktop",
            "[Desktop Entry]\nType=Link\nName=Link\nExec=sh\n",
        );
        assert_eq!(home.names(), [""; 0]);
    }

    #[test]
    fn an_entry_without_a_name_goes_by_its_file() {
        let home = Home::new("nameless");
        home.entry("own/org.example.Sync.desktop", "", "");
        assert_eq!(home.names(), ["org.example.Sync"]);
    }

    // ── When ────────────────────────────────────────────────────────────

    fn login() -> Seen {
        Seen {
            unit: true,
            login: Some(id("one")),
            age: Duration::from_secs(2),
            socket_age: Duration::from_secs(4),
            running: false,
            wanted: false,
        }
    }

    fn id(session: &str) -> Login {
        Login {
            session: session.into(),
            logind: "1".into(),
            socket: "sway-ipc.1000.700.sock".into(),
        }
    }

    fn note(session: &str, asked: bool) -> Note {
        Note {
            login: id(session),
            opened: false,
            asked,
        }
    }

    const START: Decision = Decision::Start { again: false };
    const NOTHING: Decision = Decision::Look(Look::Nothing);

    fn may_ask(asked: bool) -> Decision {
        Decision::Look(Look::MayAsk { asked })
    }

    #[test]
    fn apps_open_at_a_login_after_a_yes_and_not_before() {
        assert_eq!(decide(&login(), None, None), may_ask(false));
        assert_eq!(decide(&login(), None, Some(false)), NOTHING);
        assert_eq!(decide(&login(), None, Some(true)), START);
        // The note of the session before this one, in a folder that stayed.
        assert_eq!(
            decide(&login(), Some(&note("zero", true)), Some(true)),
            START
        );
        assert_eq!(
            decide(&login(), Some(&note("zero", true)), None),
            may_ask(false)
        );
    }

    #[test]
    fn a_restart_opens_nothing_and_does_not_ask_again() {
        for asked in [false, true] {
            // Also right after the yes, in the first seconds of the session.
            assert_eq!(
                decide(&login(), Some(&note("one", asked)), Some(true)),
                NOTHING
            );
            assert_eq!(
                decide(&login(), Some(&note("one", asked)), None),
                may_ask(asked)
            );
        }
    }

    /// sway did not get to stop the session's target, or the user has linger.
    #[test]
    fn a_new_login_counts_while_the_target_stays_up() {
        let next = Seen {
            login: Some(Login {
                logind: "3".into(),
                socket: "sway-ipc.1000.900.sock".into(),
                ..id("one")
            }),
            age: Duration::from_secs(5000),
            ..login()
        };
        assert_eq!(
            decide(&next, Some(&note("one", true)), None),
            may_ask(false)
        );
        assert_eq!(decide(&next, Some(&note("one", true)), Some(true)), START);
        // What Posture started at the login before is still marked as up.
        let up = Seen {
            running: true,
            ..next.clone()
        };
        let opened = Note {
            opened: true,
            ..note("one", false)
        };
        assert_eq!(
            decide(&up, Some(&opened), Some(true)),
            Decision::Start { again: true }
        );
        // Somebody else did.
        assert_eq!(decide(&up, Some(&note("one", false)), Some(true)), NOTHING);
        let late = Seen {
            socket_age: LOGIN,
            ..up
        };
        assert_eq!(decide(&late, Some(&opened), Some(true)), NOTHING);
    }

    /// Poise is replaced, or somebody logs in on a second screen as well.
    #[test]
    fn another_socket_or_another_logind_session_alone_is_no_login() {
        for (logind, socket) in [
            ("1", "sway-ipc.1000.900.sock"),
            ("3", "sway-ipc.1000.700.sock"),
            ("", "sway-ipc.1000.900.sock"),
            ("3", ""),
        ] {
            let now = Seen {
                login: Some(Login {
                    logind: logind.into(),
                    socket: socket.into(),
                    ..id("one")
                }),
                ..login()
            };
            assert_eq!(decide(&now, Some(&note("one", false)), Some(true)), NOTHING);
        }
    }

    /// The first version that knows about these apps arrives as an update.
    #[test]
    fn an_update_in_a_running_session_opens_nothing() {
        let later = Seen {
            age: LOGIN,
            ..login()
        };
        assert_eq!(decide(&later, None, Some(true)), NOTHING);
        assert_eq!(decide(&later, None, None), may_ask(false));
    }

    #[test]
    fn a_session_that_starts_them_itself_is_left_alone() {
        for (running, wanted) in [(true, false), (false, true), (true, true)] {
            let theirs = Seen {
                running,
                wanted,
                ..login()
            };
            for answer in [None, Some(true), Some(false)] {
                assert_eq!(decide(&theirs, None, answer), NOTHING);
            }
        }
    }

    #[test]
    fn the_page_knows_who_starts_them() {
        let opened = Note {
            opened: true,
            ..note("one", false)
        };
        let up = Seen {
            running: true,
            ..login()
        };
        assert_eq!(starts(&login(), None), Starts::Posture);
        // Up, because Posture started it.
        assert_eq!(starts(&up, Some(&opened)), Starts::Posture);
        assert_eq!(starts(&up, Some(&note("one", false))), Starts::Session);
        assert_eq!(starts(&up, None), Starts::Session);
        let wanted = Seen {
            wanted: true,
            unit: false,
            ..login()
        };
        assert_eq!(starts(&wanted, Some(&opened)), Starts::Session);
        let no_unit = Seen {
            unit: false,
            ..login()
        };
        assert_eq!(starts(&no_unit, None), Starts::Nobody);
    }

    #[test]
    fn without_the_unit_or_a_session_there_is_nothing_to_do() {
        let no_unit = Seen {
            unit: false,
            ..login()
        };
        let no_session = Seen {
            login: None,
            ..login()
        };
        for answer in [None, Some(true)] {
            assert_eq!(decide(&no_unit, None, answer), NOTHING);
            assert_eq!(decide(&no_session, None, answer), NOTHING);
        }
    }

    #[test]
    fn what_systemd_says_is_understood() {
        let p = |text: &str| systemd::Properties::from(text);
        let now = Duration::from_secs(100);
        let session =
            p("ActiveState=active\nInvocationID=ab12\nActiveEnterTimestampMonotonic=97000000\n");
        let at_login = seen(
            &p("LoadState=loaded\n"),
            &session,
            &p("ActiveState=inactive\nJob=\n"),
            now,
        );
        assert_eq!(
            at_login,
            Seen {
                unit: true,
                login: Some(Login {
                    session: "ab12".into(),
                    ..Login::default()
                }),
                age: Duration::from_secs(3),
                socket_age: Duration::MAX,
                running: false,
                wanted: false,
            }
        );
        for target in [
            "ActiveState=active\nJob=\n",
            "ActiveState=activating\n",
            "ActiveState=inactive\nJob=412\n",
            "ActiveState=inactive\nWantedBy=posture-autostart.target sway-session.target\n",
            "ActiveState=inactive\nWantedBy=\nBoundBy=wayland-session-xdg-autostart@sway.target\n",
        ] {
            let seen = seen(&p("LoadState=loaded\n"), &session, &p(target), now);
            assert!(seen.running || seen.wanted);
        }
        for target in [
            "ActiveState=inactive\nJob=0\n",
            "ActiveState=inactive\n",
            "ActiveState=inactive\nWantedBy=posture-autostart.target\nBoundBy=\n",
        ] {
            let seen = seen(&p("LoadState=loaded\n"), &session, &p(target), now);
            assert!(!seen.running && !seen.wanted);
        }
        for unit in ["LoadState=not-found\n", "LoadState=masked\n"] {
            assert!(!seen(&p(unit), &session, &p(""), now).unit);
        }
        let down = p("ActiveState=inactive\nInvocationID=\nActiveEnterTimestampMonotonic=0\n");
        assert_eq!(seen(&p(""), &down, &p(""), now).login, None);
    }

    #[test]
    fn the_note_survives_as_written() {
        let dir =
            std::env::temp_dir().join(format!("posture-autostart-note-{}", std::process::id()));
        let path = dir.join("posture/autostart.json");
        assert_eq!(read_note(&path), None);
        write_note(&path, &note("one", true)).unwrap();
        assert_eq!(read_note(&path), Some(note("one", true)));
        std::fs::write(&path, "{").unwrap();
        assert_eq!(read_note(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
