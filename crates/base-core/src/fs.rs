//! File writes other processes may read while they happen.

use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

/// Write `contents` to `path` whole: into a file next to it, then renamed
/// over it, so a reader (another process, or this one after a crash
/// mid-write) sees the old file or the new one and never half of either.
/// The parent directory is created when missing. On failure the temporary
/// file is removed, so a failed write leaves nothing behind.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    replace(path, contents.as_ref(), 0o666)
}

/// [`write_atomic`] for what only this user may read: the file is 0600 from
/// the moment it exists. The directory must be there
/// ([`create_private_dir`]).
pub fn write_atomic_private(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    replace(path, contents.as_ref(), 0o600)
}

/// `dir` with mode 0700, also when it was there with another mode.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// `mode` is what the umask is taken from, as for any new file.
fn replace(path: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    let tmp = temp_path(path);
    // One left by a process with this pid that died mid-write would keep
    // its own mode.
    let _ = std::fs::remove_file(&tmp);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)
        .and_then(|mut f| f.write_all(contents))
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

// ── Files that are not Posture's ────────────────────────────────────────

/// What may be done with a file that the user, another program or Home
/// Manager writes too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hold {
    /// It may be changed. The path is the file itself, behind any links, so
    /// the links stay; it need not be there yet.
    Free(PathBuf),
    /// It is in the Nix store: Home Manager made it, and makes it again.
    Store,
    /// It cannot be written, or is a link to nothing.
    Closed,
}

/// How the file at `path` is held.
pub fn hold(path: &Path) -> Hold {
    hold_in(path, Path::new("/nix/store"))
}

/// [`hold`] with the store at `store`: for the tests.
pub fn hold_in(path: &Path, store: &Path) -> Hold {
    let real = match std::fs::symlink_metadata(path) {
        Ok(_) => match path.canonicalize() {
            Ok(real) if real.starts_with(store) => return Hold::Store,
            Ok(real) if real.is_file() && may_write(&real) => real,
            Ok(_) => return Hold::Closed,
            // A link to nothing. Home Manager's, once its generation is gone.
            Err(_) if std::fs::read_link(path).is_ok_and(|to| to.starts_with(store)) => {
                return Hold::Store;
            }
            Err(_) => return Hold::Closed,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(_) => return Hold::Closed,
    };
    // The write is a new file beside it. The folder may have to be made.
    let Some(folder) = real.ancestors().skip(1).find(|d| d.exists()) else {
        return Hold::Closed;
    };
    match folder.canonicalize() {
        Ok(folder) if folder.starts_with(store) => Hold::Store,
        Ok(folder) if folder.is_dir() && may_write(&folder) => Hold::Free(real),
        _ => Hold::Closed,
    }
}

fn may_write(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        // SAFETY: a string that ends in a zero, and the call only reads it.
        .is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

/// Put `contents` in the place of `old` in the file `real` ([`Hold::Free`]),
/// or make it when `old` is `None`. Whole, by a rename, with the mode it had.
/// An error, and nothing is changed, when the file no longer says `old`:
/// somebody else wrote it in the meantime.
pub fn replace_theirs(real: &Path, old: Option<&[u8]>, contents: &[u8]) -> io::Result<()> {
    if let Some(dir) = real.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = temp_path(real);
    let _ = std::fs::remove_file(&tmp);
    let write = || -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o666)
            .open(&tmp)?;
        if old.is_some() {
            file.set_permissions(std::fs::metadata(real)?.permissions())?;
        }
        file.write_all(contents)?;
        file.sync_all()?;
        still(real, old)?;
        match old {
            Some(_) => std::fs::rename(&tmp, real),
            // A link fails on a name that is taken, a rename does not.
            None => std::fs::hard_link(&tmp, real).and_then(|()| std::fs::remove_file(&tmp)),
        }
    };
    let written = write();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Remove the file `real` if it still says `old`.
pub fn remove_theirs(real: &Path, old: &[u8]) -> io::Result<()> {
    still(real, Some(old))?;
    std::fs::remove_file(real)
}

fn still(real: &Path, old: Option<&[u8]>) -> io::Result<()> {
    let now = match std::fs::read(real) {
        Ok(now) => Some(now),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if now.as_deref() == old {
        return Ok(());
    }
    Err(io::Error::other("the file was changed in the meantime"))
}

/// `<path>.<pid>.tmp`: the whole name kept, so two files that differ only in
/// their extension never share a temporary, and neither do two processes that
/// write the same file.
fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("posture-base-fs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_write_creates_the_directory_and_replaces_the_file() {
        let dir = scratch("replace");
        let path = dir.join("a/b/settings.json");
        write_atomic(&path, "one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        // Nothing left beside it.
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_private_write_is_the_users_alone() {
        let dir = scratch("private");
        std::fs::create_dir_all(&dir).unwrap();
        create_private_dir(&dir).unwrap();
        let path = dir.join("log.txt");
        // An older, readable file does not lend its mode.
        std::fs::write(&path, "old").unwrap();
        write_atomic_private(&path, "new").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&path)), (0o700, 0o600));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_rename_leaves_no_temporary() {
        let dir = scratch("fail");
        // A directory where the file should go: the rename fails.
        let path = dir.join("taken");
        std::fs::create_dir_all(path.join("inside")).unwrap();
        assert!(write_atomic(&path, "x").is_err());
        assert!(!temp_path(&path).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_in_the_store_is_nobodys_to_write() {
        use std::os::unix::fs::symlink;
        let dir = scratch("hold");
        let (store, home) = (dir.join("store"), dir.join("home"));
        std::fs::create_dir_all(store.join("x-files")).unwrap();
        std::fs::create_dir_all(home.join("dots")).unwrap();
        let store = store.canonicalize().unwrap();
        let home = home.canonicalize().unwrap();
        let held = |path: &Path| hold_in(path, &store);

        // Not there, also with a folder that is not there yet.
        for name in ["new.list", "a/b/new.list"] {
            assert_eq!(held(&home.join(name)), Hold::Free(home.join(name)));
        }
        std::fs::write(home.join("own.list"), "").unwrap();
        assert_eq!(
            held(&home.join("own.list")),
            Hold::Free(home.join("own.list"))
        );

        std::fs::write(store.join("x-files/list"), "theirs").unwrap();
        // As Home Manager does it: a link to a link.
        symlink(store.join("x-files/list"), store.join("x-files/hop")).unwrap();
        symlink(store.join("x-files/hop"), home.join("managed.list")).unwrap();
        assert_eq!(held(&home.join("managed.list")), Hold::Store);
        symlink(store.join("gone"), home.join("old.list")).unwrap();
        assert_eq!(held(&home.join("old.list")), Hold::Store);
        symlink(store.join("x-files"), home.join("folder")).unwrap();
        assert_eq!(held(&home.join("folder/new.list")), Hold::Store);

        // A link to the user's own dotfiles: the file behind it.
        std::fs::write(home.join("dots/list"), "").unwrap();
        symlink("dots/list", home.join("dotted.list")).unwrap();
        assert_eq!(
            held(&home.join("dotted.list")),
            Hold::Free(home.join("dots/list"))
        );
        symlink("nothing", home.join("dangling.list")).unwrap();
        assert_eq!(held(&home.join("dangling.list")), Hold::Closed);
        assert_eq!(held(&home.join("dots")), Hold::Closed, "a folder");
        std::fs::set_permissions(
            home.join("own.list"),
            std::fs::Permissions::from_mode(0o444),
        )
        .unwrap();
        // The super-user may write all the same.
        // SAFETY: no arguments, and it cannot fail.
        if unsafe { libc::getuid() } != 0 {
            assert_eq!(held(&home.join("own.list")), Hold::Closed);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_is_not_ours_is_replaced_only_as_it_was_read() {
        let dir = scratch("theirs");
        let path = dir.join("sub/list");
        let read = || std::fs::read_to_string(&path).unwrap();
        replace_theirs(&path, None, b"one").unwrap();
        assert_eq!(read(), "one");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        replace_theirs(&path, Some(b"one"), b"two").unwrap();
        assert_eq!(read(), "two");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        // Somebody wrote it in between, or made it.
        for old in [Some(&b"one"[..]), None] {
            assert!(replace_theirs(&path, old, b"three").is_err());
        }
        assert!(remove_theirs(&path, b"one").is_err());
        assert_eq!(read(), "two");
        let left = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(left, 1, "a temporary file stayed");
        remove_theirs(&path, b"two").unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_temporary_keeps_the_whole_name() {
        assert_eq!(
            temp_path(Path::new("/r/theme-wayland-1.json")),
            PathBuf::from(format!(
                "/r/theme-wayland-1.json.{}.tmp",
                std::process::id()
            ))
        );
    }
}
