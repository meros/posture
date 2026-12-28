//! The wallpapers' small pictures.

use std::path::PathBuf;

/// Thumbnail size, in logical pixels. 16:9, four to a row in the card.
pub(super) const THUMB_W: i32 = 132;
/// Thumbnails shown until "Show all": one row, the picked one among them,
/// so Mode, Accent and Night light are on screen when the pane opens.
pub(super) const THUMBS_SHOWN: usize = 4;
pub(super) const THUMB_H: i32 = 74;

/// One thumbnail in the grid: the image it picks, the button, and the
/// mark that says the image stands for a video.
pub(super) struct ThumbEntry {
    pub(super) path: PathBuf,
    pub(super) button: gtk4::Button,
    pub(super) mark: gtk4::Label,
}
