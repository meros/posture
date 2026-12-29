//! What Posture tells the player: one word on a connection, answered with the player's state.
//!
//! `play`, `pause` (slows to a stop), `hide` (takes the video off the screens at once), `speed N`
//! and `status`. The answer is one line of JSON.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Word {
    Play,
    Pause,
    Hide,
    Speed(f64),
    Status,
}

/// A speed that makes sense, or `None`.
pub fn speed(text: &str) -> Option<f64> {
    text.parse().ok().filter(|s| (0.01..=100.0).contains(s))
}

impl Word {
    pub fn read(text: &str) -> Option<Word> {
        let mut words = text.split_whitespace();
        let word = match words.next()? {
            "play" => Word::Play,
            "pause" => Word::Pause,
            "hide" => Word::Hide,
            "speed" => Word::Speed(speed(words.next()?)?),
            "status" => Word::Status,
            _ => return None,
        };
        words.next().is_none().then_some(word)
    }
}

pub struct Control(UnixListener);

impl Control {
    pub fn listen(path: &Path) -> Result<Control, String> {
        // The socket of a player that crashed.
        let _ = std::fs::remove_file(path);
        UnixListener::bind(path)
            .map(Control)
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn fd(&self) -> i32 {
        self.0.as_raw_fd()
    }

    /// Answer the connection that waits.
    pub fn answer(&self, obey: impl FnOnce(Word) -> String) {
        let Ok((mut to, _)) = self.0.accept() else {
            return;
        };
        if let Err(e) = Control::talk(&mut to, obey) {
            log::debug!("control: {e}");
        }
    }

    fn talk(to: &mut UnixStream, obey: impl FnOnce(Word) -> String) -> std::io::Result<()> {
        // Somebody who connects and says nothing does not hold the video for long.
        to.set_read_timeout(Some(Duration::from_millis(50)))?;
        let mut said = [0; 64];
        let n = to.read(&mut said)?;
        let answer = match std::str::from_utf8(&said[..n]).ok().and_then(Word::read) {
            Some(word) => obey(word),
            None => r#"{"error":"not a word I know"}"#.to_string(),
        };
        to.write_all(answer.as_bytes())?;
        to.write_all(b"\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_its_words_and_no_others() {
        assert_eq!(Word::read("play\n"), Some(Word::Play));
        assert_eq!(Word::read("speed 0.5"), Some(Word::Speed(0.5)));
        for wrong in [
            "",
            "speed",
            "speed x",
            "speed 0",
            "speed -1",
            "speed NaN",
            "play now",
        ] {
            assert_eq!(Word::read(wrong), None, "{wrong:?}");
        }
    }
}
