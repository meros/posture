//! The backlight, through `brightnessctl`: what the panel's slider and the
//! OSD's brightness keys read and set.
//!
//! Every call starts a process and may block on it, so none of them belongs
//! on the GTK thread.

use std::process::Command;

/// Whether this computer has a screen whose brightness it can set. A monitor
/// on a cable is none, whatever its own buttons can do.
pub fn exists() -> bool {
    std::fs::read_dir("/sys/class/backlight").is_ok_and(|mut d| d.next().is_some())
}

/// The backlight as a percentage, or `None` when `brightnessctl` fails or
/// says something this does not read.
pub fn read() -> Option<u32> {
    let out = Command::new("brightnessctl")
        .args(["--class=backlight", "-m"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// The percentage in `brightnessctl -m`'s answer, whose first line is
/// `device,class,current,percentage%,max`.
pub fn parse(machine: &str) -> Option<u32> {
    let line = machine.lines().next()?;
    // Field 3 (0-indexed) is "NN%".
    let pct_field = line.split(',').nth(3)?;
    pct_field.trim().trim_end_matches('%').parse::<u32>().ok()
}

/// Set the backlight to `pct` percent. Not waited for: the slider sends one
/// of these per step of a drag.
pub fn set(pct: u32) {
    let _ = Command::new("brightnessctl")
        .args(["--class=backlight", "set", &format!("{pct}%")])
        .spawn();
}

/// [`set`], and wait until it has, so a [`read`] after it sees the level.
pub fn set_and_wait(pct: u32) {
    let _ = Command::new("brightnessctl")
        .args(["--class=backlight", "set", &format!("{pct}%")])
        .output();
}

/// Move the backlight `step` percent up or down, and wait until it has,
/// so a [`read`] after it sees the new level. Down ends at 1 %: at 0 some
/// screens go dark, and the key that brings the light back is hard to find.
pub fn adjust(step: u32, up: bool) {
    if !up && read().is_some_and(|now| now <= step) {
        return set_and_wait(1);
    }
    let sign = if up { '+' } else { '-' };
    let _ = Command::new("brightnessctl")
        .args(["--class=backlight", "set", &format!("{step}%{sign}")])
        .output();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_percentage_is_the_fourth_field_of_the_first_line() {
        assert_eq!(
            parse("intel_backlight,backlight,9600,50%,19200\n"),
            Some(50)
        );
        assert_eq!(parse("intel_backlight,backlight,0,0%,19200"), Some(0));
        assert_eq!(parse("a,backlight,1,100%,1\nb,leds,0,0%,1\n"), Some(100));
    }

    #[test]
    fn an_answer_it_cannot_read_is_none() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("intel_backlight,backlight,9600"), None);
        assert_eq!(parse("intel_backlight,backlight,9600,half,19200"), None);
    }
}
