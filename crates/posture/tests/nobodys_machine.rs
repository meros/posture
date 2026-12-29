//! Posture runs on computers its author has never seen, so no crate names the
//! tools of one of them. What a computer has of its own is a module
//! (docs/MODULES.md): described there, not built in here.

use std::path::Path;

/// The update tool, the agent daemon and the backup program that were once
/// built in.
/// The scripts of one sway config, which used to be named in comments.
const NAMES: [&str; 12] = [
    "nx",
    "fyr",
    "fyrd",
    "restic",
    "t3code",
    "nixos-config",
    "laptop-companion",
    "workspace-config",
    "jump-to-task",
    "settask",
    "chrome-profile-launcher",
    "task-switch",
];

/// Files that read settings from the time when they were.
const ALLOWED: [&str; 2] = [
    "crates/model/src/schema.rs",
    "crates/model/src/schema/tests.rs",
];

/// The first of [`NAMES`] that stands in `line` as a word: `_` ends a word, so
/// `nx_update` counts.
fn named(line: &str) -> Option<&'static str> {
    let line = line.to_lowercase();
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    NAMES.into_iter().find(|name| {
        line.match_indices(name).any(|(at, _)| {
            edge(line[..at].chars().next_back()) && edge(line[at + name.len()..].chars().next())
        })
    })
}

fn scan(dir: &Path, root: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan(&path, root, found);
            continue;
        }
        let name = path.strip_prefix(root).unwrap().display().to_string();
        if ALLOWED.contains(&name.as_str()) || name.ends_with("tests/nobodys_machine.rs") {
            continue;
        }
        // A picture or a font is no text.
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            if let Some(word) = named(line) {
                found.push(format!("{name}:{}: {word}", i + 1));
            }
        }
    }
}

#[test]
fn no_crate_names_the_tools_of_one_computer() {
    // Read when it runs: the build may have been saved in another folder.
    let here = std::env::var_os("CARGO_MANIFEST_DIR").expect("run through cargo");
    let root = Path::new(&here).join("../..");
    let mut found = Vec::new();
    scan(&root.join("crates"), &root, &mut found);
    assert!(
        found.is_empty(),
        "describe it as a module instead (docs/MODULES.md):\n{}",
        found.join("\n")
    );
}

#[test]
fn a_name_is_found_as_a_word() {
    assert_eq!(named("pub nx_update: bool"), Some("nx"));
    assert_eq!(named("start Fyr.service"), Some("fyr"));
    assert_eq!(named("the lynx and its fyrs"), None);
}
