//! What is in a folder. Everything here may block for as long as a dead
//! network mount likes, so it runs on a worker and never holds a lock while
//! it reads.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// A folder that takes longer than this to read is listed as far as it got.
const READ_LIMIT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Folder,
    File,
    /// A link: what it leads to takes a look of its own, which may block.
    Link,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub entries: Vec<(Vec<u8>, FileKind)>,
    /// There is more than was read.
    pub partial: bool,
}

/// Read `dir`, until `stop` says that nobody waits for it.
pub fn read(dir: &Path, stop: &dyn Fn() -> bool) -> io::Result<Listing> {
    let started = Instant::now();
    let mut listing = Listing::default();
    for (n, entry) in std::fs::read_dir(dir)?.enumerate() {
        if n % 256 == 0 && (stop() || started.elapsed() > READ_LIMIT) {
            listing.partial = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        let kind = match entry.file_type() {
            Ok(t) if t.is_dir() => FileKind::Folder,
            Ok(t) if t.is_symlink() => FileKind::Link,
            _ => FileKind::File,
        };
        listing.entries.push((entry.file_name().into_vec(), kind));
    }
    Ok(listing)
}

pub fn path_of(dir: &Path, name: &[u8]) -> PathBuf {
    dir.join(OsString::from_vec(name.to_vec()))
}

/// What a link leads to; a broken one is a file.
pub fn follow(path: &Path) -> FileKind {
    if path.is_dir() {
        FileKind::Folder
    } else {
        FileKind::File
    }
}

/// Whether `path` is a file that can be run.
pub fn is_program(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Says when a folder is another one, or has changed.
type Stamp = (u64, u64, i64, i64);

pub fn stamp(dir: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(dir).ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

/// The folder read last, so that each letter typed after it reads nothing.
#[derive(Default)]
pub struct LastFolder(Mutex<Option<(PathBuf, Stamp, Arc<Listing>)>>);

impl LastFolder {
    pub fn get(&self, dir: &Path, stamp: Stamp) -> Option<Arc<Listing>> {
        let slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (path, then, listing) = slot.as_ref()?;
        (path == dir && *then == stamp).then(|| listing.clone())
    }

    /// Keep `listing`, unless the folder changed so lately that another
    /// change could carry the same time.
    pub fn keep(&self, dir: &Path, stamp: Stamp, listing: &Arc<Listing>) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if listing.partial || (now - stamp.2).abs() < 2 {
            return;
        }
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some((dir.to_path_buf(), stamp, listing.clone()));
    }

    pub fn forget(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// The folder in the text of a word, `from` where it is relative.
pub fn folder_of(dir: &[u8], from: Option<&Path>) -> Option<PathBuf> {
    let dir = Path::new(std::ffi::OsStr::from_bytes(dir));
    if dir.is_absolute() {
        Some(dir.to_path_buf())
    } else {
        Some(from?.join(dir))
    }
}
