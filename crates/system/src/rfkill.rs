//! The kernel's list of radios and what holds them off (`rfkill`): a switch on
//! the computer, or a program such as the one behind airplane mode.
//!
//! Read from `/sys/class/rfkill`, a few small files and no process.

use std::fs;
use std::io::Write;
use std::path::Path;

/// One radio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Radio {
    pub bluetooth: bool,
    /// Held off by a program; a program can let go of it.
    pub soft: bool,
    /// Held off by a switch or a key of the computer.
    pub hard: bool,
}

/// What holds the Bluetooth radio off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// The computer's own switch. Nothing on the screen can undo it.
    Switch,
    /// Every radio is off, not this one alone.
    Airplane,
    /// A program holds this one.
    Program,
}

/// Every radio there is.
pub fn radios() -> Vec<Radio> {
    radios_in(Path::new("/sys/class/rfkill"))
}

fn radios_in(dir: &Path) -> Vec<Radio> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let read = |file: &str| fs::read_to_string(e.path().join(file)).ok();
            let on = |file: &str| read(file).is_some_and(|s| s.trim() == "1");
            Some(Radio {
                bluetooth: read("type")?.trim() == "bluetooth",
                soft: on("soft"),
                hard: on("hard"),
            })
        })
        .collect()
}

/// What holds Bluetooth off, whose adapter is `powered` or not. A Bluetooth
/// that was only turned off is held by nothing.
pub fn bluetooth_block(radios: &[Radio], powered: bool) -> Option<Block> {
    let (bluetooth, others): (Vec<&Radio>, Vec<&Radio>) = radios.iter().partition(|r| r.bluetooth);
    if powered {
        None
    } else if bluetooth.iter().any(|r| r.hard) {
        Some(Block::Switch)
    } else if !others.is_empty() && others.iter().all(|r| r.soft || r.hard) {
        Some(Block::Airplane)
    } else if bluetooth.iter().any(|r| r.soft) {
        Some(Block::Program)
    } else {
        None
    }
}

/// Whether this computer has a Bluetooth adapter, running or held off: an
/// adapter of the kernel's, or the switch of one that is gone while it is off.
pub fn bluetooth_adapter() -> bool {
    let adapters = fs::read_dir("/sys/class/bluetooth");
    let named = |e: &fs::DirEntry| {
        let name = e.file_name();
        // A connection is there too, as `hci0:12`.
        let name = name.to_string_lossy();
        name.starts_with("hci") && !name.contains(':')
    };
    adapters.is_ok_and(|mut found| found.any(|e| e.is_ok_and(|e| named(&e))))
        || radios().iter().any(|r| r.bluetooth)
}

/// Let go of every Bluetooth radio a program holds. The person at the screen
/// may write to `/dev/rfkill`; where they may not, nothing changes.
pub fn unblock_bluetooth() {
    if !radios().iter().any(|r| r.bluetooth && r.soft) {
        return;
    }
    let written = fs::OpenOptions::new()
        .write(true)
        .open("/dev/rfkill")
        .and_then(|mut f| f.write_all(&unblock_event()));
    if let Err(e) = written {
        log::warn!("bluetooth: cannot let go of the radio: {e}");
    }
}

/// `struct rfkill_event`: index, type, operation, soft, hard.
fn unblock_event() -> [u8; 8] {
    const TYPE_BLUETOOTH: u8 = 2;
    const OP_CHANGE_ALL: u8 = 3;
    [0, 0, 0, 0, TYPE_BLUETOOTH, OP_CHANGE_ALL, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radio(bluetooth: bool, soft: bool, hard: bool) -> Radio {
        Radio {
            bluetooth,
            soft,
            hard,
        }
    }

    #[test]
    fn it_says_what_holds_bluetooth_off() {
        let wifi = |soft| radio(false, soft, false);
        let bt = |soft, hard| radio(true, soft, hard);
        for (radios, powered, block) in [
            (vec![wifi(false), bt(false, false)], true, None),
            // Only turned off.
            (vec![wifi(false), bt(false, false)], false, None),
            (
                vec![wifi(false), bt(true, false)],
                false,
                Some(Block::Program),
            ),
            (
                vec![wifi(true), bt(false, false)],
                false,
                Some(Block::Airplane),
            ),
            (
                vec![wifi(true), bt(true, false)],
                false,
                Some(Block::Airplane),
            ),
            (vec![wifi(true), bt(true, true)], false, Some(Block::Switch)),
            // Turned on again by itself in airplane mode.
            (vec![wifi(true), bt(false, false)], true, None),
            // A desktop without Wi-Fi is not in airplane mode.
            (vec![bt(false, false)], false, None),
            (vec![], false, None),
        ] {
            assert_eq!(bluetooth_block(&radios, powered), block, "{radios:?}");
        }
    }

    #[test]
    fn radios_are_read_from_the_kernels_files() {
        let dir = std::env::temp_dir().join(format!("pstr-rfkill-{}", std::process::id()));
        for (name, kind, soft, hard) in [
            ("rfkill0", "bluetooth", "1", "0"),
            ("rfkill1", "wlan", "0", "1"),
        ] {
            let at = dir.join(name);
            fs::create_dir_all(&at).expect("a folder");
            for (file, text) in [("type", kind), ("soft", soft), ("hard", hard)] {
                fs::write(at.join(file), format!("{text}\n")).expect("a file");
            }
        }
        let mut found = radios_in(&dir);
        found.sort_by_key(|r| !r.bluetooth);
        assert_eq!(found, [radio(true, true, false), radio(false, false, true)]);
        assert!(radios_in(&dir.join("none")).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
