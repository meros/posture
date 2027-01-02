//! What the old versions of a NixOS system take up. Reading it asks Nix about
//! every path of every version, which takes seconds, so only on request.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Deletes the old versions of the system. Posture only copies it.
pub const DELETE: &str = "sudo nix-collect-garbage --delete-old";

const PROFILES: &str = "/nix/var/nix/profiles";

/// The bytes that only old versions of the system need. Blocking, seconds.
pub fn size() -> Result<u64, String> {
    let profiles = Path::new(PROFILES);
    let names: Vec<String> = std::fs::read_dir(profiles)
        .map_err(|e| format!("{PROFILES}: {e}"))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let now = std::fs::read_link(profiles.join("system"))
        .map_err(|e| format!("{PROFILES}/system: {e}"))?;
    let old: Vec<PathBuf> = old(&names, &now.to_string_lossy())
        .map(|name| profiles.join(name))
        .collect();
    if old.is_empty() {
        return Ok(0);
    }
    // What is running stays, whatever its version.
    let kept: Vec<PathBuf> = ["/run/current-system", "/run/booted-system"]
        .map(PathBuf::from)
        .into_iter()
        .filter(|p| p.exists())
        .chain([profiles.join("system")])
        .collect();
    let needs = |roots: &[PathBuf]| ask("--requisites", roots.iter().map(|p| p.as_os_str()));
    let (old, kept) = (needs(&old)?, needs(&kept)?);
    let mut bytes = 0;
    // A command line has a limit.
    for paths in only_in(&old, &kept).chunks(2000) {
        bytes += sum(&ask("--size", paths.iter().map(std::ffi::OsStr::new))?)?;
    }
    Ok(bytes)
}

fn ask<'a>(what: &str, paths: impl Iterator<Item = &'a std::ffi::OsStr>) -> Result<String, String> {
    let out = Command::new("nix-store")
        .args(["--query", what])
        .args(paths)
        .output()
        .map_err(|e| format!("nix-store: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "nix-store {what}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The versions among `names` other than `now`: `system-41-link`.
fn old<'a>(names: &'a [String], now: &'a str) -> impl Iterator<Item = &'a String> {
    names.iter().filter(move |name| {
        let number = name
            .strip_prefix("system-")
            .and_then(|n| n.strip_suffix("-link"));
        *name != now && number.is_some_and(|n| n.parse::<u64>().is_ok())
    })
}

fn only_in<'a>(old: &'a str, kept: &str) -> Vec<&'a str> {
    let kept: HashSet<&str> = kept.lines().collect();
    let mut seen = HashSet::new();
    old.lines()
        .filter(|p| !p.is_empty() && !kept.contains(p) && seen.insert(*p))
        .collect()
}

fn sum(sizes: &str) -> Result<u64, String> {
    sizes
        .lines()
        .map(|l| l.trim().parse::<u64>().map_err(|e| format!("{l:?}: {e}")))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_version_but_the_one_in_use_is_old() {
        let names = [
            "system",
            "system-9-link",
            "system-10-link",
            "system-11-link",
            "default-3-link",
            "system-profiles",
            "per-user",
        ]
        .map(String::from);
        let old: Vec<&String> = old(&names, "system-10-link").collect();
        assert_eq!(old, ["system-9-link", "system-11-link"]);
    }

    #[test]
    fn a_path_counts_once_and_not_when_it_is_still_needed() {
        assert_eq!(
            only_in("/nix/a\n/nix/b\n/nix/c\n/nix/b\n", "/nix/a\n/nix/d\n"),
            ["/nix/b", "/nix/c"]
        );
        assert_eq!(sum("10\n20\n"), Ok(30));
        assert_eq!(sum(""), Ok(0));
        assert!(sum("10\nmany\n").is_err());
    }
}
