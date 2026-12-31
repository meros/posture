//! On made-up homes. Nothing here reads or writes the home of whoever runs it.

use std::os::unix::fs::{PermissionsExt as _, symlink};

use super::*;

struct Home {
    dir: PathBuf,
    here: Here,
}

/// The apps that are installed: an id, its name and what it can open.
const APPS: &[(&str, &str, &str)] = &[
    (
        "fox.desktop",
        "Fox",
        "text/html;x-scheme-handler/http;x-scheme-handler/https;",
    ),
    (
        "owl.desktop",
        "Owl",
        "text/html;x-scheme-handler/http;x-scheme-handler/https;application/pdf;image/png;",
    ),
    (
        "view.desktop",
        "Viewer",
        "image/png;image/jpeg;image/gif;image/webp;",
    ),
    (
        "paint.desktop",
        "Paint",
        "image/png;image/jpeg;image/x-paint;",
    ),
    ("files.desktop", "Files", "inode/directory;"),
];

impl Home {
    fn new(name: &str) -> Home {
        let dir =
            std::env::temp_dir().join(format!("posture-defaults-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in [
            "config",
            "xdg",
            "share/applications",
            "bin",
            "state",
            "store",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let dir = dir.canonicalize().unwrap();
        let session = Session {
            dirs: vec![dir.join("share/applications")],
            desktops: vec!["sway".into(), "wlroots".into()],
            locales: Vec::new(),
            path: vec![dir.join("bin")],
        };
        let mut home = Home {
            here: Here {
                places: Places {
                    config: dir.join("config"),
                    system: vec![dir.join("xdg")],
                    apps: session.dirs,
                    desktops: session.desktops,
                },
                apps: Vec::new(),
                path: session.path,
                record: dir.join("state/default-apps.json"),
                store: dir.join("store"),
            },
            dir,
        };
        for (id, name, types) in APPS {
            home.install(id, name, &format!("MimeType={types}\n"));
        }
        home
    }

    fn program(&self, name: &str) {
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn install(&mut self, id: &str, name: &str, more: &str) {
        let program = id.trim_end_matches(".desktop");
        self.program(program);
        self.put(
            &format!("share/applications/{id}"),
            &format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec={} %U\n{more}",
                self.dir.join("bin").join(program).display()
            ),
        );
        self.here.apps = super::super::entries::scan(&Session {
            dirs: self.here.places.apps.clone(),
            desktops: self.here.places.desktops.clone(),
            locales: Vec::new(),
            path: self.here.path.clone(),
        });
    }

    fn put(&self, at: &str, text: &str) {
        std::fs::write(self.dir.join(at), text).unwrap();
    }

    fn list(&self) -> String {
        std::fs::read_to_string(self.dir.join("config/mimeapps.list")).unwrap()
    }

    fn row(&self, kind: Kind) -> Row {
        let rows = self.here.read().rows;
        rows.into_iter().find(|r| r.kind == kind).unwrap()
    }

    fn now(&self, kind: Kind) -> Option<String> {
        let row = self.row(kind);
        Some(row.apps[row.now?].name.clone())
    }

    fn choose(&self, kind: Kind, id: &str) {
        self.here.choose(kind, id).unwrap();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const THEIRS: &str = "# by hand\n\
    [Added Associations]\n\
    image/png=paint.desktop;view.desktop;\n\
    \n\
    [Default Applications]\n\
    x-scheme-handler/https=fox.desktop\n\
    # what the old editor was for\n\
    application/x-old=gone.desktop\n\
    text/html=gone.desktop;fox.desktop;\n\
    \n\
    [X-Mine]\n\
    note=keep me\n";

#[test]
fn a_chosen_browser_opens_links_and_every_other_line_stays() {
    let home = Home::new("choose");
    home.put("config/mimeapps.list", THEIRS);
    assert_eq!(home.now(Kind::Web).as_deref(), Some("Fox"));
    home.choose(Kind::Web, "owl.desktop");
    assert_eq!(home.now(Kind::Web).as_deref(), Some("Owl"));
    assert_eq!(home.row(Kind::Web).partly, None);
    let expected = THEIRS
        .replace("https=fox.desktop\n", "https=owl.desktop;fox.desktop\n")
        .replace(
            "text/html=gone.desktop;fox.desktop;\n",
            "text/html=owl.desktop;gone.desktop;fox.desktop;\n\
         x-scheme-handler/http=owl.desktop\n",
        );
    assert_eq!(home.list(), expected);
    // Nothing is left beside the list.
    let files = std::fs::read_dir(home.dir.join("config")).unwrap().count();
    assert_eq!(files, 1);
}

#[test]
fn a_reset_takes_back_what_was_chosen_and_an_undo_brings_it_again() {
    let home = Home::new("reset");
    home.put("config/mimeapps.list", THEIRS);
    assert!(!home.here.read().chosen);
    home.choose(Kind::Web, "owl.desktop");
    home.choose(Kind::Pictures, "paint.desktop");
    home.choose(Kind::Pictures, "view.desktop");
    home.choose(Kind::Web, "fox.desktop");
    home.choose(Kind::Web, "owl.desktop");
    // A choice does not pile up on the one before.
    assert!(home.list().contains("https=owl.desktop;fox.desktop\n"));
    assert!(home.here.read().chosen);
    let chosen = home.list();
    let undo = home.here.reset().unwrap();
    assert_eq!(home.list(), THEIRS);
    assert!(!home.here.read().chosen);
    home.here.undo(&undo).unwrap();
    assert_eq!(home.list(), chosen);
    assert!(home.here.read().chosen);
    home.here.reset().unwrap();
    assert_eq!(home.list(), THEIRS);
}

#[test]
fn a_list_that_was_not_there_goes_again() {
    let home = Home::new("new");
    home.choose(Kind::Folders, "files.desktop");
    assert_eq!(
        home.list(),
        "[Default Applications]\ninode/directory=files.desktop\n"
    );
    home.here.reset().unwrap();
    assert!(!home.dir.join("config/mimeapps.list").exists());
}

#[test]
fn what_others_write_in_the_meantime_survives_a_reset() {
    let home = Home::new("shared");
    home.put("config/mimeapps.list", THEIRS);
    home.choose(Kind::Web, "owl.desktop");
    home.choose(Kind::Folders, "files.desktop");
    let edited = home
        .list()
        // One of ours, changed by an app that made itself the default.
        .replace("https=owl.desktop;fox.desktop", "https=new.desktop")
        .replace("note=keep me\n", "note=keep me\nmore=too\n");
    home.put("config/mimeapps.list", &edited);
    let undo = home.here.reset().unwrap();
    assert_eq!(
        home.list(),
        THEIRS
            .replace("https=fox.desktop", "https=new.desktop")
            .replace("note=keep me\n", "note=keep me\nmore=too\n")
    );
    // An undo does not run over what came after the reset.
    home.put("config/mimeapps.list", "# all new\n");
    assert!(home.here.undo(&undo).is_err());
    assert_eq!(home.list(), "# all new\n");
}

#[test]
fn a_link_into_the_store_is_never_replaced() {
    let home = Home::new("store");
    home.put("store/list", THEIRS);
    let link = home.dir.join("config/mimeapps.list");
    symlink(home.dir.join("store/list"), &link).unwrap();
    let row = home.row(Kind::Web);
    assert_eq!(row.lock, Some(Lock::Store));
    assert_eq!(home.now(Kind::Web).as_deref(), Some("Fox"));
    assert!(home.here.choose(Kind::Web, "owl.desktop").is_err());
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        home.dir.join("store/list")
    );
    assert_eq!(home.list(), THEIRS);

    // Chosen here first, and Home Manager's after that.
    std::fs::remove_file(&link).unwrap();
    home.choose(Kind::Web, "owl.desktop");
    std::fs::remove_file(&link).unwrap();
    symlink(home.dir.join("store/list"), &link).unwrap();
    assert!(!home.here.read().chosen);
    assert!(home.here.reset().is_err());
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        home.dir.join("store/list")
    );
    assert_eq!(home.list(), THEIRS);
}

#[test]
fn a_link_to_the_users_own_files_stays_a_link() {
    let home = Home::new("dotfiles");
    std::fs::create_dir(home.dir.join("dots")).unwrap();
    home.put("dots/mimeapps.list", THEIRS);
    let link = home.dir.join("config/mimeapps.list");
    symlink("../dots/mimeapps.list", &link).unwrap();
    home.choose(Kind::Web, "owl.desktop");
    assert!(link.is_symlink());
    let text = std::fs::read_to_string(home.dir.join("dots/mimeapps.list")).unwrap();
    assert!(text.contains("https=owl.desktop;fox.desktop"));
    home.here.reset().unwrap();
    assert_eq!(home.list(), THEIRS);
}

#[test]
fn nothing_is_changed_that_could_not_be_put_back() {
    let home = Home::new("no-note");
    home.put("config/mimeapps.list", THEIRS);
    // A folder in the note's place.
    std::fs::create_dir_all(home.dir.join("state/default-apps.json/x")).unwrap();
    assert!(home.here.choose(Kind::Web, "owl.desktop").is_err());
    assert_eq!(home.list(), THEIRS);
}

#[test]
fn a_list_that_programs_cannot_read_is_left_alone() {
    let home = Home::new("broken");
    let broken = format!("{THEIRS}this is no entry\n");
    home.put("config/mimeapps.list", &broken);
    let list = home.dir.join("config/mimeapps.list");
    assert_eq!(home.row(Kind::Web).lock, Some(Lock::Broken(list)));
    assert!(home.here.choose(Kind::Web, "owl.desktop").is_err());
    assert_eq!(home.list(), broken);
}

#[test]
fn a_list_for_one_desktop_wins_and_the_row_says_so() {
    let home = Home::new("sway");
    home.put("config/mimeapps.list", THEIRS);
    let own = home.dir.join("config/sway-mimeapps.list");
    // One that names an app that is not there decides nothing.
    std::fs::write(
        &own,
        "[Default Applications]\n\
         x-scheme-handler/https=gone.desktop\n",
    )
    .unwrap();
    assert_eq!(home.row(Kind::Web).lock, None);
    std::fs::write(
        &own,
        "[Default Applications]\n\
         x-scheme-handler/https=owl.desktop\n",
    )
    .unwrap();
    assert_eq!(home.now(Kind::Web).as_deref(), Some("Owl"));
    assert_eq!(home.row(Kind::Web).lock, Some(Lock::Wins(own)));
    // Pages are not decided there.
    assert_eq!(home.row(Kind::Web).partly.as_deref(), Some("Fox"));
    assert_eq!(home.row(Kind::Folders).lock, None);
}

#[test]
fn a_family_is_set_for_what_the_app_can_open() {
    let home = Home::new("family");
    home.put(
        "xdg/mimeapps.list",
        "[Default Applications]\nimage/png=view.desktop\nimage/gif=view.desktop\n",
    );
    home.choose(Kind::Pictures, "paint.desktop");
    assert_eq!(
        home.list(),
        "[Default Applications]\nimage/png=paint.desktop\n\
         image/jpeg=paint.desktop\nimage/x-paint=paint.desktop\n"
    );
    assert_eq!(home.now(Kind::Pictures).as_deref(), Some("Paint"));
    assert_eq!(home.row(Kind::Pictures).partly.as_deref(), Some("Viewer"));
}

#[test]
fn the_apps_that_can_open_it_are_offered() {
    let mut home = Home::new("offered");
    let names = |home: &Home, kind| -> Vec<String> {
        home.row(kind).apps.into_iter().map(|a| a.name).collect()
    };
    assert_eq!(names(&home, Kind::Web), ["Fox", "Owl"]);
    assert_eq!(names(&home, Kind::Email), [""; 0]);
    // Nothing says so, so nothing is chosen.
    assert_eq!(home.now(Kind::Web), None);
    home.install("a.desktop", "Post", "MimeType=x-scheme-handler/mailto;\n");
    home.install("b.desktop", "Post", "MimeType=x-scheme-handler/mailto;\n");
    home.install(
        "c.desktop",
        "Hidden",
        "MimeType=x-scheme-handler/mailto;\nNoDisplay=true\n",
    );
    assert_eq!(names(&home, Kind::Email), ["Post (a)", "Post (b)"]);
    // A hidden one is shown when it is the one.
    home.put(
        "config/mimeapps.list",
        "[Default Applications]\n\
         x-scheme-handler/mailto=c.desktop\n",
    );
    assert_eq!(home.now(Kind::Email).as_deref(), Some("Hidden"));
    // Its program is gone.
    std::fs::remove_file(home.dir.join("bin/c")).unwrap();
    assert_eq!(home.now(Kind::Email), None);
    assert_eq!(names(&home, Kind::Email).len(), 2);
}

#[test]
fn a_terminal_can_be_chosen_only_where_something_reads_it() {
    let mut home = Home::new("terminal");
    for (id, name) in [("foo.desktop", "Foo"), ("bar.desktop", "Bar")] {
        home.install(id, name, "Categories=System;TerminalEmulator;\n");
    }
    assert!(
        !home
            .here
            .read()
            .rows
            .iter()
            .any(|r| r.kind == Kind::Terminal)
    );
    home.program("xdg-terminal-exec");
    assert_eq!(home.now(Kind::Terminal), None);
    // The system's own list.
    std::fs::create_dir_all(home.dir.join("share/xdg-terminal-exec")).unwrap();
    home.put(
        "share/xdg-terminal-exec/xdg-terminals.list",
        "gone.desktop\nbar.desktop\n",
    );
    assert_eq!(home.now(Kind::Terminal).as_deref(), Some("Bar"));
    let theirs = "# mine\n-gone.desktop\nbar.desktop:new-window\n";
    home.put("config/xdg-terminals.list", theirs);
    home.choose(Kind::Terminal, "foo.desktop");
    let list = || std::fs::read_to_string(home.dir.join("config/xdg-terminals.list")).unwrap();
    assert_eq!(list(), theirs.replace("bar", "foo.desktop\nbar"));
    assert_eq!(home.now(Kind::Terminal).as_deref(), Some("Foo"));
    // Back to theirs: ours goes, and there is nothing left to reset.
    home.choose(Kind::Terminal, "bar.desktop");
    assert_eq!(list(), theirs);
    assert!(!home.here.read().chosen);
    home.choose(Kind::Terminal, "foo.desktop");
    let undo = home.here.reset().unwrap();
    assert_eq!(list(), theirs);
    home.here.undo(&undo).unwrap();
    assert_eq!(home.now(Kind::Terminal).as_deref(), Some("Foo"));
    home.put("config/sway-xdg-terminals.list", "bar.desktop\n");
    assert!(matches!(home.row(Kind::Terminal).lock, Some(Lock::Wins(_))));
}

#[test]
fn a_reset_that_can_do_half_still_has_a_way_back() {
    let mut home = Home::new("half");
    home.install("foo.desktop", "Foo", "Categories=TerminalEmulator;\n");
    home.program("xdg-terminal-exec");
    home.put("config/mimeapps.list", THEIRS);
    home.choose(Kind::Web, "owl.desktop");
    home.choose(Kind::Terminal, "foo.desktop");
    let chosen = home.list();
    let terminals = home.dir.join("config/xdg-terminals.list");
    std::fs::rename(&terminals, home.dir.join("store/managed")).unwrap();
    symlink(home.dir.join("store/managed"), &terminals).unwrap();
    let undo = home.here.reset().unwrap();
    assert!(undo.left.as_ref().unwrap().contains("Home Manager"));
    assert_eq!(home.list(), THEIRS);
    home.here.undo(&undo).unwrap();
    assert_eq!(home.list(), chosen);
}

#[test]
fn copied_as_nix_the_whole_list_goes_along() {
    let mut home = Home::new("nix");
    home.install("foo.desktop", "Foo", "Categories=TerminalEmulator;\n");
    home.program("xdg-terminal-exec");
    home.put("config/mimeapps.list", THEIRS);
    home.put("config/xdg-terminals.list", "foo.desktop\n");
    home.put(
        "xdg/mimeapps.list",
        "[Default Applications]\ninode/directory=files.desktop\n",
    );
    let nix = home.here.read().nix;
    for part in [
        "xdg.mimeApps = {",
        "enable = true;",
        "\"x-scheme-handler/https\" = \"fox.desktop\";",
        "\"application/x-old\" = \"gone.desktop\";",
        "\"text/html\" = [ \"gone.desktop\" \"fox.desktop\" ];",
        "\"inode/directory\" = \"files.desktop\";",
        "\"image/png\" = [ \"paint.desktop\" \"view.desktop\" ];",
        "xdg.terminal-exec = {",
        "default = [ \"foo.desktop\" ];",
    ] {
        assert!(nix.contains(part), "{part} in\n{nix}");
    }
}

#[test]
fn nothing_to_open_it_with_is_said() {
    let home = Home::new("say");
    let state = home.here.read();
    let why = open::can_open(&state, Kind::Folders).unwrap_err();
    assert_eq!(
        why,
        "Not opened: no app is chosen for folders (Settings, Apps)"
    );
    home.choose(Kind::Folders, "files.desktop");
    assert!(open::can_open(&home.here.read(), Kind::Folders).is_ok());
}

/// GIO opens links for most apps and for the desktop portal. Where its tool
/// is installed, it has to say the same as [`opens`].
#[test]
fn gio_agrees() {
    let home = Home::new("gio");
    let ask = |mime: &str| -> Option<Option<String>> {
        let out = std::process::Command::new("gio")
            .args(["mime", mime])
            .env("HOME", &home.dir)
            .env("XDG_CONFIG_HOME", home.dir.join("config"))
            .env("XDG_CONFIG_DIRS", home.dir.join("xdg"))
            .env("XDG_DATA_HOME", home.dir.join("nothing"))
            .env("XDG_DATA_DIRS", home.dir.join("share"))
            .env("XDG_CURRENT_DESKTOP", "sway:wlroots")
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let first = text.lines().next().unwrap_or_default();
        // NixOS's GIO also looks in the computer's own profiles, whatever it
        // is told. What it finds there is none of this home's.
        let ours = |id: &&str| APPS.iter().any(|(app, ..)| app == id);
        Some(
            first
                .strip_prefix("Default application for")
                .and_then(|rest| rest.rsplit(' ').next())
                .filter(ours)
                .map(str::to_string),
        )
    };
    if ask("text/html").is_none() {
        eprintln!("no gio here");
        return;
    }
    let check = |step: &str| {
        for kind in [Kind::Web, Kind::Folders, Kind::Pictures, Kind::Pdf] {
            let row = home.row(kind);
            let ours = row.now.map(|at| row.apps[at].id.clone());
            assert_eq!(ask(kind.types()[0]).unwrap(), ours, "{step}: {kind:?}");
        }
    };
    check("empty");
    home.put(
        "share/applications/mimeinfo.cache",
        "[MIME Cache]\nimage/png=owl.desktop;view.desktop;\napplication/pdf=owl.desktop;\n",
    );
    check("a cache");
    home.put("config/mimeapps.list", THEIRS);
    check("a list");
    home.choose(Kind::Web, "owl.desktop");
    home.choose(Kind::Pictures, "paint.desktop");
    home.choose(Kind::Folders, "files.desktop");
    assert_eq!(home.now(Kind::Web).as_deref(), Some("Owl"));
    check("chosen");
    home.put(
        "config/sway-mimeapps.list",
        "[Default Applications]\n\
         x-scheme-handler/https=gone.desktop;fox.desktop\n",
    );
    check("sway's own");
    home.put(
        "config/mimeapps.list",
        "[Removed Associations]\napplication/pdf=owl.desktop;\n",
    );
    check("removed");
}
