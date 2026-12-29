//! What the player may open: the libraries, the graphics card and its one file. A video file is
//! not to be trusted, and a fault in a decoder must not reach the person's other files.
//!
//! This is Landlock, which a process puts on itself: it needs no rights and no helper, and works
//! the same whoever starts the player. Its unit keeps it off the network and holds its memory
//! (`posture_system::wallpaper`). A kernel without Landlock plays the video all the same.

use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
/// Every right of the first version: read, write, make, remove.
const FIRST: u64 = (1 << 13) - 1;
/// Move between folders, and make shorter.
const REFER: u64 = 1 << 13;
const TRUNCATE: u64 = 1 << 14;

#[repr(C)]
struct Ruleset {
    handled_fs: u64,
}

#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: i32,
}

/// Libraries, drivers and what they read about the computer. No home, and nothing of the session.
const READ: [&str; 8] = [
    "/nix/store",
    "/usr",
    "/lib",
    "/lib64",
    "/etc",
    "/run/opengl-driver",
    "/sys",
    "/proc/self",
];

const CARD: [&str; 3] = ["/dev/dri", "/dev/null", "/dev/urandom"];

/// From here on this process can open `file`, the graphics card and libraries. Files that are
/// open stay so. Before any thread is started: a thread keeps the rights it was born with.
pub fn only(file: &Path) -> std::io::Result<()> {
    // SAFETY: with no attributes and this flag the kernel only answers its version.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<Ruleset>(),
            0usize,
            1u32,
        )
    };
    let handled = match version {
        ..=0 => return Err(std::io::Error::last_os_error()),
        1 => FIRST,
        2 => FIRST | REFER,
        _ => FIRST | REFER | TRUNCATE,
    };
    let ruleset = Ruleset {
        handled_fs: handled,
    };
    // SAFETY: the size is the structure's own.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const ruleset,
            size_of::<Ruleset>(),
            0u32,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the kernel just made it for us.
    let rules = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    allow(&rules, file, READ_FILE)?;
    for path in READ {
        allow_if_there(&rules, path, EXECUTE | READ_FILE | READ_DIR)?;
    }
    for path in CARD {
        allow_if_there(&rules, path, READ_FILE | WRITE_FILE | READ_DIR)?;
    }
    // SAFETY: both take numbers and a descriptor that is open.
    let done = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) == 0
    };
    if done {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn allow_if_there(rules: &OwnedFd, path: &str, rights: u64) -> std::io::Result<()> {
    match allow(rules, Path::new(path), rights) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn allow(rules: &OwnedFd, path: &Path, rights: u64) -> std::io::Result<()> {
    let at = File::options()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
        .open(path)?;
    // A right about folders is an error on anything else.
    let rights = if at.metadata()?.is_dir() {
        rights
    } else {
        rights & !READ_DIR
    };
    let rule = Beneath {
        allowed: rights,
        parent: at.as_raw_fd(),
    };
    // SAFETY: rule type 1 is `Beneath`, which the kernel copies.
    let added = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            rules.as_raw_fd(),
            1u32,
            &raw const rule,
            0u32,
        )
    };
    if added == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a thread of its own: only that thread is held.
    #[test]
    fn it_reads_its_file_and_no_other() {
        let dir = std::env::temp_dir().join(format!("pstr-video-sandbox-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mine, other) = (dir.join("mine"), dir.join("other"));
        std::fs::write(&mine, b"a").unwrap();
        std::fs::write(&other, b"b").unwrap();
        let held = {
            let (mine, other, dir) = (mine.clone(), other.clone(), dir.clone());
            std::thread::spawn(move || {
                only(&mine).map(|()| {
                    (
                        std::fs::read(&mine).is_ok(),
                        std::fs::read(&other).is_ok(),
                        std::fs::write(&mine, b"c").is_ok(),
                        std::fs::write(dir.join("new"), b"d").is_ok(),
                    )
                })
            })
            .join()
            .unwrap()
        };
        std::fs::remove_dir_all(&dir).unwrap();
        match held {
            Ok(held) => assert_eq!(held, (true, false, false, false)),
            // A build machine may have a kernel without it.
            Err(e) => eprintln!("no Landlock here: {e}"),
        }
    }
}
