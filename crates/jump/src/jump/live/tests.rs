//! The piece of a window, the size of a picture, and when a source is tried again.

use super::source::{out_size, region};
use super::*;

#[test]
fn only_a_window_that_drew_steadily_is_looked_at_when_it_falls_silent() {
    let ms = Duration::from_millis;
    assert_eq!(hush(None), None);
    // A clock's second hand.
    assert_eq!(hush(Some(ms(1000))), None);
    // A video at 60, and one at 24: three pictures, 100 ms at least.
    assert_eq!(hush(Some(ms(16))), Some(ms(100)));
    assert_eq!(hush(Some(ms(42))), Some(ms(126)));
}

#[test]
fn restarts_back_off_to_a_ceiling() {
    let mut d = RESTART_MIN;
    let mut seen = vec![d];
    for _ in 0..10 {
        d = next_backoff(d);
        seen.push(d);
    }
    assert_eq!(seen[1], RESTART_MIN * 2);
    assert!(seen.windows(2).all(|w| w[1] >= w[0]));
    assert_eq!(*seen.last().unwrap(), RESTART_MAX);
}

#[test]
fn a_frame_is_sent_at_the_size_it_is_drawn() {
    // A 700x870 window drawn in a 200x245 box: height binds.
    assert_eq!(out_size(700, 870, (200, 245)), (197, 245));
    // Wide in a tall box: width binds.
    assert_eq!(out_size(2880, 1800, (800, 800)), (800, 500));
    // Smaller than the box: never scaled up.
    assert_eq!(out_size(100, 60, (400, 250)), (100, 60));
}

#[test]
fn a_crop_in_fractions_becomes_buffer_pixels() {
    // A 2x buffer of a 1440x900 window: the fractions do not care.
    assert_eq!(
        region(Some((0.25, 0.5, 0.5, 0.25)), 2880, 1800),
        (720, 900, 1440, 450)
    );
    assert_eq!(region(None, 2880, 1800), (0, 0, 2880, 1800));
    // A crop running off the edge keeps at least a pixel, and stays in.
    assert_eq!(region(Some((1.0, 1.0, 0.5, 0.5)), 100, 100), (99, 99, 1, 1));
}
