//! What the dropdowns offer and what each choice is called.

use posture_system::video_wallpaper::Status;
use posture_ui::ui::Tone;

use posture_model::store::{Look, NightLight, NightSchedule};
use posture_tokens::{Contrast, Neutral};

/// Where `value` stands in a dropdown made of `all`.
pub(super) fn index_of<T: PartialEq>(all: &[T], value: T) -> u32 {
    all.iter().position(|v| *v == value).unwrap_or(0) as u32
}

/// The night light dropdown: off, or which schedule.
pub(super) const NIGHT_CHOICES: [&str; 3] = ["Off", "At night", "Always on"];

pub(super) fn night_choice(n: NightLight) -> usize {
    match (n.enabled, n.schedule) {
        (false, _) => 0,
        (true, NightSchedule::Sun) => 1,
        (true, NightSchedule::Always) => 2,
    }
}

pub(super) fn neutral_label(n: Neutral) -> &'static str {
    match n {
        Neutral::Gruvbox => "Gruvbox — warm",
        Neutral::Slate => "Slate — cool",
        Neutral::Pure => "Pure — grey",
    }
}

pub(super) fn contrast_label(c: Contrast) -> &'static str {
    match c {
        Contrast::Standard => "Standard",
        Contrast::High => "High",
    }
}

/// What the group says about the wallpaper on screen when it stands for a
/// video that this computer has no player for.
pub(super) const NO_PLAYER: &str =
    "There is a video beside this picture. This Posture was built without its video player.";

/// What plays and who decodes it. `None` for a player that does not answer.
pub(super) fn playing_line(name: &str, status: Option<&Status>) -> (String, Tone) {
    match status {
        None => (
            format!("{name} does not play: its player did not start."),
            Tone::Warning,
        ),
        Some(s) if s.hardware => (
            format!("Plays {name}. The graphics card decodes it."),
            Tone::Muted,
        ),
        Some(s) => {
            let codec = codec_label(s.codec.as_deref().unwrap_or_default());
            (
                format!(
                    "Plays {name}. The graphics card cannot decode this {codec} video, so the processor does, which uses much more power."
                ),
                Tone::Warning,
            )
        }
    }
}

/// FFmpeg's name for a codec as people write it.
fn codec_label(name: &str) -> String {
    match name {
        "h264" => "H.264".to_string(),
        other => other.to_uppercase(),
    }
}

/// A thumbnail's tooltip.
pub(super) fn thumb_hint(name: &str, video: bool, player: bool) -> String {
    match (video, player) {
        (false, _) => name.to_string(),
        (true, true) => format!("{name} — video wallpaper"),
        (true, false) => format!("{name} — a video, which does not play here"),
    }
}

/// A rung of `Look::VIDEO_SPEEDS` as the dropdown shows it: `0.25×`, `1×`.
pub(super) fn speed_label(speed: f64) -> String {
    format!("{speed}×")
}

/// The rung nearest `speed`: a hand-set speed off the ladder shows as the
/// closest one, and stays as it is until a rung is picked.
pub(super) fn speed_index(speed: f64) -> usize {
    Look::VIDEO_SPEEDS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - speed).abs().total_cmp(&(*b - speed).abs()))
        .map_or(0, |(i, _)| i)
}
