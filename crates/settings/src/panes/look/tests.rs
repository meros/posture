//! The choices and the video speeds.

use posture_model::schema::OnBattery;
use posture_model::store::Look;

use super::choices::{
    on_battery_choices, on_battery_hint, on_battery_index, on_battery_label, speed_index,
    speed_label, thumb_hint,
};

/// A still offers only what does something to it: no change, or black;
/// a video all three.
#[test]
fn on_battery_offers_what_the_wallpaper_gives_a_meaning_to() {
    assert_eq!(on_battery_choices(true), &OnBattery::ALL);
    assert_eq!(
        on_battery_choices(false),
        &[OnBattery::Keep, OnBattery::Black]
    );
    assert_eq!(on_battery_label(OnBattery::Keep, true), "Keep playing");
    assert_eq!(on_battery_label(OnBattery::Keep, false), "No change");
    assert_eq!(
        on_battery_label(OnBattery::Black, false),
        OnBattery::Black.label()
    );
    // Slow to a stop saved, a still shown: it reads as no change.
    assert_eq!(on_battery_index(OnBattery::Pause, false), 0);
    assert_eq!(on_battery_index(OnBattery::Black, false), 1);
    assert_eq!(on_battery_index(OnBattery::Pause, true), 1);
    assert_eq!(on_battery_index(OnBattery::Black, true), 2);
    assert!(!on_battery_hint(false).contains("Slow to a stop"));
}

#[test]
fn the_speed_ladder_reads_as_multiples_and_finds_the_nearest_rung() {
    let labels: Vec<String> = Look::VIDEO_SPEEDS.iter().map(|s| speed_label(*s)).collect();
    assert_eq!(labels, ["0.25×", "0.5×", "0.75×", "1×", "1.5×", "2×"]);
    assert_eq!(speed_index(1.0), 3);
    assert_eq!(speed_index(0.25), 0);
    assert_eq!(speed_index(0.1), 0);
    assert_eq!(speed_index(4.0), 5);
    assert_eq!(speed_index(1.2), 3);
    assert_eq!(speed_index(1.3), 4);
}

/// Without mpvpaper a video is never offered as if it would play.
#[test]
fn a_video_without_a_player_says_what_is_missing() {
    use posture_host::Host;
    assert_eq!(thumb_hint("a.jpg", false, false), "a.jpg");
    assert_eq!(thumb_hint("a.jpg", true, true), "a.jpg — video wallpaper");
    assert!(thumb_hint("a.jpg", true, false).contains("needs mpvpaper"));
    let speed = |host| super::search(host).iter().any(|e| e.title == "Video speed");
    assert!(speed(Host::FULL));
    assert!(!speed(Host::BARE));
}
