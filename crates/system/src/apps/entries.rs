//! Reading the desktop entries of the installed applications.
//!
//! Not GIO's list: that one is kept until a file watch says it is old, and a
//! profile that is replaced as a whole does not.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// One desktop entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// Its file's id: `org.gnome.clocks.desktop`.
    pub id: String,
    pub file: PathBuf,
    /// Whether menus show it. One that they do not can still have windows.
    pub shown: bool,
    /// `StartupWMClass`: what its windows are called.
    pub class: String,
    pub name: String,
    pub generic: String,
    pub comment: String,
    pub keywords: Vec<String>,
    /// A name in the icon theme, or a file.
    pub icon: String,
    pub exec: Vec<String>,
    pub dir: String,
    pub terminal: bool,
    /// `MimeType`: what it says it can open.
    pub types: Vec<String>,
    /// It is a terminal, by its category.
    pub is_terminal: bool,
}

/// What of the session decides which entries show, and in which language.
pub struct Session {
    /// The `applications` directories, the most important first.
    pub dirs: Vec<PathBuf>,
    /// `XDG_CURRENT_DESKTOP`'s names.
    pub desktops: Vec<String>,
    /// The locale's suffixes, the most exact first: `sv_SE`, `sv`.
    pub locales: Vec<String>,
    pub path: Vec<PathBuf>,
}

impl Session {
    pub fn current() -> Session {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let home = var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| posture_base_core::paths::home().map(|h| h.join(".local/share")));
        // The tests' and the soak's session has the apps it is given, not
        // the ones of the computer it runs on.
        let given = std::env::var_os("POSTURE_APP_DIRS")
            .map(|d| std::env::split_paths(&d).collect::<Vec<_>>());
        let system = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let dirs = given.unwrap_or_else(|| {
            home.into_iter()
                .chain(std::env::split_paths(&system))
                .map(|d| d.join("applications"))
                .collect()
        });
        let path = std::env::var_os("PATH").unwrap_or_default();
        Session {
            path: program_dirs(std::env::split_paths(&path), &dirs),
            dirs,
            desktops: var("XDG_CURRENT_DESKTOP")
                .map(|d| d.split(':').map(str::to_string).collect())
                .unwrap_or_default(),
            locales: var("LC_ALL")
                .or_else(|| var("LC_MESSAGES"))
                .or_else(|| var("LANG"))
                .map(|l| locale_suffixes(&l))
                .unwrap_or_default(),
        }
    }
}

/// Where an installed program may be: `path`, then the `bin` beside each
/// `share/applications` in `apps`. The compositor starts the apps, and a
/// service's PATH can be shorter than its: without the user's own profile
/// here, `TryExec` hid the apps installed there.
fn program_dirs(path: impl Iterator<Item = PathBuf>, apps: &[PathBuf]) -> Vec<PathBuf> {
    let beside = apps
        .iter()
        .filter_map(|d| Some(d.parent()?.parent()?.join("bin")));
    path.chain(beside).collect()
}

/// `sv_SE.UTF-8@euro` as the suffixes a desktop entry may use, in the
/// specification's order.
fn locale_suffixes(locale: &str) -> Vec<String> {
    let (rest, modifier) = locale.split_once('@').unwrap_or((locale, ""));
    let base = rest.split('.').next().unwrap_or(rest);
    if base.is_empty() || base == "C" || base == "POSIX" {
        return Vec::new();
    }
    let lang = base.split('_').next().unwrap_or(base);
    let mut out = Vec::new();
    for b in [base, lang] {
        if !modifier.is_empty() {
            out.push(format!("{b}@{modifier}"));
        }
        out.push(b.to_string());
    }
    out.dedup();
    out
}

/// Whether `name`, a file or a word in `path`, can be run.
pub fn is_program(path: &[PathBuf], name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        runs(Path::new(name))
    } else {
        path.iter().any(|d| runs(&d.join(name)))
    }
}

/// Every application, by name. Blocking: a file per app.
pub fn scan(session: &Session) -> Vec<Entry> {
    // An id in an earlier directory hides the same id in a later one, also
    // when the earlier entry is itself hidden: that is how a user removes
    // an app the system has.
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in &session.dirs {
        let mut files = Vec::new();
        entries_under(dir, "", 0, &mut files);
        for (id, file) in files {
            if seen.contains(&id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            apps.extend(parse(&text, &id, &file, session));
            seen.insert(id);
        }
    }
    apps.sort_by_cached_key(|a| (a.name.to_lowercase(), a.id.clone()));
    apps
}

/// The desktop files under `dir` and their ids: the path below
/// `applications`, its slashes as dashes.
fn entries_under(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<(String, PathBuf)>) {
    // Deeper than any real tree; a link back up ends here.
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if name.ends_with(".desktop") {
            out.push((format!("{prefix}{name}"), path));
        } else if path.is_dir() {
            entries_under(&path, &format!("{prefix}{name}-"), depth + 1, out);
        }
    }
}

/// One desktop entry, or `None` for one that is not an application of this
/// computer.
fn parse(text: &str, id: &str, file: &Path, session: &Session) -> Option<Entry> {
    let fields: Vec<(&str, &str)> = text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let get = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let plain = |key: &str| get(key).map(unescape).unwrap_or_default();
    let local = |key: &str| {
        session
            .locales
            .iter()
            .find_map(|l| get(&format!("{key}[{l}]")))
            .or_else(|| get(key))
            .unwrap_or_default()
    };
    let on = |key: &str| get(key) == Some("true");
    let list = |v: &str| -> Vec<String> {
        v.split(';')
            .map(|s| unescape(s.trim()))
            .filter(|s| !s.is_empty())
            .collect()
    };
    let here = |key: &str| get(key).map(|v| list(v).iter().any(|d| session.desktops.contains(d)));

    if get("Type") != Some("Application") || on("Hidden") {
        return None;
    }
    let try_exec = plain("TryExec");
    if !try_exec.is_empty() && !is_program(&session.path, &try_exec) {
        return None;
    }
    let name = unescape(local("Name"));
    let icon = plain("Icon");
    let exec = exec_words(&plain("Exec"), &name, &icon, file);
    if name.is_empty() {
        return None;
    }
    let shown = !on("NoDisplay")
        && here("OnlyShowIn") != Some(false)
        && here("NotShowIn") != Some(true)
        && !exec.is_empty();
    let mut keywords = list(local("Keywords"));
    // Its untranslated name finds it too.
    let original = plain("Name");
    if original != name {
        keywords.push(original);
    }
    Some(Entry {
        id: id.to_string(),
        file: file.to_path_buf(),
        shown,
        class: plain("StartupWMClass"),
        name,
        generic: unescape(local("GenericName")),
        comment: unescape(local("Comment")),
        keywords,
        icon,
        exec,
        dir: plain("Path"),
        terminal: on("Terminal"),
        types: get("MimeType").map(list).unwrap_or_default(),
        is_terminal: get("Categories")
            .is_some_and(|c| list(c).iter().any(|c| c == "TerminalEmulator")),
    })
}

/// A desktop entry string's escapes: `\s \n \t \r \\`. Any other backslash
/// stays, for `Exec`'s own quoting.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

/// An `Exec` line as the words to run, its field codes filled in. There is
/// no file or address to pass, so those codes go.
fn exec_words(exec: &str, name: &str, icon: &str, file: &Path) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = exec.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            return words;
        }
        let mut word = String::new();
        // `""` is an empty argument; a lone `%U` is none at all.
        let mut quoted = false;
        let mut in_quotes = false;
        while let Some(c) = chars.next_if(|c| in_quotes || !c.is_whitespace()) {
            match c {
                '"' => {
                    quoted = true;
                    in_quotes = !in_quotes;
                }
                '\\' if in_quotes => word.extend(chars.next()),
                '%' => match chars.next() {
                    Some('%') => word.push('%'),
                    Some('c') => word.push_str(name),
                    Some('k') => word.push_str(&file.to_string_lossy()),
                    Some('i') if !icon.is_empty() => {
                        words.push("--icon".into());
                        word.push_str(icon);
                    }
                    _ => {}
                },
                c => word.push(c),
            }
        }
        if quoted || !word.is_empty() {
            words.push(word);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            dirs: Vec::new(),
            desktops: vec!["sway".into()],
            locales: locale_suffixes("sv_SE.UTF-8"),
            path: Vec::new(),
        }
    }

    fn read(body: &str) -> Option<Entry> {
        let text = format!("# a comment\n[Desktop Entry]\nType=Application\n{body}");
        parse(&text, "x.desktop", Path::new("/a/x.desktop"), &session())
    }

    #[test]
    fn an_entry_reads_its_own_group_in_the_sessions_language() {
        let a = read(
            "Name=Files\nName[sv]=Filer\nGenericName=File Manager\nIcon=files\n\
             Keywords=folder;disk;\nExec=files --new-window %U\n\
             MimeType=inode/directory;\nCategories=System;TerminalEmulator;\n\
             [Desktop Action new]\nName=New Window\nExec=other\n",
        )
        .unwrap();
        assert_eq!(a.name, "Filer");
        assert_eq!(a.exec, ["files", "--new-window"]);
        assert_eq!(a.keywords, ["folder", "disk", "Files"]);
        assert_eq!(a.types, ["inode/directory"]);
        assert!(a.is_terminal);
        assert_eq!(
            (a.id.as_str(), a.generic.as_str()),
            ("x.desktop", "File Manager")
        );
    }

    #[test]
    fn what_menus_do_not_show_is_known_and_what_is_not_there_is_not() {
        let shown = |body: &str| read(&format!("Name=A\n{body}")).map(|a| a.shown);
        assert_eq!(shown("Exec=a\n"), Some(true));
        assert_eq!(shown("Exec=a\nOnlyShowIn=GNOME;sway;\n"), Some(true));
        for hides in ["NoDisplay=true", "OnlyShowIn=GNOME;KDE;", "NotShowIn=sway;"] {
            assert_eq!(shown(&format!("Exec=a\n{hides}\n")), Some(false), "{hides}");
        }
        assert_eq!(shown(""), Some(false), "nothing to run");
        for gone in ["Hidden=true", "TryExec=/nonexistent/a"] {
            assert_eq!(shown(&format!("Exec=a\n{gone}\n")), None, "{gone}");
        }
    }

    #[test]
    fn exec_follows_the_specifications_quoting() {
        let words = |s: &str| exec_words(&unescape(s), "My App", "ico", Path::new("/a/x.desktop"));
        assert_eq!(words("app %U"), ["app"]);
        assert_eq!(
            words(r#""/opt/My App/run" --x=%u"#),
            ["/opt/My App/run", "--x="]
        );
        assert_eq!(
            words("app %i -t %c 100%%"),
            ["app", "--icon", "ico", "-t", "My App", "100%"]
        );
        // `\\$` in the file is `\$` in the string, which is `$` in quotes.
        assert_eq!(words(r#"sh -c "echo \\$HOME""#), ["sh", "-c", "echo $HOME"]);
        assert_eq!(words(r#"app """#), ["app", ""]);
        assert_eq!(words("app %k"), ["app", "/a/x.desktop"]);
    }

    #[test]
    fn a_user_entry_hides_the_systems() {
        let root = std::env::temp_dir().join(format!("posture-apps-{}", std::process::id()));
        let (user, system) = (root.join("user"), root.join("system"));
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(system.join("kde")).unwrap();
        let write = |p: PathBuf, body: &str| {
            std::fs::write(p, format!("[Desktop Entry]\nType=Application\n{body}")).unwrap();
        };
        write(user.join("a.desktop"), "Name=Mine\nExec=a\n");
        write(user.join("b.desktop"), "Name=B\nExec=b\nHidden=true\n");
        write(system.join("a.desktop"), "Name=Theirs\nExec=a\n");
        write(system.join("b.desktop"), "Name=B\nExec=b\n");
        write(system.join("kde/c.desktop"), "Name=C\nExec=c\n");
        let apps = scan(&Session {
            dirs: vec![user, system, root.join("missing")],
            ..session()
        });
        std::fs::remove_dir_all(&root).unwrap();
        let got: Vec<_> = apps
            .iter()
            .map(|a| (a.id.as_str(), a.name.as_str()))
            .collect();
        assert_eq!(got, [("kde-c.desktop", "C"), ("a.desktop", "Mine")]);
    }

    #[test]
    fn an_app_whose_program_is_only_in_its_own_profile_shows() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("posture-profile-{}", std::process::id()));
        let (apps, bin) = (root.join("share/applications"), root.join("bin"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["music", "gone"] {
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nTryExec={name}\nExec={name} %U\n"
            );
            std::fs::write(apps.join(format!("{name}.desktop")), entry).unwrap();
        }
        std::fs::write(bin.join("music"), "").unwrap();
        std::fs::set_permissions(bin.join("music"), PermissionsExt::from_mode(0o755)).unwrap();
        let dirs = vec![apps];
        let found = scan(&Session {
            path: program_dirs(std::iter::empty(), &dirs),
            dirs,
            ..session()
        });
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<_> = found.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["music"]);
    }

    #[test]
    fn locales_go_from_exact_to_general() {
        assert_eq!(locale_suffixes("sv_SE.UTF-8"), ["sv_SE", "sv"]);
        assert_eq!(
            locale_suffixes("sr_RS@latin"),
            ["sr_RS@latin", "sr_RS", "sr@latin", "sr"]
        );
        assert_eq!(locale_suffixes("sv"), ["sv"]);
        assert!(locale_suffixes("C.UTF-8").is_empty());
    }
}
