//! The still of a video that has none beside it: its first picture.
//!
//! A wallpaper is a picture everywhere in Posture: for the compositor, the
//! lock screen and the colours. So a video that is chosen by itself gets its
//! first picture as a still, in Posture's own state folder, and next to it a
//! link to the video with the same name. From there it is any other still that
//! stands for a video (`crate::wallpaper::video_for`), and the saved choice is
//! that still.
//!
//! The player makes the picture (`posture-video --first-picture`): only it
//! opens video files.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use posture_base_core::logring::unnamed;
use posture_model::wallpaper::{is_image, is_video};

use crate::video_wallpaper::player;
use crate::wallpaper::{candidates_dir, video_for};

/// The link's extension, one of those `video_for` looks for. What the file
/// really is, the player finds out by reading it.
const LINK: &str = "mkv";

fn dir() -> PathBuf {
    posture_base_core::paths::app_state_dir("video-stills")
}

/// The still that stands for `video`: the picture beside it, or one made now
/// or earlier. An error is a sentence for the person. Blocking: about a tenth
/// of a second for one that is made, and longer for 4K.
pub fn still_for(video: &Path) -> Result<PathBuf, String> {
    let video = std::path::absolute(video).map_err(|e| e.to_string())?;
    if let Some(still) = beside(&video) {
        return Ok(still);
    }
    let name = file_name(&video);
    if !video.is_file() {
        return Err(format!("There is no file {name}."));
    }
    let player = player()
        .ok_or("This Posture was built without its video player, so it cannot use a video.")?;
    let still = made_for(&dir(), &video);
    if is_fresh(&still, &video) {
        return Ok(still);
    }
    make(&player, &video, &still).map_err(|e| {
        log::warn!(
            "wallpaper: no still of the video: {}",
            unnamed(&e.to_string())
        );
        format!("{name} cannot be the wallpaper: no video in it can be read.")
    })?;
    Ok(still)
}

/// The name to show for `still`: its video's, when the still was made here.
pub fn name_of(still: &Path) -> String {
    match fs::read_link(still.with_extension(LINK)) {
        Ok(video) if still.starts_with(dir()) => file_name(&video),
        _ => file_name(still),
    }
}

/// The name of the video that `still` stands for.
pub fn video_name(still: &Path) -> Option<String> {
    let video = video_for(still)?;
    Some(file_name(&fs::read_link(&video).unwrap_or(video)))
}

/// The stills of the videos in the folder of candidates that have none beside
/// them. The first time each is made, so this is for a worker.
pub fn of_folder() -> Vec<PathBuf> {
    if player().is_none() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(candidates_dir()) else {
        return Vec::new();
    };
    let mut videos: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| is_video(p) && p.is_file() && beside(p).is_none())
        .collect();
    videos.sort();
    videos.iter().filter_map(|v| still_for(v).ok()).collect()
}

/// Remove the stills whose video is gone, but not `keep`, the one in use.
pub fn forget_gone(keep: Option<&Path>) {
    forget_gone_in(&dir(), keep);
}

fn forget_gone_in(dir: &Path, keep: Option<&Path>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let still = entry.path();
        if is_image(&still) && Some(still.as_path()) != keep && video_for(&still).is_none() {
            let _ = fs::remove_file(&still);
            let _ = fs::remove_file(still.with_extension(LINK));
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A picture with the video's name in the same folder.
fn beside(video: &Path) -> Option<PathBuf> {
    let stem = video.file_stem()?;
    fs::read_dir(video.parent()?)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_stem() == Some(stem) && is_image(p))
        .find(|p| video_for(p).as_deref() == Some(video))
}

/// Where the still of `video` is kept: a name that sway takes whatever the
/// video is called, and one for each video.
fn made_for(dir: &Path, video: &Path) -> PathBuf {
    // FNV-1a, which gives the same number in every build.
    let hash = (video.as_os_str().as_encoded_bytes().iter())
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    dir.join(format!("{hash:016x}.png"))
}

/// The still is there, stands for `video`, and is not older than it.
fn is_fresh(still: &Path, video: &Path) -> bool {
    let changed = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    fs::read_link(still.with_extension(LINK)).is_ok_and(|to| to == video)
        && changed(still) >= changed(video)
        && changed(still).is_some()
}

fn make(player: &Path, video: &Path, still: &Path) -> io::Result<()> {
    fs::create_dir_all(still.parent().unwrap_or(still))?;
    // Made aside: a still is whole or not there.
    let part = still.with_extension(format!("{}.part", std::process::id()));
    let done = write_first_picture(player, video, &part)
        .and_then(|()| {
            let link = still.with_extension(LINK);
            match fs::remove_file(&link) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            std::os::unix::fs::symlink(video, link)
        })
        .and_then(|()| fs::rename(&part, still));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

fn write_first_picture(player: &Path, video: &Path, to: &Path) -> io::Result<()> {
    let out = Command::new(player)
        .arg("--first-picture")
        .arg(video)
        .stdin(Stdio::null())
        .stdout(fs::File::create(to)?)
        .stderr(Stdio::piped())
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let why = said.lines().last().unwrap_or_default();
    Err(io::Error::other(format!("{}: {why}", out.status)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pstr-still-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A player that writes `says`, or fails.
    fn player(dir: &Path, says: &str) -> PathBuf {
        let path = dir.join("player");
        fs::write(&path, format!("#!/bin/sh\n{says}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn a_made_still_stands_for_its_video_until_that_is_gone() {
        let dir = folder("made");
        let video = dir.join("a \"beach\".MOV");
        fs::write(&video, b"v").unwrap();
        let stills = dir.join("stills");
        let still = made_for(&stills, &video);
        assert!(!is_fresh(&still, &video));
        make(&player(&dir, "echo picture"), &video, &still).unwrap();
        assert_eq!(fs::read(&still).unwrap(), b"picture\n");
        assert!(is_fresh(&still, &video));
        let link = video_for(&still).expect("it stands for the video");
        assert_eq!(fs::canonicalize(link).unwrap(), video);

        forget_gone_in(&stills, None);
        assert!(still.exists());
        fs::remove_file(&video).unwrap();
        forget_gone_in(&stills, Some(&still));
        assert!(still.exists(), "the one in use stays");
        forget_gone_in(&stills, None);
        assert_eq!(fs::read_dir(&stills).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_leaves_nothing() {
        let dir = folder("bad");
        let video = dir.join("a.mp4");
        fs::write(&video, b"v").unwrap();
        let stills = dir.join("stills");
        let still = made_for(&stills, &video);
        let failing = player(&dir, "echo half; echo no video >&2; exit 1");
        let why = make(&failing, &video, &still).unwrap_err().to_string();
        assert!(why.contains("no video"), "{why}");
        assert_eq!(fs::read_dir(&stills).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_picture_beside_the_video_is_its_still() {
        let dir = folder("beside");
        let video = dir.join("beach.mp4");
        fs::write(&video, b"v").unwrap();
        assert_eq!(beside(&video), None);
        fs::write(dir.join("beach.jpg"), b"p").unwrap();
        assert_eq!(beside(&video), Some(dir.join("beach.jpg")));
        fs::remove_dir_all(&dir).unwrap();
    }
}
