//! On made-up homes. Nothing here reads or writes the home of whoever runs it.

use std::os::unix::fs::{PermissionsExt as _, symlink};

use super::*;
use crate::apps::entries::scan;

struct Home {
    dir: PathBuf,
    here: Here,
}

/// A file as an app writes it, with things a careless edit would lose.
fn theirs(program: &Path) -> String {
    format!(
        "# written by Chat\n[Desktop Entry]\nType=Application\nName=Chat\n\
         Exec=\"{}\" --tray\n\
         X-Note = keep me \n\n[Desktop Action new]\nName=New\nHidden=false\n",
        program.display()
    )
}

impl Home {
    fn new(name: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("posture-login-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["system", "share/applications", "bin", "state", "store"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let dir = dir.canonicalize().unwrap();
        let program = dir.join("bin/app");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut home = Home {
            here: Here {
                places: Places {
                    // Not there yet, as in a new account.
                    own: dir.join("config/autostart"),
                    system: vec![dir.join("system")],
                    desktops: vec!["sway".into(), "wlroots".into()],
                },
                apps: Vec::new(),
                path: vec![dir.join("bin")],
                record: dir.join("state/login-apps.json"),
                store: dir.join("store"),
            },
            dir,
        };
        home.install("notes.desktop", "Notes", "");
        home.install("music.desktop", "Music", "");
        home
    }

    fn program(&self) -> PathBuf {
        self.dir.join("bin/app")
    }

    fn entry(&self, name: &str, more: &str) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={} %U\n{more}",
            self.program().display()
        )
    }

    fn install(&mut self, id: &str, name: &str, more: &str) {
        let text = self.entry(name, more);
        self.put(&format!("share/applications/{id}"), &text);
        self.here.apps = scan(&Session {
            dirs: vec![self.dir.join("share/applications")],
            desktops: self.here.places.desktops.clone(),
            locales: Vec::new(),
            path: self.here.path.clone(),
        });
    }

    fn put(&self, at: &str, text: &str) {
        let path = self.dir.join(at);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn own(&self, file: &str) -> Option<String> {
        std::fs::read_to_string(self.here.path(file)).ok()
    }

    /// Name, who added it, whether it is on.
    fn rows(&self) -> Vec<(String, Who, bool)> {
        let rows = self.here.state().rows.into_iter();
        rows.map(|r| (r.name, r.who, r.on)).collect()
    }

    fn row(&self, name: &str) -> Row {
        let rows = self.here.state().rows;
        rows.into_iter().find(|r| r.name == name).unwrap()
    }

    fn more(&self) -> Vec<String> {
        let more = self.here.state().more.into_iter();
        more.map(|a| a.name).collect()
    }

    /// What systemd would start.
    fn starts(&self) -> Vec<String> {
        let entries = crate::autostart::entries_in(&self.here.places).into_iter();
        entries.map(|e| e.name).collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn no_entries_and_the_apps_to_add() {
    let mut home = Home::new("empty");
    home.install("top.desktop", "Top", "Terminal=true\n");
    let state = home.here.state();
    assert_eq!(state.rows, []);
    assert_eq!(state.fixed, None);
    // Not one that needs a terminal.
    assert_eq!(home.more(), ["Music", "Notes"]);
}

#[test]
fn an_app_added_here_starts_once_and_can_be_removed() {
    let home = Home::new("add");
    home.here.add("notes.desktop").unwrap();
    let app = home.dir.join("share/applications/notes.desktop");
    assert_eq!(home.own("notes.desktop"), std::fs::read_to_string(app).ok());
    assert_eq!(home.rows(), [("Notes".into(), Who::You, true)]);
    assert_eq!(home.starts(), ["Notes"]);
    assert_eq!(home.more(), ["Music"]);
    assert!(home.here.add("notes.desktop").is_err());
    assert_eq!(home.starts(), ["Notes"]);

    // Off and on: still the one that was added here.
    home.here.set("notes.desktop", false).unwrap();
    assert_eq!(home.rows(), [("Notes".into(), Who::You, false)]);
    assert_eq!(home.starts(), [""; 0]);
    let off = home.own("notes.desktop");
    let removed = home.here.remove("notes.desktop").unwrap();
    assert_eq!(home.own("notes.desktop"), None);
    assert_eq!(home.rows(), []);
    home.here.undo_remove(&removed).unwrap();
    assert_eq!(home.own("notes.desktop"), off);
    assert!(home.row("Notes").added);
    home.here.set("notes.desktop", true).unwrap();
    assert_eq!(home.starts(), ["Notes"]);
    // An undo does not run over what is there.
    assert!(home.here.undo_remove(&removed).is_err());
}

#[test]
fn an_apps_own_file_keeps_every_line() {
    let home = Home::new("app");
    let text = theirs(&home.program());
    home.put("config/autostart/chat.desktop", &text);
    assert_eq!(home.rows(), [("Chat".into(), Who::App, true)]);
    assert!(!home.row("Chat").added);
    home.here.set("chat.desktop", false).unwrap();
    assert_eq!(home.rows(), [("Chat".into(), Who::App, false)]);
    assert_eq!(home.starts(), [""; 0]);
    assert_eq!(
        home.own("chat.desktop").unwrap(),
        text.replace("[Desktop Entry]\n", "[Desktop Entry]\nHidden=true\n")
    );
    home.here.set("chat.desktop", true).unwrap();
    assert_eq!(home.own("chat.desktop").unwrap(), text);
    assert_eq!(home.starts(), ["Chat"]);
    // It is not from here, so it is not removed from here.
    assert!(home.here.remove("chat.desktop").is_err());
    assert_eq!(home.own("chat.desktop").unwrap(), text);
}

#[test]
fn one_that_was_hidden_before_is_turned_on() {
    let home = Home::new("hidden");
    let text = home.entry("Chat", "X-Note=keep\nHidden = yes\n");
    home.put("config/autostart/chat.desktop", &text);
    assert_eq!(home.rows(), [("Chat".into(), Who::App, false)]);
    home.here.set("chat.desktop", true).unwrap();
    let on = home.own("chat.desktop").unwrap();
    assert_eq!(on, text.replace("Hidden = yes", "Hidden=false"));
    home.here.set("chat.desktop", false).unwrap();
    assert_eq!(home.own("chat.desktop").unwrap(), text);
}

#[test]
fn one_of_the_system_is_turned_off_by_a_file_of_the_same_name() {
    let home = Home::new("system");
    let text = home.entry("Applet", "");
    home.put("system/applet.desktop", &text);
    assert_eq!(home.rows(), [("Applet".into(), Who::System, true)]);
    home.here.set("applet.desktop", false).unwrap();
    assert_eq!(home.own("applet.desktop").unwrap(), MASK);
    assert_eq!(home.rows(), [("Applet".into(), Who::System, false)]);
    assert_eq!(home.starts(), [""; 0]);
    home.here.set("applet.desktop", true).unwrap();
    assert_eq!(home.own("applet.desktop"), None);
    assert_eq!(home.starts(), ["Applet"]);
    let system = home.dir.join("system/applet.desktop");
    assert_eq!(std::fs::read_to_string(system).unwrap(), text);
}

/// By hand, as INSTALL.md says.
#[test]
fn a_file_somebody_wrote_to_turn_one_off_comes_back() {
    let home = Home::new("mask");
    home.put("system/applet.desktop", &home.entry("Applet", ""));
    let mask = "# too loud\n[Desktop Entry]\nHidden=true\n";
    home.put("config/autostart/applet.desktop", mask);
    assert_eq!(home.rows(), [("Applet".into(), Who::System, false)]);
    home.here.set("applet.desktop", true).unwrap();
    assert_eq!(home.starts(), ["Applet"]);
    home.here.set("applet.desktop", false).unwrap();
    assert_eq!(home.own("applet.desktop").unwrap(), mask);
}

/// As GNOME's settings and other tools add one.
#[test]
fn a_copy_of_the_apps_file_was_added_by_you() {
    let home = Home::new("copy");
    home.put("config/autostart/notes.desktop", &home.entry("Notes", ""));
    assert_eq!(home.rows(), [("Notes".into(), Who::You, true)]);
    home.here.set("notes.desktop", false).unwrap();
    assert_eq!(home.rows(), [("Notes".into(), Who::You, false)]);
    // Not added here, so nobody can say that it may go.
    assert!(!home.row("Notes").added);
}

#[test]
fn what_an_app_wrote_since_is_not_run_over() {
    let home = Home::new("since");
    let text = theirs(&home.program());
    home.put("config/autostart/chat.desktop", &text);
    home.here.set("chat.desktop", false).unwrap();
    // The app turns itself on again, with another line.
    let again = format!("{text}X-New=1\n");
    home.put("config/autostart/chat.desktop", &again);
    home.here.set("chat.desktop", false).unwrap();
    assert!(home.own("chat.desktop").unwrap().contains("X-New=1"));
    home.here.set("chat.desktop", true).unwrap();
    assert_eq!(home.own("chat.desktop").unwrap(), again);

    // One added here, which its app then wrote, is the app's.
    home.here.add("notes.desktop").unwrap();
    let written = home.entry("Notes", "X-By=Notes\n");
    home.put("config/autostart/notes.desktop", &written);
    let row = home.row("Notes");
    assert_eq!((row.who, row.added), (Who::App, false));
    assert!(home.here.remove("notes.desktop").is_err());
    assert_eq!(home.own("notes.desktop").unwrap(), written);
}

#[test]
fn a_file_that_does_not_open_here_is_not_run_over() {
    let home = Home::new("other");
    for text in [
        home.entry("Notes", "OnlyShowIn=GNOME;\n"),
        "[Desktop Entry]\nType=Application\nName=Notes\nExec=/nonexistent/notes\n".into(),
        "not an entry".into(),
    ] {
        home.put("config/autostart/notes.desktop", &text);
        // Another desktop's, or without its program: not listed.
        assert_eq!(home.rows(), []);
        assert!(home.here.add("notes.desktop").is_err());
        assert!(home.here.set("notes.desktop", true).is_err());
        assert_eq!(home.own("notes.desktop").unwrap(), text);
    }
}

#[test]
fn a_folder_of_home_manager_is_read_only() {
    let home = Home::new("readonly");
    home.put("store/files/chat.desktop", &theirs(&home.program()));
    std::fs::create_dir_all(home.dir.join("config")).unwrap();
    symlink(home.dir.join("store/files"), &home.here.places.own).unwrap();
    let state = home.here.state();
    assert_eq!(state.fixed, Some(Fixed::Store));
    assert_eq!(state.rows[0].fixed, Some(Fixed::Store));
    assert_eq!(state.rows[0].who, Who::You);
    assert!(home.here.set("chat.desktop", false).is_err());
    assert!(home.here.add("notes.desktop").is_err());
    assert_eq!(home.own("chat.desktop").unwrap(), theirs(&home.program()));
    assert!(home.here.places.own.is_symlink());
}

#[test]
fn one_file_of_home_manager_does_not_hold_the_others() {
    let home = Home::new("onelink");
    home.put("store/chat.desktop", &theirs(&home.program()));
    std::fs::create_dir_all(&home.here.places.own).unwrap();
    let link = home.here.path("chat.desktop");
    symlink(home.dir.join("store/chat.desktop"), &link).unwrap();
    assert_eq!(home.here.state().fixed, None);
    assert_eq!(home.row("Chat").fixed, Some(Fixed::Store));
    assert!(home.here.set("chat.desktop", false).is_err());
    assert!(link.is_symlink());
    home.here.add("notes.desktop").unwrap();
    assert_eq!(home.starts(), ["Chat", "Notes"]);
}

/// `Hidden=true` through such a link would take the app out of every menu.
#[test]
fn a_link_to_the_app_itself_is_not_written_through() {
    let home = Home::new("applink");
    std::fs::create_dir_all(&home.here.places.own).unwrap();
    let app = home.dir.join("share/applications/notes.desktop");
    let text = std::fs::read_to_string(&app).unwrap();
    symlink(&app, home.here.path("notes.desktop")).unwrap();
    let row = home.row("Notes");
    assert_eq!((row.who, row.fixed), (Who::You, Some(Fixed::Link)));
    assert!(home.here.set("notes.desktop", false).is_err());
    assert_eq!(std::fs::read_to_string(app).unwrap(), text);
}

#[test]
fn nothing_is_changed_that_could_not_be_put_back() {
    let mut home = Home::new("norecord");
    let text = theirs(&home.program());
    home.put("config/autostart/chat.desktop", &text);
    home.put("blocked", "");
    home.here.record = home.dir.join("blocked/login-apps.json");
    assert!(home.here.set("chat.desktop", false).is_err());
    assert!(home.here.add("notes.desktop").is_err());
    assert_eq!(home.own("chat.desktop").unwrap(), text);
    assert_eq!(home.own("notes.desktop"), None);
}

/// On NixOS an app's file names its program by a path that changes with it.
#[test]
fn a_copy_follows_its_app() {
    let mut home = Home::new("follow");
    home.here.add("notes.desktop").unwrap();
    home.here.add("music.desktop").unwrap();
    home.here.set("music.desktop", false).unwrap();
    let off = home.own("music.desktop");
    home.install("notes.desktop", "Notes", "X-Version=2\n");
    home.install("music.desktop", "Music", "X-Version=2\n");
    home.here.refresh();
    assert!(
        home.own("notes.desktop")
            .unwrap()
            .ends_with("X-Version=2\n")
    );
    assert!(home.row("Notes").added);
    assert_eq!(home.own("music.desktop"), off);
    // One that somebody changed is theirs.
    let changed = home.entry("Notes", "X-Mine=1\n");
    home.put("config/autostart/notes.desktop", &changed);
    home.install("notes.desktop", "Notes", "X-Version=3\n");
    home.here.refresh();
    assert_eq!(home.own("notes.desktop").unwrap(), changed);
}

#[test]
fn only_the_line_of_hidden_changes() {
    let crlf = "[Desktop Entry]\r\nName=A\r\n";
    assert_eq!(
        with_hidden(crlf, true),
        "[Desktop Entry]\r\nHidden=true\r\nName=A\r\n"
    );
    let commented = "[Desktop Entry]\n#Hidden=false\nHidden=false\nName=A";
    assert_eq!(
        with_hidden(commented, true),
        "[Desktop Entry]\n#Hidden=false\nHidden=true\nName=A"
    );
}
