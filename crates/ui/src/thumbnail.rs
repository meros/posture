//! Small copies of pictures, decoded off the main thread.
//!
//! A 4K picture is 33 MB as a texture and a hundred milliseconds or more to
//! decode, so a list of them is decoded at the size it is drawn. A `Pixbuf`
//! is not `Send`: a worker makes the [`Thumbnail`], and the main thread the
//! texture from it.

use std::path::Path;

use gtk4::gdk;
use gtk4::gdk_pixbuf::Pixbuf;

/// A decoded picture's pixels, which is what crosses the thread boundary.
pub struct Thumbnail {
    bytes: glib::Bytes,
    width: i32,
    height: i32,
    stride: usize,
    alpha: bool,
}

impl Thumbnail {
    /// The picture in the file at `path`, in its own proportions within
    /// `width` × `height` pixels.
    pub fn from_file(path: &Path, width: i32, height: i32) -> Option<Self> {
        Pixbuf::from_file_at_scale(path, width, height, true)
            .ok()
            .map(Self::new)
    }

    /// The same for an encoded picture (PNG, JPEG) in memory.
    pub fn from_encoded(bytes: &glib::Bytes, width: i32, height: i32) -> Option<Self> {
        let stream = gio::MemoryInputStream::from_bytes(bytes);
        Pixbuf::from_stream_at_scale(&stream, width, height, true, gio::Cancellable::NONE)
            .ok()
            .map(Self::new)
    }

    fn new(pixbuf: Pixbuf) -> Self {
        Self {
            bytes: pixbuf.read_pixel_bytes(),
            width: pixbuf.width(),
            height: pixbuf.height(),
            stride: pixbuf.rowstride() as usize,
            alpha: pixbuf.has_alpha(),
        }
    }

    pub fn texture(&self) -> gdk::MemoryTexture {
        let format = if self.alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        };
        gdk::MemoryTexture::new(self.width, self.height, format, &self.bytes, self.stride)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::gdk_pixbuf::Colorspace;

    #[test]
    fn an_encoded_picture_is_scaled_in_its_proportions_and_junk_is_none() {
        let full = Pixbuf::new(Colorspace::Rgb, true, 8, 400, 100).unwrap();
        full.fill(0xff00_00ff);
        let png = glib::Bytes::from_owned(full.save_to_bufferv("png", &[]).unwrap());
        let small = Thumbnail::from_encoded(&png, 128, 80).unwrap();
        assert_eq!((small.width, small.height, small.alpha), (128, 32, true));
        assert_eq!(small.bytes[..4], [255, 0, 0, 255]);

        let junk = glib::Bytes::from_static(b"not a picture");
        assert!(Thumbnail::from_encoded(&junk, 128, 80).is_none());
    }
}
