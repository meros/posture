//! What is behind everything: the wallpaper, or black while the battery saver
//! wants it black. Every background Posture sends goes through
//! [`Background::send`], in the shell and in `posture settings` alike, so no
//! two parts can want different ones.
//!
//! Black is a decision and not a memory of what the screen shows. The
//! compositor cannot be asked for that, and it shows its config's own picture
//! after a reload, a new login or a change of compositor. So the file that
//! holds the decision says only what to send, and never that it was sent.

use std::fs::File;
use std::io;
use std::path::PathBuf;

const BLACK: &str = "output * bg #000000 solid_color";

pub(super) struct Background {
    /// Where the decision is, for all processes and over a restart. It may
    /// outlive a login.
    pub(super) dir: PathBuf,
}

impl Background {
    /// Posture's own.
    pub(super) fn here() -> Background {
        Background {
            dir: crate::video_wallpaper::dir(),
        }
    }

    fn marker(&self) -> PathBuf {
        self.dir.join("wallpaper-black")
    }

    pub(super) fn is_black(&self) -> bool {
        self.marker().exists()
    }

    /// Black from now on, or no longer. Sends nothing.
    pub(super) fn decide(&self, black: bool) {
        let _held = self.held();
        self.write(black);
    }

    /// Decide and send in one step. `picture` is the command for it, if there
    /// is one to send.
    pub(super) fn turn(
        &self,
        black: bool,
        picture: Option<&str>,
        run: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let _held = self.held();
        self.write(black);
        self.command(picture).map_or(Ok(()), run)
    }

    /// Send the background as decided: `picture`, or black in its place.
    /// Nothing once it is no longer `wanted`.
    pub(super) fn send(
        &self,
        picture: Option<&str>,
        wanted: impl FnOnce() -> bool,
        run: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let _held = self.held();
        if !wanted() {
            return Ok(());
        }
        self.command(picture).map_or(Ok(()), run)
    }

    fn command<'a>(&self, picture: Option<&'a str>) -> Option<&'a str> {
        if self.is_black() {
            Some(BLACK)
        } else {
            picture
        }
    }

    /// One at a time, over all processes: a picture that was let through
    /// before the decision for black must not be sent after it.
    fn held(&self) -> Option<File> {
        let lock = || {
            std::fs::create_dir_all(&self.dir)?;
            let file = File::create(self.dir.join("wallpaper.lock"))?;
            file.lock()?;
            Ok::<_, io::Error>(file)
        };
        lock()
            .inspect_err(|e| log::warn!("wallpaper: {}: {e}", self.dir.display()))
            .ok()
    }

    fn write(&self, black: bool) {
        let path = self.marker();
        let result = if black {
            std::fs::write(&path, b"")
        } else {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        };
        if let Err(e) = result {
            log::warn!("wallpaper: {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const PICTURE: &str = "output * bg \"/w/a.png\" fill";

    /// A runtime directory, and the compositor's screen.
    struct Rig {
        dir: PathBuf,
        shows: RefCell<Vec<String>>,
    }

    impl Rig {
        fn new(name: &str) -> Rig {
            let dir = std::env::temp_dir().join(format!("pstr-bg-{name}-{}", std::process::id()));
            Rig {
                dir,
                shows: RefCell::default(),
            }
        }
        /// As a process that has just started sees it.
        fn process(&self) -> Background {
            Background {
                dir: self.dir.clone(),
            }
        }
        fn run(&self, cmd: &str) -> Result<(), String> {
            self.shows.borrow_mut().push(cmd.into());
            Ok(())
        }
        fn replay(&self) {
            let sent = self.process().send(Some(PICTURE), || true, |c| self.run(c));
            sent.unwrap();
        }
        fn turn(&self, black: bool) {
            let sent = self.process().turn(black, Some(PICTURE), |c| self.run(c));
            sent.unwrap();
        }
        fn shown(&self) -> Vec<String> {
            self.shows.take()
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_restart_while_black_never_sends_the_picture() {
        let r = Rig::new("restart");
        r.turn(true);
        r.process().decide(true);
        r.replay();
        assert_eq!(r.shown(), [BLACK, BLACK]);
        r.turn(false);
        r.replay();
        assert_eq!(r.shown(), [PICTURE, PICTURE]);
    }

    /// The file is still there, and the new compositor shows its config's own
    /// picture: black is sent, not taken as done.
    #[test]
    fn a_new_login_while_black_is_sent_black() {
        let r = Rig::new("login");
        r.turn(true);
        r.shown();
        r.process().decide(true);
        r.replay();
        assert_eq!(r.shown(), [BLACK]);
    }

    /// Without a picture of one's own the config's stands, but not over black.
    #[test]
    fn with_no_picture_to_send_only_black_is_sent() {
        let r = Rig::new("none");
        let send = || r.process().send(None, || true, |c| r.run(c)).unwrap();
        send();
        assert!(r.shown().is_empty());
        r.process().decide(true);
        send();
        assert_eq!(r.shown(), [BLACK]);
    }

    #[test]
    fn a_picture_no_longer_wanted_is_not_sent() {
        let r = Rig::new("stale");
        let sent = r.process().send(Some(PICTURE), || false, |c| r.run(c));
        assert_eq!(sent, Ok(()));
        assert!(r.shown().is_empty());
    }
}
