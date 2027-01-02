//! The Storage group: the warning before a disk is full, what takes the
//! space, and on NixOS what the old versions of the system take. Nothing here
//! deletes anything.

use gtk4::prelude::*;

use posture_base_core::process::on_path;
use posture_base_core::spawn::spawn_work;
use posture_host::Host;
use posture_launcher::{has_terminal, launch_app, launch_in_terminal};
use posture_model::store::{self, Storage};
use posture_settings_kit::form;
use posture_system::apps;
use posture_system::disk::{left, old_systems};
use posture_ui::ui::{self, Tone};

const WARN: form::Toggle<Storage> = form::Toggle {
    label: "Warn when it is nearly full",
    hint: "A notification when a disk of the system or your home folder has less than 5 % left, or 20 GiB on a large one. Again under 1 GiB.",
    line: None,
    get: |s| s.warn,
    set: |s, on| s.warn = on,
};

pub(super) fn group(host: Host) -> gtk4::Box {
    let group = form::section_box("Storage", "");
    let (row, switch) = WARN.row(&store::current().storage());
    group.append(&row);
    switch.connect_active_notify(|s| {
        let on = s.is_active();
        if store::current().storage().warn != on {
            store::edit::<Storage>(|s| (WARN.set)(s, on));
        }
    });
    store::watch_section(
        &switch,
        |s| s.storage(),
        |switch, s| switch.set_active(s.warn),
    );
    look_inside(&group);
    if host.nixos {
        old_versions(&group);
    }
    group
}

/// A program that shows what takes the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Viewer {
    App(&'static str),
    Terminal,
}

const APPS: [&str; 2] = ["org.gnome.baobab.desktop", "org.kde.filelight.desktop"];
const NCDU: &str = "ncdu";

fn choose(installed: impl Fn(&str) -> bool, in_terminal: impl FnOnce() -> bool) -> Option<Viewer> {
    (APPS.into_iter().find(|id| installed(id)).map(Viewer::App))
        .or_else(|| in_terminal().then_some(Viewer::Terminal))
}

/// Blocking: it reads the installed apps.
fn viewer() -> Option<Viewer> {
    if made_up().is_some() {
        return Some(Viewer::App(APPS[0]));
    }
    let apps = apps::refresh();
    choose(
        |id| apps.all().iter().any(|a| a.id == id),
        || on_path(NCDU) && has_terminal(),
    )
}

impl Viewer {
    /// Blocking.
    fn open(self) -> Result<(), String> {
        match self {
            Viewer::App(id) => launch_app(id),
            // Of this disk alone.
            Viewer::Terminal => launch_in_terminal(NCDU, &["-x", "/"]),
        }
    }
}

/// The button is there when a program for it is.
fn look_inside(group: &gtk4::Box) {
    let button = form::action_button("Look inside…", "Open the program that shows it.");
    button.set_visible(false);
    let row = form::kind_row("What takes the space", &button);
    let line = form::subtitle_later(&row);
    group.append(&row);
    {
        let (row, line) = (row.clone(), line.clone());
        button.connect_clicked(move |_| {
            let (row, line) = (row.clone(), line.clone());
            spawn_work(
                || {
                    viewer()
                        .ok_or_else(|| "it is no longer installed".to_string())?
                        .open()
                },
                move |opened| {
                    let failed = opened.err().map(|e| format!("It did not open: {e}"));
                    form::set_subtitle(&row, &line, failed.as_deref());
                },
            );
        });
    }
    // Each time the page is shown: one may have been installed since.
    row.connect_map(move |row| {
        let (row, line, button) = (row.clone(), line.clone(), button.clone());
        spawn_work(viewer, move |viewer| {
            button.set_visible(viewer.is_some());
            let how = viewer
                .is_none()
                .then_some("Disk Usage Analyzer, Filelight or ncdu shows it, when installed.");
            form::set_subtitle(&row, &line, how);
        });
    });
}

fn old_versions(group: &gtk4::Box) {
    let button = form::action_button("Work it out", "Ask Nix. It can take a minute.");
    group.append(&form::kind_row("Old versions of the system", &button));
    let said = form::note("", Tone::Muted);
    said.set_visible(false);
    group.append(&said);

    let command = ui::text(old_systems::DELETE, ui::Text::Caption, Tone::Fg);
    ui::set_mono(&command, true);
    command.set_selectable(true);
    command.set_wrap(true);
    command.set_xalign(0.0);
    command.set_hexpand(true);
    let delete = form::row();
    delete.append(&command);
    delete.append(&posture_widgets::nixos::copy_line_button(
        "Copy",
        old_systems::DELETE,
    ));
    delete.set_visible(false);
    group.append(&delete);

    let work_out = move |button: &gtk4::Button| {
        button.set_sensitive(false);
        said.set_text("Nix is adding it up…");
        said.set_visible(true);
        let (button, said, delete) = (button.clone(), said.clone(), delete.clone());
        spawn_work(
            || made_up().map_or_else(old_systems::size, |_| Ok(41 << 30)),
            move |size| {
                button.set_sensitive(true);
                delete.set_visible(size.as_ref().is_ok_and(|bytes| *bytes > 0));
                let says = says(&size);
                said.set_text(&says);
                ui::a11y::say(&said, &says);
            },
        );
    };
    // `old`: a picture of the answer.
    if made_up().as_deref() == Some("old") {
        work_out(&button);
    }
    button.connect_clicked(work_out);
}

fn says(size: &Result<u64, String>) -> String {
    match size {
        Ok(0) => "No old version of the system takes any space.".into(),
        Ok(bytes) => format!(
            "Old versions of the system take {}. This command deletes them, and you can no longer go back to one.",
            left(*bytes)
        ),
        Err(e) => format!("Nix did not say: {e}"),
    }
}

fn made_up() -> Option<String> {
    posture_base_core::demo::var("POSTURE_SYSTEM_FIXTURE")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_program_that_is_installed_looks_inside() {
        let with = |ids: &[&str], ncdu| choose(|id| ids.contains(&id), || ncdu);
        assert_eq!(with(&APPS, true), Some(Viewer::App(APPS[0])));
        assert_eq!(with(&APPS[1..], true), Some(Viewer::App(APPS[1])));
        assert_eq!(with(&[], true), Some(Viewer::Terminal));
        assert_eq!(with(&[], false), None);
    }

    #[test]
    fn old_versions_are_a_size_or_nothing_or_a_reason() {
        assert!(says(&Ok(41 << 30)).starts_with("Old versions of the system take 41 GiB."));
        assert!(says(&Ok(0)).starts_with("No old version"));
        assert_eq!(says(&Err("no nix".into())), "Nix did not say: no nix");
    }

    #[test]
    fn the_switch_moves_its_field() {
        let moved = form::fields_moved(&[WARN], |s| serde_json::to_value(s).unwrap());
        assert_eq!(moved, ["warn"]);
    }
}
