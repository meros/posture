//! How full the computer's own disks are, and when that is worth a warning.
//!
//! The rules here are pure; `posture-app` looks and shows the card. One
//! `statvfs` is all a look costs, but one that gets no answer blocks for good,
//! so network folders are never asked and each disk has a worker of its own.

pub mod old_systems;

use std::path::Path;

const GIB: u64 = 1 << 30;

/// Less than this is a warning on the largest disks.
const MOST: u64 = 20 * GIB;

/// A disk that the system or the home folder is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    /// The first of its folders that counts: `/`, `/nix`, a home.
    pub folder: String,
    /// What it is mounted from, or the pool it is in.
    source: String,
}

/// The disks of this computer that count, from `/proc/self/mountinfo`.
pub fn ours() -> Vec<Disk> {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let home = posture_base_core::paths::home().unwrap_or_default();
    ours_in(&mounts, &home)
}

fn ours_in(mountinfo: &str, home: &Path) -> Vec<Disk> {
    let mounts: Vec<Mount> = mountinfo.lines().filter_map(Mount::parse).collect();
    let mut disks: Vec<Disk> = Vec::new();
    for folder in ["/", "/nix", "/usr", "/var"]
        .map(Path::new)
        .iter()
        .chain([&home])
    {
        // The innermost, and of several on one folder the last.
        let Some(mount) = mounts
            .iter()
            .filter(|m| folder.starts_with(&m.at))
            .max_by_key(|m| Path::new(&m.at).components().count())
        else {
            continue;
        };
        let Some(source) = mount.disk() else { continue };
        if !disks.iter().any(|d| d.source == source) {
            disks.push(Disk {
                folder: mount.at.clone(),
                source: source.to_string(),
            });
        }
    }
    disks
}

/// A line of `/proc/self/mountinfo`.
struct Mount {
    at: String,
    kind: String,
    source: String,
    /// The file system can be written, whatever this mount of it allows.
    writable: bool,
}

impl Mount {
    fn parse(line: &str) -> Option<Mount> {
        let (mount, system) = line.split_once(" - ")?;
        let mut system = system.split(' ');
        Some(Mount {
            at: unescaped(mount.split(' ').nth(4)?),
            kind: system.next()?.to_string(),
            source: system.next()?.to_string(),
            writable: system.next()?.split(',').any(|o| o == "rw"),
        })
    }

    /// What tells its disk from another: the device, or the pool that several
    /// file systems of ZFS take their space from. `None` for what is not a
    /// disk here, such as memory or a folder of another computer, and for a
    /// system image, which is always full.
    fn disk(&self) -> Option<&str> {
        if !self.writable {
            return None;
        }
        if self.kind == "zfs" {
            return self.source.split('/').next();
        }
        self.source.starts_with("/dev/").then_some(&*self.source)
    }
}

/// The kernel writes a space in a path as `\040`.
fn unescaped(path: &str) -> String {
    let mut parts = path.split('\\');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match part.get(..3).map(|code| u8::from_str_radix(code, 8)) {
            Some(Ok(byte)) => {
                out.push(byte as char);
                out.push_str(&part[3..]);
            }
            _ => {
                out.push('\\');
                out.push_str(part);
            }
        }
    }
    out
}

/// Bytes left for the user and bytes in all, of the disk that `folder` is on.
/// Blocking, and on a disk that does not answer for good.
pub fn space(folder: &str) -> Option<(u64, u64)> {
    let path = std::ffi::CString::new(folder).ok()?;
    // SAFETY: a plain C struct of numbers, for which zero is a value.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `st` is a valid out-pointer.
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let size = st.f_frsize as u64;
    Some((st.f_bavail as u64 * size, st.f_blocks as u64 * size))
}

/// How a disk stands, as far as somebody has been told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    #[default]
    Fine,
    /// Nearly full.
    Low,
    /// So full that things stop working.
    Urgent,
}

impl Level {
    /// The level of a disk with `free` of `total` bytes left, which was at
    /// this one. A warning is due when it rises. It falls only back to
    /// [`Level::Fine`], and only with some room to spare, so a disk at a limit
    /// does not warn again and again.
    pub fn next(self, free: u64, total: u64) -> Level {
        let low = (total / 20).min(MOST);
        if free < low.min(GIB) {
            Level::Urgent
        } else if free < low {
            self.max(Level::Low)
        } else if free < low + total / 50 {
            self
        } else {
            Level::Fine
        }
    }
}

/// `9 GiB`, and under one `600 MiB`. Whole, and never more than there is.
pub fn left(free: u64) -> String {
    if free >= GIB {
        format!("{} GiB", free / GIB)
    } else {
        format!("{} MiB", free >> 20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    /// The levels a disk goes through as its free space changes.
    fn through(total: u64, free: &[u64]) -> Vec<Level> {
        let mut level = Level::Fine;
        free.iter()
            .map(|free| {
                level = level.next(*free, total);
                level
            })
            .collect()
    }

    #[test]
    fn a_disk_is_nearly_full_at_five_percent_and_at_most_20_gib() {
        use Level::{Fine, Low, Urgent};
        // 5 % of 200 GiB.
        assert_eq!(
            through(200 * GIB, &[10 * GIB, 10 * GIB - 1, GIB, GIB - 1, 0]),
            [Fine, Low, Low, Urgent, Urgent]
        );
        // 5 % of 4 TiB is 200 GiB, which is plenty.
        assert_eq!(
            through(4096 * GIB, &[200 * GIB, 20 * GIB, 20 * GIB - 1]),
            [Fine, Fine, Low]
        );
        // On a small disk 5 % is under 1 GiB: one warning, the urgent one.
        assert_eq!(
            through(10 * GIB, &[GIB - 1, 512 * MIB, 511 * MIB]),
            [Fine, Fine, Urgent]
        );
        assert_eq!(through(0, &[0]), [Fine]);
    }

    #[test]
    fn it_is_over_with_two_percent_more_and_can_then_warn_again() {
        use Level::{Fine, Low, Urgent};
        let over = 14 * GIB;
        assert_eq!(
            through(
                200 * GIB,
                &[
                    9 * GIB,
                    11 * GIB,
                    9 * GIB,
                    over - 1,
                    over,
                    11 * GIB,
                    9 * GIB
                ]
            ),
            [Low, Low, Low, Low, Fine, Fine, Low]
        );
        // From the worst it is not first "nearly full" again.
        assert_eq!(
            through(200 * GIB, &[0, 2 * GIB, over - 1, over]),
            [Urgent, Urgent, Urgent, Fine]
        );
    }

    const HOME: &str = "/home/kim";

    fn folders(mountinfo: &str) -> Vec<String> {
        ours_in(mountinfo, Path::new(HOME))
            .into_iter()
            .map(|d| d.folder)
            .collect()
    }

    #[test]
    fn each_disk_of_the_system_and_the_home_counts_once() {
        let mounts = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
23 22 259:2 /nix/store /nix/store ro,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
24 22 0:5 / /proc rw - proc proc rw
25 22 259:1 / /boot rw - vfat /dev/nvme0n1p1 rw
26 22 254:0 / /home rw - ext4 /dev/mapper/home rw
27 22 8:1 / /media/old\\040disk rw - ext4 /dev/sdb1 rw";
        assert_eq!(folders(mounts), ["/", "/home"]);
    }

    #[test]
    fn a_folder_of_another_computer_and_a_system_image_are_left_out() {
        let mounts = "\
22 1 0:20 / / ro - tmpfs tmpfs rw
23 22 7:1 / /usr ro - erofs /dev/loop1 ro
24 22 259:3 / /nix rw - btrfs /dev/nvme0n1p3 rw,subvol=/nix
25 22 259:3 / /var rw - btrfs /dev/nvme0n1p3 rw,subvol=/var
26 22 0:50 / /home rw - nfs4 server:/home rw";
        assert_eq!(folders(mounts), ["/nix"]);
        let pool = "\
22 1 0:20 / / rw - zfs tank/root rw
26 22 0:50 / /home rw - zfs tank/home rw";
        assert_eq!(folders(pool), ["/"]);
        assert!(folders("nonsense\n").is_empty());
    }

    #[test]
    fn a_path_has_its_spaces_back() {
        assert_eq!(unescaped("/a\\040b\\134c"), "/a b\\c");
        assert_eq!(unescaped("/a\\b"), "/a\\b");
    }

    #[test]
    fn what_is_left_is_never_rounded_up() {
        assert_eq!(left(10 * GIB - 1), "9 GiB");
        assert_eq!(left(GIB), "1 GiB");
        assert_eq!(left(GIB - 1), "1023 MiB");
    }

    #[test]
    fn this_computer_answers() {
        let (free, total) = space("/").unwrap();
        assert!(free <= total && total > 0);
        assert_eq!(space("/no/such/folder"), None);
    }
}
