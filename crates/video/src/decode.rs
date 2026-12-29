//! A video file as an endless row of pictures.
//!
//! The graphics card decodes (VA-API) and the pictures stay in its memory: what comes out is the
//! number of a surface and, once for each surface, the dmabuf behind it. Where the card cannot
//! decode the file, FFmpeg does it on the processor, if the caller allows that.
//!
//! The end of the file is no event for the caller: the decoder goes back to the start and the
//! times go on. It is drained first, so the last pictures are not lost.

use std::ffi::{CStr, CString};
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::raw::c_int;
use std::path::Path;
use std::ptr;
use std::rc::Rc;
use std::time::Duration;

use crate::ffi;

/// Pictures the player may hold beside those the decoder needs itself: one on each screen, one on
/// its way there, and the next one.
const HELD: c_int = 4;

/// A picture that lasts longer than this in a file is an error in its times.
const LONGEST: Duration = Duration::from_secs(10);

fn averror(e: c_int) -> c_int {
    -e
}

/// FFmpeg's AVERROR_EOF, a macro that bindgen cannot read.
const EOF: c_int = -(0x45 | (0x4f << 8) | (0x46 << 16) | (0x20 << 24));

fn message(what: &str, code: c_int) -> String {
    let mut text = [0 as std::os::raw::c_char; 128];
    // SAFETY: the buffer and its length belong together; the text always ends in a zero.
    let text = unsafe {
        ffi::av_strerror(code, text.as_mut_ptr(), text.len());
        CStr::from_ptr(text.as_ptr())
    };
    format!("{what}: {}", text.to_string_lossy())
}

fn check(what: &str, code: c_int) -> Result<c_int, String> {
    if code < 0 {
        Err(message(what, code))
    } else {
        Ok(code)
    }
}

/// How the numbers in a picture become colours, in the numbers of the video standards (H.273).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colours {
    pub matrix: u32,
    pub full_range: bool,
    pub primaries: u32,
    pub transfer: u32,
}

impl Colours {
    /// What the file says, and for what it leaves out what players agree on: BT.709 from 720
    /// lines, BT.601 below.
    fn new(matrix: u32, full_range: bool, primaries: u32, transfer: u32, height: u32) -> Colours {
        let unknown = |v: u32| matches!(v, 0 | 2 | 3);
        let hd = height >= 720;
        Colours {
            matrix: match matrix {
                m if unknown(m) => {
                    if hd {
                        1
                    } else {
                        6
                    }
                }
                m => m,
            },
            full_range,
            primaries: if unknown(primaries) {
                if hd { 1 } else { 6 }
            } else {
                primaries
            },
            transfer: if unknown(transfer) { 1 } else { transfer },
        }
    }
}

/// What the file holds and who decodes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Height of a pixel by its width, 1 for square ones.
    pub pixel_aspect: f64,
    pub codec: String,
    pub frames_per_second: f64,
    pub hardware: bool,
    pub colours: Colours,
}

/// Where a picture lies.
pub enum Memory {
    /// In a surface of the graphics card, by its number.
    Surface(u32),
    /// In the memory of this process.
    Here,
}

/// One picture. The decoder does not use its memory again until this is dropped.
pub struct Picture {
    frame: *mut ffi::AVFrame,
    /// Since the start of the first round, at the file's own speed.
    pub at: Duration,
    /// Its colours are plain RGB, whatever the file has.
    pub rgb: bool,
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: made by `av_frame_alloc`, and only this owns it.
        unsafe { ffi::av_frame_free(&mut self.frame) };
    }
}

/// The card's own unit for this makes RGB of its pictures, for a compositor that cannot be told how
/// the colours of a video are coded. The pictures stay on the card.
struct ToRgb {
    graph: *mut ffi::AVFilterGraph,
    from: *mut ffi::AVFilterContext,
    to: *mut ffi::AVFilterContext,
    /// The decoder's surfaces that it was made for.
    surfaces: *const u8,
}

impl Drop for ToRgb {
    fn drop(&mut self) {
        // SAFETY: made by FFmpeg, and only this owns it with all that is in it.
        unsafe { ffi::avfilter_graph_free(&mut self.graph) };
    }
}

impl ToRgb {
    /// For pictures like `frame`, which is in a surface.
    fn new(frame: &ffi::AVFrame) -> Result<ToRgb, String> {
        // Not every driver makes both.
        ToRgb::with(frame, c"format=bgr0:out_range=full")
            .or_else(|_| ToRgb::with(frame, c"format=bgra:out_range=full"))
    }

    fn with(frame: &ffi::AVFrame, format: &CStr) -> Result<ToRgb, String> {
        // SAFETY: every pointer comes from FFmpeg and is checked before use; the graph is freed
        // with `made`, and it owns its filters.
        unsafe {
            let graph = ffi::avfilter_graph_alloc();
            let mut made = ToRgb {
                graph,
                from: ptr::null_mut(),
                to: ptr::null_mut(),
                surfaces: surfaces(frame),
            };
            let add = |name: &CStr| {
                let filter = ffi::avfilter_get_by_name(name.as_ptr());
                let at = if filter.is_null() || graph.is_null() {
                    ptr::null_mut()
                } else {
                    ffi::avfilter_graph_alloc_filter(graph, filter, name.as_ptr())
                };
                if at.is_null() {
                    Err(format!("this FFmpeg has no {}", name.to_string_lossy()))
                } else {
                    Ok(at)
                }
            };
            let (from, scale, to) = (add(c"buffer")?, add(c"scale_vaapi")?, add(c"buffersink")?);
            let like = ffi::av_buffersrc_parameters_alloc();
            if like.is_null() {
                return Err("no memory".to_string());
            }
            (*like).format = frame.format;
            (*like).width = frame.width;
            (*like).height = frame.height;
            ((*like).time_base.num, (*like).time_base.den) = (1, 1000);
            (*like).hw_frames_ctx = frame.hw_frames_ctx;
            let set = ffi::av_buffersrc_parameters_set(from, like);
            ffi::av_free(like.cast());
            check("take the card's pictures", set)?;
            (*scale).extra_hw_frames = HELD;
            for (filter, how) in [(from, None), (scale, Some(format)), (to, None)] {
                let how = how.map_or(ptr::null(), CStr::as_ptr);
                check("set the colours up", ffi::avfilter_init_str(filter, how))?;
            }
            check("set the colours up", ffi::avfilter_link(from, 0, scale, 0))?;
            check("set the colours up", ffi::avfilter_link(scale, 0, to, 0))?;
            check(
                "set the colours up",
                ffi::avfilter_graph_config(graph, ptr::null_mut()),
            )?;
            (made.from, made.to) = (from, to);
            Ok(made)
        }
    }

    fn convert(&self, picture: Picture) -> Result<Picture, String> {
        // SAFETY: the filters live as long as self. The source takes over what the frame refers to.
        unsafe {
            let c = picture.colours();
            let f = &mut *picture.frame;
            // A guess where the file says nothing, which the card would make its own way.
            (f.colorspace, f.color_primaries, f.color_trc) = (c.matrix, c.primaries, c.transfer);
            check(
                "change the colours",
                ffi::av_buffersrc_add_frame(self.from, picture.frame),
            )?;
            let done = Picture {
                frame: ffi::av_frame_alloc(),
                at: picture.at,
                rgb: true,
            };
            check(
                "change the colours",
                ffi::av_buffersink_get_frame(self.to, done.frame),
            )?;
            Ok(done)
        }
    }
}

/// Says which set of surfaces `frame` is from.
fn surfaces(frame: &ffi::AVFrame) -> *const u8 {
    // SAFETY: null, or a reference that lives as long as the frame.
    unsafe { frame.hw_frames_ctx.as_ref() }.map_or(ptr::null(), |r| r.data)
}

/// The dmabuf behind a surface.
pub struct Dmabuf {
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: Vec<Plane>,
    pub width: u32,
    pub height: u32,
}

pub struct Plane {
    pub fd: Rc<OwnedFd>,
    pub offset: u32,
    pub stride: u32,
}

const fn fourcc(name: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*name)
}

pub const NV12: u32 = fourcc(b"NV12");
pub const P010: u32 = fourcc(b"P010");

impl Picture {
    pub fn memory(&self) -> Memory {
        // SAFETY: `frame` is valid as long as self. A VA-API frame has its surface in data[3].
        unsafe {
            if (*self.frame).format == ffi::AV_PIX_FMT_VAAPI as c_int {
                Memory::Surface((*self.frame).data[3] as usize as u32)
            } else {
                Memory::Here
            }
        }
    }

    /// Wait until the card has finished it. Asked for right before it is shown, a picture ahead of
    /// its time, so there is nothing to wait for.
    pub fn finish(&self) {
        let Memory::Surface(surface) = self.memory() else {
            return;
        };
        // SAFETY: a VA-API frame has a frames context, whose device is a VA-API device.
        unsafe {
            let frames = (*(*self.frame).hw_frames_ctx)
                .data
                .cast::<ffi::AVHWFramesContext>();
            let device = (*(*frames).device_ctx)
                .hwctx
                .cast::<ffi::AVVAAPIDeviceContext>();
            ffi::vaSyncSurface((*device).display, surface);
        }
    }

    /// The picture in RGB with an unused byte, as `XRGB8888`, in rows of `stride` bytes.
    pub fn rgb_into(&self, out: &mut [u8], stride: usize) -> Result<(), String> {
        // SAFETY: the frame is valid as long as self.
        let (w, h) = unsafe { ((*self.frame).width, (*self.frame).height) };
        if stride < w as usize * 4 || out.len() < stride * h as usize {
            return Err("no room for the picture".to_string());
        }
        // SAFETY: `out` holds the rows, which was just checked.
        unsafe { self.draw(ffi::AV_PIX_FMT_BGR0, w, out.as_mut_ptr(), stride as c_int) }
    }

    /// The picture as a PNG file. `pixel_aspect` as in [`Info`]: the picture gets square pixels.
    pub fn png(&self, pixel_aspect: f64) -> Result<Vec<u8>, String> {
        // SAFETY: every pointer comes from FFmpeg and is checked before use; all are freed on
        // every way out.
        unsafe {
            let mut frame = ffi::av_frame_alloc();
            let mut packet = ffi::av_packet_alloc();
            let codec = ffi::avcodec_find_encoder(ffi::AV_CODEC_ID_PNG);
            let mut encoder = ffi::avcodec_alloc_context3(codec);
            let made =
                if frame.is_null() || packet.is_null() || codec.is_null() || encoder.is_null() {
                    Err("this FFmpeg writes no PNG".to_string())
                } else {
                    self.encode(encoder, codec, frame, packet, pixel_aspect)
                };
            ffi::avcodec_free_context(&mut encoder);
            ffi::av_packet_free(&mut packet);
            ffi::av_frame_free(&mut frame);
            made
        }
    }

    /// # Safety
    /// The pointers are valid and of FFmpeg's making.
    unsafe fn encode(
        &self,
        encoder: *mut ffi::AVCodecContext,
        codec: *const ffi::AVCodec,
        frame: *mut ffi::AVFrame,
        packet: *mut ffi::AVPacket,
        pixel_aspect: f64,
    ) -> Result<Vec<u8>, String> {
        // SAFETY: as the caller promises.
        unsafe {
            let width = (f64::from((*self.frame).width) / pixel_aspect).round();
            let f = &mut *frame;
            f.width = width.clamp(1.0, 16384.0) as c_int;
            f.height = (*self.frame).height;
            f.format = ffi::AV_PIX_FMT_RGB24 as c_int;
            check("room for the picture", ffi::av_frame_get_buffer(frame, 0))?;
            self.draw(ffi::AV_PIX_FMT_RGB24, f.width, f.data[0], f.linesize[0])?;
            let c = &mut *encoder;
            (c.width, c.height, c.pix_fmt) = (f.width, f.height, ffi::AV_PIX_FMT_RGB24);
            (c.time_base.num, c.time_base.den) = (1, 1);
            // A 4K picture took seconds at the usual level.
            c.compression_level = 1;
            check(
                "start the PNG",
                ffi::avcodec_open2(encoder, codec, ptr::null_mut()),
            )?;
            check("write the PNG", ffi::avcodec_send_frame(encoder, frame))?;
            check(
                "write the PNG",
                ffi::avcodec_receive_packet(encoder, packet),
            )?;
            let p = &*packet;
            Ok(std::slice::from_raw_parts(p.data, p.size as usize).to_vec())
        }
    }

    /// The picture in the RGB format `to`, `width` pixels wide and as high as it is.
    ///
    /// # Safety
    /// `out` has room for its height in rows of `stride` bytes, and a row for its pixels.
    unsafe fn draw(
        &self,
        to: ffi::AVPixelFormat,
        width: c_int,
        out: *mut u8,
        stride: c_int,
    ) -> Result<(), String> {
        // SAFETY: the target is as the caller promises; the copy out of the card and the scaler
        // are freed on every way out.
        unsafe {
            let mut copy: *mut ffi::AVFrame = ptr::null_mut();
            let mut from = self.frame;
            if matches!(self.memory(), Memory::Surface(_)) {
                copy = ffi::av_frame_alloc();
                let done = ffi::av_hwframe_transfer_data(copy, self.frame, 0);
                if done < 0 {
                    ffi::av_frame_free(&mut copy);
                    return Err(message("copy the picture", done));
                }
                from = copy;
            }
            let f = &*from;
            let how = if width == f.width {
                ffi::SWS_POINT
            } else {
                ffi::SWS_BICUBIC
            };
            let scaler = ffi::sws_getContext(
                f.width,
                f.height,
                f.format as ffi::AVPixelFormat,
                width,
                f.height,
                to,
                how as c_int,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            let done = if scaler.is_null() {
                Err("a picture in an unknown format".to_string())
            } else {
                let c = self.colours();
                let matrix = ffi::sws_getCoefficients(c.matrix as c_int);
                let same = ffi::sws_getCoefficients(ffi::SWS_CS_DEFAULT as c_int);
                let full = c_int::from(c.full_range);
                let one = 1 << 16;
                ffi::sws_setColorspaceDetails(scaler, matrix, full, same, 1, 0, one, one);
                let rows = [out, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
                ffi::sws_scale(
                    scaler,
                    f.data.as_ptr().cast(),
                    f.linesize.as_ptr(),
                    0,
                    f.height,
                    rows.as_ptr(),
                    [stride, 0, 0, 0].as_ptr(),
                );
                ffi::sws_freeContext(scaler);
                Ok(())
            };
            ffi::av_frame_free(&mut copy);
            done
        }
    }

    fn colours(&self) -> Colours {
        // SAFETY: `frame` is valid as long as self.
        let f = unsafe { &*self.frame };
        Colours::new(
            f.colorspace,
            f.color_range == ffi::AVCOL_RANGE_JPEG,
            f.color_primaries,
            f.color_trc,
            f.height as u32,
        )
    }

    /// The dmabuf behind the surface. It stays the same for the life of the surface.
    pub fn dmabuf(&self) -> Result<Dmabuf, String> {
        // SAFETY: the mapped frame is freed at the end and its descriptor is only read before
        // that; the file descriptors in it are duplicated because freeing it closes them.
        unsafe {
            let mut map = ffi::av_frame_alloc();
            (*map).format = ffi::AV_PIX_FMT_DRM_PRIME as c_int;
            let done = ffi::av_hwframe_map(map, self.frame, ffi::AV_HWFRAME_MAP_READ as c_int);
            if done < 0 {
                ffi::av_frame_free(&mut map);
                return Err(message("export the picture", done));
            }
            let d = &*(*map).data[0].cast::<ffi::AVDRMFrameDescriptor>();
            let made = Dmabuf::read(d, (*self.frame).width as u32, (*self.frame).height as u32);
            ffi::av_frame_free(&mut map);
            made
        }
    }
}

impl Dmabuf {
    fn read(d: &ffi::AVDRMFrameDescriptor, width: u32, height: u32) -> Result<Dmabuf, String> {
        let objects = &d.objects[..d.nb_objects as usize];
        let fds = objects
            .iter()
            .map(|o| {
                // SAFETY: the descriptor's file descriptors are open while it is.
                unsafe { BorrowedFd::borrow_raw(o.fd) }
                    .try_clone_to_owned()
                    .map(Rc::new)
                    .map_err(|e| format!("keep the picture: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let layers = &d.layers[..d.nb_layers as usize];
        let fourcc = match layers {
            // The card's RGB has a byte that it may not fill: nothing of a video is see-through.
            [one] if one.format == fourcc(b"AR24") => fourcc(b"XR24"),
            [one] => one.format,
            // The brightness and the colour apart: 8 bits each, or 16.
            [y, _] if y.format == fourcc(b"R8  ") => NV12,
            [y, _] if y.format == fourcc(b"R16 ") => P010,
            _ => return Err(format!("a picture of {} layers", layers.len())),
        };
        let planes = layers
            .iter()
            .flat_map(|l| &l.planes[..l.nb_planes as usize])
            .map(|p| Plane {
                fd: fds[p.object_index as usize].clone(),
                offset: p.offset as u32,
                stride: p.pitch as u32,
            })
            .collect();
        Ok(Dmabuf {
            fourcc,
            modifier: objects.first().map_or(0, |o| o.format_modifier),
            planes,
            width,
            height,
        })
    }
}

/// Which processor may decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Hardware,
    /// The graphics card, or without one that can, this processor.
    Any,
}

pub struct Decoder {
    format: *mut ffi::AVFormatContext,
    codec: *mut ffi::AVCodecContext,
    packet: *mut ffi::AVPacket,
    stream: c_int,
    tick: f64,
    info: Info,
    /// Added to the times of this round.
    base: Duration,
    /// Where the round so far ends, on the same scale.
    end: Duration,
    /// The first time in the file: not every file starts at 0.
    first: Option<i64>,
    /// This round's file has been read to its end.
    drained: bool,
    /// Pictures of this round, to notice a file that has none.
    given: u64,
    /// [`Decoder::use_rgb`] was asked for.
    rgb: bool,
    to_rgb: Option<ToRgb>,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: each is null or was made by FFmpeg, and only this owns them.
        unsafe {
            ffi::av_packet_free(&mut self.packet);
            ffi::avcodec_free_context(&mut self.codec);
            ffi::avformat_close_input(&mut self.format);
        }
    }
}

/// Take the card's pictures; never fall back to others without a word.
unsafe extern "C" fn card_only(
    _: *mut ffi::AVCodecContext,
    mut offered: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    // SAFETY: FFmpeg passes a list that ends in AV_PIX_FMT_NONE.
    unsafe {
        while *offered != ffi::AV_PIX_FMT_NONE {
            if *offered == ffi::AV_PIX_FMT_VAAPI {
                return ffi::AV_PIX_FMT_VAAPI;
            }
            offered = offered.add(1);
        }
    }
    ffi::AV_PIX_FMT_NONE
}

/// FFmpeg's preferred AV1 decoder is one for the processor alone. Its own, `av1`, works only with a
/// graphics card.
fn pick(id: ffi::AVCodecID, card: bool) -> Option<*const ffi::AVCodec> {
    (card && id == ffi::AV_CODEC_ID_AV1).then_some(())?;
    // SAFETY: a constant name.
    let own = unsafe { ffi::avcodec_find_decoder_by_name(c"av1".as_ptr()) };
    (!own.is_null()).then_some(own)
}

impl Decoder {
    /// `card` is the render node of the graphics card that shows the pictures.
    pub fn open(file: &Path, card: Option<&Path>, who: Who) -> Result<Decoder, String> {
        // SAFETY: plain setting of a global level, before anything else of FFmpeg runs here.
        unsafe { ffi::av_log_set_level(ffi::AV_LOG_FATAL as c_int) };
        let hardware = match card {
            Some(card) => Decoder::open_with(file, Some(card)),
            None => Err("no graphics card".to_string()),
        };
        match (hardware, who) {
            (Err(why), Who::Any) => {
                log::info!("the graphics card does not decode this video ({why})");
                Decoder::open_with(file, None)
            }
            (result, _) => result,
        }
    }

    fn open_with(file: &Path, card: Option<&Path>) -> Result<Decoder, String> {
        use std::os::unix::ffi::OsStrExt;
        // `file:` keeps FFmpeg from reading a name such as `http:x` as an address.
        let mut url = b"file:".to_vec();
        url.extend(file.as_os_str().as_bytes());
        let url = CString::new(url).map_err(|_| "a zero in the name".to_string())?;
        let mut d = Decoder {
            format: ptr::null_mut(),
            codec: ptr::null_mut(),
            // SAFETY: no arguments; null is handled below.
            packet: unsafe { ffi::av_packet_alloc() },
            stream: 0,
            tick: 0.0,
            info: Info {
                width: 0,
                height: 0,
                pixel_aspect: 1.0,
                codec: String::new(),
                frames_per_second: 0.0,
                hardware: card.is_some(),
                colours: Colours::new(0, false, 0, 0, 0),
            },
            base: Duration::ZERO,
            end: Duration::ZERO,
            first: None,
            drained: false,
            given: 0,
            rgb: false,
            to_rgb: None,
        };
        // SAFETY: every pointer comes from FFmpeg and is checked before use; `d` frees what was
        // made when a step fails.
        unsafe {
            check(
                "open the file",
                ffi::avformat_open_input(&mut d.format, url.as_ptr(), ptr::null(), ptr::null_mut()),
            )?;
            check(
                "read the file",
                ffi::avformat_find_stream_info(d.format, ptr::null_mut()),
            )?;
            let mut codec: *const ffi::AVCodec = ptr::null();
            d.stream = check(
                "find a video in the file",
                ffi::av_find_best_stream(d.format, ffi::AVMEDIA_TYPE_VIDEO, -1, -1, &mut codec, 0),
            )?;
            let id = (*(**(*d.format).streams.add(d.stream as usize)).codecpar).codec_id;
            codec = pick(id, card.is_some()).unwrap_or(codec);
            // The sound and all else in the file is not even read.
            for i in 0..(*d.format).nb_streams as usize {
                if i != d.stream as usize {
                    (**(*d.format).streams.add(i)).discard = ffi::AVDISCARD_ALL;
                }
            }
            let stream = *(*d.format).streams.add(d.stream as usize);
            d.codec = ffi::avcodec_alloc_context3(codec);
            check(
                "set the decoder up",
                ffi::avcodec_parameters_to_context(d.codec, (*stream).codecpar),
            )?;
            let c = &mut *d.codec;
            c.pkt_timebase = (*stream).time_base;
            if let Some(card) = card {
                let node = CString::new(card.as_os_str().as_bytes())
                    .map_err(|_| "a zero in the card's name".to_string())?;
                let mut device = ptr::null_mut();
                check(
                    "open the graphics card",
                    ffi::av_hwdevice_ctx_create(
                        &mut device,
                        ffi::AV_HWDEVICE_TYPE_VAAPI,
                        node.as_ptr(),
                        ptr::null_mut(),
                        0,
                    ),
                )?;
                // The codec owns the reference from here.
                c.hw_device_ctx = device;
                c.get_format = Some(card_only);
                c.extra_hw_frames = HELD;
                c.thread_count = 1;
            } else {
                // Half the processors: enough for 4K, and the desktop keeps the rest.
                let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
                c.thread_count = (cores / 2).clamp(1, 4) as c_int;
            }
            check(
                "start the decoder",
                ffi::avcodec_open2(d.codec, codec, ptr::null_mut()),
            )?;
            let tb = (*stream).time_base;
            d.tick = f64::from(tb.num) / f64::from(tb.den.max(1));
            let rate = ffi::av_guess_frame_rate(d.format, stream, ptr::null_mut());
            d.info.frames_per_second = f64::from(rate.num) / f64::from(rate.den.max(1));
            d.info.codec = CStr::from_ptr(ffi::avcodec_get_name(id))
                .to_string_lossy()
                .into_owned();
        }
        Ok(d)
    }

    /// What is in the file. The size and the colours are those of the first picture, so this is
    /// complete after the first [`Decoder::next_picture`].
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Play on from `at`, a time that a picture had, in a decoder that was just opened.
    pub fn go_to(&mut self, at: Duration) -> Result<Picture, String> {
        let mut picture = self.next_picture()?;
        let length = self.length();
        let within = if length.is_zero() {
            at
        } else {
            Duration::from_nanos((at.as_nanos() % length.as_nanos()) as u64)
        };
        let to = self.first.unwrap_or(0) + (within.as_secs_f64() / self.tick) as i64;
        // SAFETY: the contexts live as long as self. A seek that fails leaves the file's start.
        unsafe {
            let how = ffi::AVSEEK_FLAG_BACKWARD as c_int;
            if ffi::av_seek_frame(self.format, self.stream, to, how) >= 0 {
                ffi::avcodec_flush_buffers(self.codec);
                self.drained = false;
                self.end = within;
                // The pictures between the last whole one and the wanted one are decoded only.
                for _ in 0..1000 {
                    self.end = self.end.max(within);
                    picture = self.next_picture()?;
                    if picture.at >= within {
                        break;
                    }
                }
            }
        }
        // From here the times go on from `at`.
        let ahead = at.saturating_sub(picture.at);
        self.base += ahead;
        self.end += ahead;
        picture.at += ahead;
        Ok(picture)
    }

    /// How long the file says it is.
    fn length(&self) -> Duration {
        // SAFETY: the contexts live as long as self.
        let (stream, file) = unsafe {
            let stream = *(*self.format).streams.add(self.stream as usize);
            ((*stream).duration, (*self.format).duration)
        };
        if stream > 0 {
            Duration::from_secs_f64(stream as f64 * self.tick)
        } else {
            Duration::from_micros(file.max(0) as u64)
        }
    }

    /// The next picture.
    pub fn next_picture(&mut self) -> Result<Picture, String> {
        // SAFETY: the contexts live as long as self, and the frame goes to a `Picture` at once.
        unsafe {
            let mut picture = Picture {
                frame: ffi::av_frame_alloc(),
                at: Duration::ZERO,
                rgb: false,
            };
            loop {
                let got = ffi::avcodec_receive_frame(self.codec, picture.frame);
                if got >= 0 {
                    self.given += 1;
                    picture.at = self.time_of(&*picture.frame);
                    self.look_at(&picture);
                    return self.coloured(picture);
                }
                if got == EOF {
                    self.start_again()?;
                } else if got == averror(libc::EAGAIN) {
                    self.feed()?;
                } else {
                    return Err(message("decode", got));
                }
            }
        }
    }

    /// From here on the card gives its pictures in RGB. `picture` is the last one before.
    pub fn use_rgb(&mut self, picture: Picture) -> Result<Picture, String> {
        self.rgb = true;
        self.coloured(picture)
    }

    fn coloured(&mut self, picture: Picture) -> Result<Picture, String> {
        if !self.rgb || !matches!(picture.memory(), Memory::Surface(_)) {
            return Ok(picture);
        }
        // SAFETY: the frame is valid as long as the picture.
        let frame = unsafe { &*picture.frame };
        let to_rgb = match self.to_rgb.take() {
            Some(t) if t.surfaces == surfaces(frame) => t,
            _ => ToRgb::new(frame)?,
        };
        self.to_rgb.insert(to_rgb).convert(picture)
    }

    /// Give the decoder the next piece of the file.
    fn feed(&mut self) -> Result<(), String> {
        // SAFETY: as in `next_picture`; the packet is emptied after each use.
        unsafe {
            loop {
                let read = ffi::av_read_frame(self.format, self.packet);
                if read < 0 {
                    // Also for a file that is cut off: what came before plays.
                    if self.drained {
                        return Err(message("read", read));
                    }
                    self.drained = true;
                    check("finish", ffi::avcodec_send_packet(self.codec, ptr::null()))?;
                    return Ok(());
                }
                if (*self.packet).stream_index != self.stream {
                    ffi::av_packet_unref(self.packet);
                    continue;
                }
                let sent = ffi::avcodec_send_packet(self.codec, self.packet);
                ffi::av_packet_unref(self.packet);
                // One bad piece is skipped, as every player does.
                if sent == averror(libc::ENOMEM) || sent == averror(libc::ENOSYS) {
                    return Err(message("decode", sent));
                }
                if sent < 0 {
                    log::debug!("{}", message("a piece of the video", sent));
                    if self.given == 0 && self.info.hardware {
                        return Err(message("decode", sent));
                    }
                }
                return Ok(());
            }
        }
    }

    fn start_again(&mut self) -> Result<(), String> {
        if self.given == 0 {
            return Err("no picture in the file".to_string());
        }
        // SAFETY: as in `next_picture`.
        unsafe {
            let to = self.first.unwrap_or(0);
            check(
                "go back to the start",
                ffi::av_seek_frame(
                    self.format,
                    self.stream,
                    to,
                    ffi::AVSEEK_FLAG_BACKWARD as c_int,
                ),
            )?;
            ffi::avcodec_flush_buffers(self.codec);
        }
        self.base = self.end;
        self.drained = false;
        self.given = 0;
        Ok(())
    }

    /// When the picture is due, and where the round ends if it is the last.
    fn time_of(&mut self, frame: &ffi::AVFrame) -> Duration {
        let usual = if self.info.frames_per_second > 0.1 {
            Duration::from_secs_f64(1.0 / self.info.frames_per_second)
        } else {
            Duration::from_millis(40)
        };
        let pts = frame.best_effort_timestamp;
        let at = if pts == i64::MIN {
            self.end
        } else {
            let first = *self.first.get_or_insert(pts);
            self.base + Duration::from_secs_f64((pts - first).max(0) as f64 * self.tick)
        };
        // Never back, never a long way ahead: a file with broken times still plays.
        let at = if at < self.end.saturating_sub(usual) || at > self.end + LONGEST {
            self.end
        } else {
            at
        };
        let lasts = Duration::from_secs_f64(frame.duration.max(0) as f64 * self.tick);
        self.end = at
            + if lasts.is_zero() || lasts > LONGEST {
                usual
            } else {
                lasts
            };
        at
    }

    fn look_at(&mut self, picture: &Picture) {
        // SAFETY: the frame is valid as long as the picture.
        let frame = unsafe { &*picture.frame };
        let sar = frame.sample_aspect_ratio;
        self.info.width = frame.width as u32;
        self.info.height = frame.height as u32;
        self.info.pixel_aspect = if sar.num > 0 && sar.den > 0 {
            f64::from(sar.den) / f64::from(sar.num)
        } else {
            1.0
        };
        self.info.colours = picture.colours();
    }
}
