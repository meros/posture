//! A sign that a password is being typed: a file `<pid>-<n>` in
//! `$XDG_RUNTIME_DIR/posture/asking` for as long as an [`Asking`] lives.
//! Whoever wants to restart Posture can look, and wait until the question is
//! answered. The file is empty and only its user can open it. What counts is
//! the lock on it (`flock`), which ends with the process: a file that a crash
//! left behind means nothing.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Asking(Option<(PathBuf, File)>);

impl Asking {
    #[allow(clippy::new_without_default)] // making one has an effect
    pub fn new() -> Self {
        Self::in_dir(crate::paths::runtime_dir())
    }

    fn in_dir(runtime: Option<PathBuf>) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        Self(runtime.and_then(|dir| {
            let dir = dir.join("posture/asking");
            let file = dir.join(format!("{}-{n}", std::process::id()));
            Self::locked(&file)
                .inspect_err(|e| log::warn!("asking: {}: {e}", file.display()))
                .ok()
                .map(|lock| (file, lock))
        }))
    }

    fn locked(path: &Path) -> std::io::Result<File> {
        std::fs::create_dir_all(path.parent().expect("a file in a folder"))?;
        let mut options = OpenOptions::new();
        let file = options
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.lock()?;
        Ok(file)
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        if let Some((file, _)) = &self.0 {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_file_for_each_question_while_it_is_asked() {
        let runtime = std::env::temp_dir().join(format!("pstr-asking-{}", std::process::id()));
        let count = || {
            std::fs::read_dir(runtime.join("posture/asking"))
                .unwrap()
                .inspect(|f| {
                    let file = File::open(f.as_ref().unwrap().path()).unwrap();
                    assert!(file.try_lock_shared().is_err());
                    let about = file.metadata().unwrap();
                    assert_eq!(
                        (about.len(), about.permissions().mode() & 0o777),
                        (0, 0o600)
                    );
                })
                .count()
        };
        let one = Asking::in_dir(Some(runtime.clone()));
        let two = Asking::in_dir(Some(runtime.clone()));
        assert_eq!(count(), 2);
        drop(one);
        assert_eq!(count(), 1);
        drop(two);
        assert_eq!(count(), 0);
        drop(Asking::in_dir(None));
        std::fs::remove_dir_all(&runtime).unwrap();
    }
}
