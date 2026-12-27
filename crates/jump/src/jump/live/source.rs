//! One window as the compositor sends it: its session, its buffer, and the
//! pictures made of each frame.

use std::rc::Rc;
use std::time::{Duration, Instant};

use wayland_client::QueueHandle;
use wayland_client::protocol::wl_buffer;
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

use crate::jump::gpu::{self, Gpu};

use super::events::State;
use super::{
    Crop, FIRST_FRAME, FIRST_FRAME_TRIES, Frame, GpuState, OUTPUT, RESTART_MIN, STALL, STALL_MAX,
    Shown, hush, next_backoff,
};

/// The pixels of `crop` in a `w` by `h` buffer, as x, y, width, height;
/// the whole buffer without one. At least one pixel each way.
pub(super) fn region(crop: Option<Crop>, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let Some((fx, fy, fw, fh)) = crop else {
        return (0, 0, w, h);
    };
    let (wf, hf) = (f64::from(w), f64::from(h));
    let x = ((fx * wf).round() as u32).min(w.saturating_sub(1));
    let y = ((fy * hf).round() as u32).min(h.saturating_sub(1));
    let rw = ((fw * wf).round() as u32).clamp(1, w - x);
    let rh = ((fh * hf).round() as u32).clamp(1, h - y);
    (x, y, rw, rh)
}

/// The size a `w` by `h` region is sent at to be drawn contained in a
/// `bw` by `bh` box, never larger than it is.
pub(in crate::jump) fn out_size(w: u32, h: u32, (bw, bh): (u32, u32)) -> (u32, u32) {
    let s = (f64::from(bw) / f64::from(w.max(1)))
        .min(f64::from(bh) / f64::from(h.max(1)))
        .min(1.0);
    let px = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
    (px(w), px(h))
}

/// What the compositor can copy a window into: its size, and the dmabuf
/// format the shader reads that it offered, on its device.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Constraints {
    pub(super) width: u32,
    pub(super) height: u32,
    /// The device number of sway's render node.
    pub(super) device: u64,
    pub(super) fourcc: u32,
    pub(super) modifiers: Vec<u64>,
}

/// What became of a view's frame.
pub(super) enum Sent {
    /// Sent, or nothing to send: it looks as the last one, or it failed,
    /// which is logged, and the next one tries again.
    Done,
    /// Every output buffer is still on screen; try the same picture again.
    Busy,
}

/// A window's dmabuf, which the compositor copies it into on the GPU.
pub(super) struct Buffer {
    pub(super) gpu: Rc<Gpu>,
    pub(super) capture: Option<gpu::CaptureBuffer>,
    pub(super) buffer: wl_buffer::WlBuffer,
}

impl Buffer {
    pub(super) fn new(
        gpu: Rc<Gpu>,
        dmabuf: &ZwpLinuxDmabufV1,
        c: &Constraints,
        qh: &QueueHandle<State>,
    ) -> Result<Buffer, String> {
        let capture = gpu.capture_buffer(c.width, c.height, c.fourcc, &c.modifiers)?;
        // The modifier decides the cost: a linear buffer took the shader
        // 2.2 ms a frame at 2x, Intel's Tile4 0.6 ms (gpu.rs, the bench).
        log::info!(
            "jump: capture dmabuf {}x{} {:#x} modifier {:#x}",
            c.width,
            c.height,
            c.fourcc,
            capture.modifier
        );
        let params = dmabuf.create_params(qh, ());
        for (plane, (fd, offset, stride)) in capture.planes().enumerate() {
            params.add(
                fd,
                plane as u32,
                offset,
                stride,
                (capture.modifier >> 32) as u32,
                capture.modifier as u32,
            );
        }
        let buffer = params.create_immed(
            c.width as i32,
            c.height as i32,
            c.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            qh,
            (),
        );
        params.destroy();
        Ok(Buffer {
            gpu,
            capture: Some(capture),
            buffer,
        })
    }

    pub(super) fn size(&self) -> (u32, u32) {
        self.capture
            .as_ref()
            .map_or((0, 0), |c| (c.width, c.height))
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        if let Some(capture) = self.capture.take() {
            self.gpu.release_capture(capture);
        }
    }
}

/// A window, or an output, that some view shows, and its capture.
pub(super) struct Source {
    pub(super) id: String,
    /// What its proxies' events carry, with `generation`.
    pub(super) key: u64,
    /// The capture source and session while it is captured; `None` until
    /// its toplevel is found, and again after it stopped.
    pub(super) capture: Option<(ExtImageCaptureSourceV1, ExtImageCopyCaptureSessionV1)>,
    /// Bumped whenever the capture is let go. Its session's and frames'
    /// events carry the number they were made under, and an event from an
    /// older one is ignored rather than landing on the new capture.
    pub(super) generation: u32,
    /// When the last view of it went; `None` while there is one.
    pub(super) spare_since: Option<Instant>,
    /// When to look for the toplevel again, while `capture` is `None`.
    pub(super) retry_at: Instant,
    /// The delay after the next failed try; back to the start on a frame.
    pub(super) backoff: Duration,
    /// That it was not found is in the journal.
    said_missing: bool,
    pub(super) pending_size: Option<(u32, u32)>,
    pub(super) pending_device: Option<u64>,
    /// Every dmabuf format offered in this round, with its modifiers.
    pub(super) pending_dmabuf: Vec<(u32, Vec<u64>)>,
    pub(super) constraints: Option<Constraints>,
    /// Why it has no buffer, once that was said; cleared by new constraints.
    pub(super) no_buffer: Option<String>,
    pub(super) buffer: Option<Buffer>,
    /// `buffer` holds a whole picture.
    pub(super) complete: bool,
    /// The copy in flight, if any. One at a time.
    pub(super) frame: Option<ExtImageCopyCaptureFrameV1>,
    /// Set when the copy in flight turned `ready`, until the loop takes it.
    pub(super) ready: bool,
    /// When the session was opened, for the first-frame deadline.
    opened: Instant,
    /// Copies since the session opened, to [`STEADY_AFTER`].
    pub(super) frames: u32,
    /// Sessions reopened in a row for want of a first frame.
    pub(super) reopens: u32,
    /// When the copy in flight was asked for.
    asked: Instant,
    /// Not before this: a failed copy is not asked again at once.
    pub(super) ask_at: Instant,
    /// How long that may go unanswered ([`STALL`]).
    pub(super) stall: Duration,
    /// When this session's last picture came, and how long after the one
    /// before it.
    pub(super) came: Option<Instant>,
    pub(super) pace: Option<Duration>,
}

impl Source {
    pub(super) fn new(id: String, key: u64, now: Instant) -> Source {
        Source {
            id,
            key,
            capture: None,
            generation: 0,
            spare_since: None,
            retry_at: now,
            backoff: RESTART_MIN,
            said_missing: false,
            pending_size: None,
            pending_device: None,
            pending_dmabuf: Vec::new(),
            constraints: None,
            no_buffer: None,
            buffer: None,
            complete: false,
            frame: None,
            ready: false,
            opened: now,
            frames: 0,
            reopens: 0,
            asked: now,
            ask_at: now,
            stall: STALL,
            came: None,
            pace: None,
        }
    }

    pub(super) fn open(
        &mut self,
        manager: &ExtImageCopyCaptureManagerV1,
        source: ExtImageCaptureSourceV1,
        qh: &QueueHandle<State>,
        now: Instant,
    ) {
        let session = manager.create_session(
            &source,
            ext_image_copy_capture_manager_v1::Options::empty(),
            qh,
            (self.key, self.generation),
        );
        self.capture = Some((source, session));
        self.opened = now;
        self.said_missing = false;
        log::info!("jump: capture {}: session open", self.id);
    }

    /// Its toplevel or output is not there. Nothing to try again until one
    /// comes, which the compositor says.
    pub(super) fn missing(&mut self, why: &str) {
        if !std::mem::replace(&mut self.said_missing, true) {
            log::info!("jump: capture {}: {why}", self.id);
        }
        self.retry_at = Instant::now() + STALL_MAX;
    }

    /// [`hush`], for a window. A screen is never out of its own sight.
    pub(super) fn hush(&self) -> Option<Duration> {
        hush(self.pace).filter(|_| !self.is_screen())
    }

    /// Whether it is an output, not a window.
    fn is_screen(&self) -> bool {
        self.id.starts_with(OUTPUT)
    }

    /// When the copy in flight counts as stuck. None in flight is this
    /// side's to end, not the compositor's.
    fn stuck_at(&self) -> Option<Instant> {
        self.frame.as_ref()?;
        if self.frames == 0 && self.reopens < FIRST_FRAME_TRIES {
            return Some(self.opened.max(self.asked) + FIRST_FRAME);
        }
        Some(self.asked + self.hush().unwrap_or(self.stall))
    }

    /// Make the capture anew when its frame has gone unanswered too long.
    pub(super) fn reopen_if_stuck(&mut self, now: Instant) {
        if self.stuck_at().is_none_or(|t| now < t) {
            return;
        }
        if self.frames == 0 {
            self.reopens += 1;
        }
        if self.hush().is_none() {
            self.stall = (self.stall * 2).min(STALL_MAX);
        }
        log::info!(
            "jump: capture {}: no frame for {:?}; reopen",
            self.id,
            now.saturating_duration_since(self.asked)
        );
        // What it showed stays: the views have it, and the new session's
        // first frame is not sent when it looks the same.
        self.release();
        self.retry_at = now;
    }

    /// When this has something to do without being told: open again, ask
    /// again, or find itself stuck.
    pub(super) fn next_try(&self, now: Instant) -> Option<Instant> {
        if self.capture.is_none() {
            return Some(self.retry_at);
        }
        let ask = (self.frame.is_none() && self.ask_at > now).then_some(self.ask_at);
        self.stuck_at().into_iter().chain(ask).min()
    }

    /// Whether a new picture came since the last call.
    pub(super) fn take_picture(&mut self) -> bool {
        let new = std::mem::take(&mut self.ready) && self.buffer.is_some();
        self.complete |= new;
        new
    }

    /// Average the captured picture to what `view` shows, and send it.
    pub(super) fn send(&self, view: &mut Shown) -> Sent {
        let Some((buffer, capture)) =
            (self.buffer.as_ref()).and_then(|b| Some((b, b.capture.as_ref()?)))
        else {
            return Sent::Done;
        };
        let cut = region(view.want.crop, capture.width, capture.height);
        let size = out_size(cut.2, cut.3, view.want.size);
        view.gpu.get_or_insert_with(|| buffer.gpu.clone());
        // A window is never in its own picture; a screen may be.
        let slack = if self.is_screen() {
            gpu::SCREEN_SLACK
        } else {
            0
        };
        match (buffer.gpu).downscale(capture, cut, size, slack, &mut view.out) {
            Ok(gpu::Drawn::Frame(buffer)) => {
                let frame = Frame {
                    id: self.id.clone(),
                    width: size.0,
                    height: size.1,
                    buffer,
                    view: view.number,
                    permits: vec![view.gate.take()],
                };
                // A closed receiver is swept up on the next pass.
                let _ = view.tx.try_send(frame);
                Sent::Done
            }
            Ok(gpu::Drawn::Same) => {
                log::debug!(target: "posture::feed", "same {}", self.id);
                Sent::Done
            }
            Ok(gpu::Drawn::Busy) => Sent::Busy,
            Err(e) => {
                log::info!("jump: capture {}: gpu frame: {e}", self.id);
                Sent::Done
            }
        }
    }

    /// Ask for the window's next picture, unless one is on its way.
    pub(super) fn ask(
        &mut self,
        gpu: &mut GpuState,
        dmabuf: &ZwpLinuxDmabufV1,
        qh: &QueueHandle<State>,
        now: Instant,
    ) {
        if self.frame.is_some() || now < self.ask_at {
            return;
        }
        let Some((_, session)) = &self.capture else {
            return;
        };
        if let Some(until) = gpu::refused_until() {
            self.ask_at = until;
            return;
        }
        if self.buffer.is_none() {
            let Some(c) = &self.constraints else {
                return;
            };
            if self.no_buffer.is_some() {
                return;
            }
            let made = match gpu.for_device(c.device) {
                Some(g) => Buffer::new(g, dmabuf, c, qh),
                None => Err("no gpu context on the compositor's device".into()),
            };
            match made {
                Ok(b) => self.buffer = Some(b),
                // Said once; the picture keeps its icon until the
                // compositor sends new constraints.
                Err(e) => {
                    log::info!("jump: capture {}: no frames: {e}", self.id);
                    self.no_buffer = Some(e);
                }
            }
        }
        let Some(buffer) = &self.buffer else {
            return;
        };
        let frame = session.create_frame(qh, (self.key, self.generation));
        let (width, height) = buffer.size();
        frame.attach_buffer(&buffer.buffer);
        frame.damage_buffer(0, 0, width as i32, height as i32);
        frame.capture();
        self.frame = Some(frame);
        self.asked = now;
    }

    /// End the capture, keeping the buffer it copies into.
    pub(super) fn stop(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        if let Some((source, session)) = self.capture.take() {
            session.destroy();
            source.destroy();
        }
    }

    /// Let go of the capture and everything made for it.
    pub(super) fn release(&mut self) {
        self.stop();
        self.buffer = None;
        self.complete = false;
        self.constraints = None;
        self.pending_size = None;
        self.pending_device = None;
        self.pending_dmabuf.clear();
        self.no_buffer = None;
        self.ready = false;
        self.frames = 0;
        self.came = None;
        self.pace = None;
        self.generation = self.generation.wrapping_add(1);
    }

    /// The compositor stopped the capture: the window closed, or it let go
    /// of what it captured from. Try again after the delay; a window that
    /// is still there, or back under the same identifier, picks up.
    pub(super) fn stopped(&mut self) {
        log::info!(
            "jump: capture {}: stopped by the compositor; again in {:?}",
            self.id,
            self.backoff
        );
        self.release();
        self.retry_at = Instant::now() + self.backoff;
        self.backoff = next_backoff(self.backoff);
    }
}
