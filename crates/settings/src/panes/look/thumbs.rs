//! The wallpapers' small pictures.

use std::path::{Path, PathBuf};

use gtk4::gdk;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;

/// Thumbnail size, in logical pixels. 16:9, four to a row in the card.
pub(super) const THUMB_W: i32 = 132;
/// Thumbnails shown until "Show all": one row, the picked one among them,
/// so Mode, Accent and Night light are on screen when the pane opens.
pub(super) const THUMBS_SHOWN: usize = 4;
pub(super) const THUMB_H: i32 = 74;

/// A decoded thumbnail's pixels, which is what crosses the thread boundary.
pub(super) struct Thumb {
    bytes: glib::Bytes,
    width: i32,
    height: i32,
    stride: usize,
    alpha: bool,
}

impl Thumb {
    pub(super) fn texture(&self) -> gdk::MemoryTexture {
        let format = if self.alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        };
        gdk::MemoryTexture::new(self.width, self.height, format, &self.bytes, self.stride)
    }
}

/// Decode `path` at twice the thumbnail size (for a 2x output), on whatever
/// thread this is called from.
pub(super) fn decode_thumb(path: &Path) -> Option<Thumb> {
    let pixbuf = Pixbuf::from_file_at_scale(path, THUMB_W * 2, THUMB_H * 2, true).ok()?;
    Some(Thumb {
        bytes: pixbuf.read_pixel_bytes(),
        width: pixbuf.width(),
        height: pixbuf.height(),
        stride: pixbuf.rowstride() as usize,
        alpha: pixbuf.has_alpha(),
    })
}

/// One thumbnail in the grid: the image it picks, the button, and the
/// mark that says the image stands for a video.
pub(super) struct ThumbEntry {
    pub(super) path: PathBuf,
    pub(super) button: gtk4::Button,
    pub(super) mark: gtk4::Label,
}
