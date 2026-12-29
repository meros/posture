//! The wallpaper's pure parts: which files are pictures, the command sway
//! takes, the `bg` line out of a sway config, and the video unit's
//! environment file. Setting it, the video and the panel's startup replay
//! are the service, `posture_system::wallpaper`, whose docs say how the
//! pieces fit.

use std::path::{Path, PathBuf};

use super::store::{Wallpaper, WallpaperMode};

/// Whether `path` names a picture, by its extension.
pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "avif" | "jxl" | "bmp" | "tiff" | "tif"
        )
    })
}

/// Whether `path` names a video, by its extension: what the page offers from
/// the folder. Any other file that Browse finds is tried as it is.
pub fn is_video(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "mp4" | "webm" | "mkv" | "mov" | "m4v" | "avi"
        )
    })
}

/// The command sway takes. The path is quoted, so a space in it survives
/// sway's splitter; a path with a `"` in it is refused rather than sent
/// half-parsed.
pub fn command(w: &Wallpaper) -> Option<String> {
    let path = w.path.to_str()?;
    if path.contains('"') {
        log::warn!("wallpaper: refusing a path with a quote in it: {path}");
        return None;
    }
    Some(format!("output * bg \"{path}\" {}", w.mode.as_str()))
}

// ── The video unit's environment file ───────────────────────────────────

/// What a video wallpaper is meant to be doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoState {
    #[default]
    Play,
    /// Stopped, its picture on the screen.
    Pause,
    /// Off the screen: what is behind it shows.
    Hide,
}

impl VideoState {
    /// The word `posture-video` knows it by.
    pub fn as_str(self) -> &'static str {
        match self {
            VideoState::Play => "play",
            VideoState::Pause => "pause",
            VideoState::Hide => "hide",
        }
    }

    fn named(name: &str) -> Option<VideoState> {
        [VideoState::Play, VideoState::Pause, VideoState::Hide]
            .into_iter()
            .find(|s| s.as_str() == name)
    }
}

/// The version of what Posture and its player say to each other. A player
/// that was started with another one is replaced; an update that keeps it
/// leaves the video playing.
const PLAYER: &str = "PLAYER=1";

/// How the player starts, also after a crash: the unit's environment file.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoStart {
    pub video: PathBuf,
    pub speed: f64,
    pub state: VideoState,
}

impl VideoStart {
    pub fn text(&self) -> String {
        format!(
            "{PLAYER}\nVIDEO={}\nSPEED={}\nSTATE={}\n",
            self.video.display(),
            self.speed,
            self.state.as_str()
        )
    }

    /// `None` for a file of another player.
    pub fn read(text: &str) -> Option<VideoStart> {
        let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
        text.lines().any(|l| l == PLAYER).then_some(())?;
        Some(VideoStart {
            video: value("VIDEO=")?.into(),
            speed: value("SPEED=")?.parse().ok()?,
            state: VideoState::named(value("STATE=")?)?,
        })
    }
}

// ── The config's own wallpaper ──────────────────────────────────────────

/// The `bg` line out of a sway config: the one under `output *` (block
/// form or one-liner), or failing that the first `bg` of any output.
/// `None` when the config sets none.
pub fn parse_bg(config: &str) -> Option<Wallpaper> {
    let mut block: Option<String> = None;
    let mut fallback = None;
    for raw in config.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let words = split_words(line);
        if line == "}" {
            block = None;
            continue;
        }
        let (output, rest) = match (block.as_deref(), words.first().map(String::as_str)) {
            (None, Some("output")) if words.last().is_some_and(|w| w == "{") => {
                block = words.get(1).cloned();
                continue;
            }
            (None, Some("output")) => (words.get(1)?.clone(), &words[2..]),
            (Some(name), Some(_)) => (name.to_string(), &words[..]),
            _ => continue,
        };
        if rest.first().map(String::as_str) != Some("bg") {
            continue;
        }
        let path = posture_base_core::paths::expand_home(rest.get(1)?);
        let mode = rest
            .get(2)
            .and_then(|m| WallpaperMode::parse(m))
            .unwrap_or_default();
        let found = Wallpaper { path, mode };
        if output == "*" {
            return Some(found);
        }
        fallback.get_or_insert(found);
    }
    fallback
}

/// A config line into its words, with double quotes grouping and dropped.
fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn the_block_form_home_manager_writes_is_read() {
        let config = "\
set $mod Mod4

output \"*\" {
  bg /home/kim/Pictures/hills.jpg fill
}

seat \"*\" {
  xcursor_theme Adwaita 24
}
";
        let w = parse_bg(config).unwrap();
        assert_eq!(w.path, PathBuf::from("/home/kim/Pictures/hills.jpg"));
        assert_eq!(w.mode, WallpaperMode::Fill);
    }

    #[test]
    fn the_one_liner_and_quoted_paths_are_read() {
        let w = parse_bg("output * bg \"/tmp/my wallpaper.png\" fit\n").unwrap();
        assert_eq!(w.path, PathBuf::from("/tmp/my wallpaper.png"));
        assert_eq!(w.mode, WallpaperMode::Fit);
        // A missing mode is sway's default.
        let w = parse_bg("output * bg /tmp/a.png\n").unwrap();
        assert_eq!(w.mode, WallpaperMode::Fill);
    }

    #[test]
    fn the_wildcard_output_wins_over_a_named_one() {
        let config = "output eDP-1 bg /a.png fill\noutput * bg /b.png fill\n";
        assert_eq!(parse_bg(config).unwrap().path, PathBuf::from("/b.png"));
        // With no wildcard, the first named one is better than nothing.
        assert_eq!(
            parse_bg("output eDP-1 bg /a.png fill\n").unwrap().path,
            PathBuf::from("/a.png")
        );
        assert!(parse_bg("output * resolution 1920x1080\n").is_none());
        assert!(parse_bg("# output * bg /a.png fill\n").is_none());
    }

    #[test]
    fn a_config_line_splits_on_spaces_outside_quotes() {
        assert_eq!(
            split_words("output \"*\"  bg \"/a b.png\" fill"),
            ["output", "*", "bg", "/a b.png", "fill"]
        );
        assert!(split_words("   ").is_empty());
    }

    #[test]
    fn the_command_quotes_the_path_and_refuses_a_quote_in_it() {
        let w = Wallpaper {
            path: PathBuf::from("/tmp/a b.png"),
            mode: WallpaperMode::Tile,
        };
        assert_eq!(command(&w).unwrap(), "output * bg \"/tmp/a b.png\" tile");
        let bad = Wallpaper {
            path: PathBuf::from("/tmp/a\"b.png"),
            mode: WallpaperMode::Fill,
        };
        assert!(command(&bad).is_none());
    }

    #[test]
    fn only_images_are_candidates() {
        assert!(is_image(Path::new("/x/a.JPG")));
        assert!(!is_image(Path::new("/x/a.mp4")));
        assert!(is_image(Path::new("/x/a.png")));
        assert!(!is_image(Path::new("/x/a.txt")));
        assert!(!is_image(Path::new("/x/noext")));
    }

    #[test]
    fn a_player_starts_as_the_one_before_it_was() {
        let start = VideoStart {
            video: "/w/a beach.mp4".into(),
            speed: 0.5,
            state: VideoState::Pause,
        };
        let text = start.text();
        assert_eq!(
            text,
            "PLAYER=1\nVIDEO=/w/a beach.mp4\nSPEED=0.5\nSTATE=pause\n"
        );
        assert_eq!(VideoStart::read(&text), Some(start));
        // The file mpvpaper was started with: that player goes.
        assert_eq!(VideoStart::read("VIDEO=/w/beach.mp4\nSPEED=1\n"), None);
    }
}
