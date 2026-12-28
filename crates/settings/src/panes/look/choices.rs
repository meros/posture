//! What the dropdowns offer and what each choice is called.

use posture_model::schema::OnBattery;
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

/// The On battery choices the wallpaper on screen gives a meaning to: all
/// three for a video, and for a still only the two that do something to it
/// or nothing at all. A still has nothing to slow down.
pub(super) fn on_battery_choices(video: bool) -> &'static [OnBattery] {
    const STILL: [OnBattery; 2] = [OnBattery::Keep, OnBattery::Black];
    if video { &OnBattery::ALL } else { &STILL }
}

/// "Keep playing" says nothing over a still; there, it is no change.
pub(super) fn on_battery_label(choice: OnBattery, video: bool) -> &'static str {
    match (choice, video) {
        (OnBattery::Keep, false) => "No change",
        _ => choice.label(),
    }
}

pub(super) fn on_battery_hint(video: bool) -> &'static str {
    if video {
        "What the animated wallpaper does while the machine runs on battery. Slow to a stop eases the video down to a held frame and starts it up again on mains. Black fades it out, turns the background black and the shell dark until mains is back."
    } else {
        "What the wallpaper does while the machine runs on battery. Black turns the background black and the shell dark until mains is back."
    }
}

/// Where the saved choice sits among [`on_battery_choices`]. A slow to a
/// stop saved while a still shows reads as no change, which is what the
/// battery service makes of it with no video playing; the file keeps it for
/// the next video.
pub(super) fn on_battery_index(saved: OnBattery, video: bool) -> u32 {
    on_battery_choices(video)
        .iter()
        .position(|o| *o == saved)
        .unwrap_or(0) as u32
}

/// What the group says about the wallpaper on screen when it stands for a
/// video that this computer has no player for.
pub(super) const NO_PLAYER: &str =
    "There is a video beside this picture. Install mpvpaper to play it.";

/// A thumbnail's tooltip.
pub(super) fn thumb_hint(name: &str, video: bool, player: bool) -> String {
    match (video, player) {
        (false, _) => name.to_string(),
        (true, true) => format!("{name} — video wallpaper"),
        (true, false) => format!("{name} — video wallpaper, needs mpvpaper"),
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
