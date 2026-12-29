//! The video speeds.

use posture_model::store::Look;

use super::choices::{speed_index, speed_label, thumb_hint};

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

/// Without the player a video is never offered as if it would play.
#[test]
fn a_video_without_a_player_is_not_offered_as_one_that_plays() {
    use posture_host::Host;
    assert_eq!(thumb_hint("a.jpg", false, false), "a.jpg");
    assert_eq!(thumb_hint("a.jpg", true, true), "a.jpg — video wallpaper");
    assert!(thumb_hint("a.jpg", true, false).contains("does not play"));
    let speed = |host| super::search(host).iter().any(|e| e.title == "Video speed");
    assert!(speed(Host::FULL));
    assert!(!speed(Host::BARE));
}
