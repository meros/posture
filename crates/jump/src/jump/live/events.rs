//! What the compositor answers, kept until the worker reads it.

use std::time::Instant;

use wayland_client::protocol::{wl_buffer, wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

use crate::jump::gpu;

use super::source::{Constraints, Source};
use super::{FAILED_RETRY, GRACE, RESTART_MIN, STALL, STEADY_AFTER, Shown};

#[derive(Default)]
pub(super) struct State {
    pub(super) manager: Option<ExtImageCopyCaptureManagerV1>,
    pub(super) toplevel_sources: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    pub(super) output_sources: Option<ExtOutputImageCaptureSourceManagerV1>,
    /// Every output: its global's name, the proxy, and its connector once
    /// `wl_output` v4 sent it.
    pub(super) outputs: Vec<(u32, wl_output::WlOutput, Option<String>)>,
    pub(super) dmabuf: Option<ZwpLinuxDmabufV1>,
    pub(super) toplevels: Vec<(ExtForeignToplevelHandleV1, Option<String>)>,
    /// A toplevel was named or closed since the loop last looked.
    pub(super) toplevels_changed: bool,
    pub(super) sources: Vec<Source>,
    /// The next [`Source::key`].
    next: u64,
}

impl State {
    /// One source for every window the views show, and none for long that
    /// no view does.
    pub(super) fn follow(&mut self, views: &[Shown], now: Instant) {
        for v in views {
            if !self.sources.iter().any(|s| s.id == v.want.id) {
                let source = Source::new(v.want.id.clone(), self.next, now);
                self.next += 1;
                self.sources.push(source);
            }
        }
        self.sources.retain_mut(|s| {
            if views.iter().any(|v| v.want.id == s.id) {
                s.spare_since = None;
                return true;
            }
            let keep = now < *s.spare_since.get_or_insert(now) + GRACE;
            if !keep {
                s.stop();
            }
            keep
        });
    }

    /// The source an event is for: the one with `key`, while its capture is
    /// still the one of `generation`.
    fn current(&mut self, (key, generation): (u64, u32)) -> Option<&mut Source> {
        (self.sources.iter_mut())
            .find(|s| s.key == key && s.generation == generation && s.capture.is_some())
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let (name, interface, version) = match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => (name, interface, version),
            // An output unplugged: its sessions stop by themselves, and it
            // must not be captured again.
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(i) = state.outputs.iter().position(|(n, _, _)| *n == name) {
                    let (_, output, _) = state.outputs.remove(i);
                    output.release();
                }
                return;
            }
            _ => return,
        };
        match interface.as_str() {
            "ext_image_copy_capture_manager_v1" => {
                state.manager = Some(registry.bind(name, 1, qh, ()));
            }
            "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                state.toplevel_sources = Some(registry.bind(name, 1, qh, ()));
            }
            "ext_foreign_toplevel_list_v1" => {
                let _: ExtForeignToplevelListV1 = registry.bind(name, 1, qh, ());
            }
            "ext_output_image_capture_source_manager_v1" => {
                state.output_sources = Some(registry.bind(name, 1, qh, ()));
            }
            // Version 4 for `name`, the connector an output want names.
            "wl_output" if version >= 4 => {
                let output: wl_output::WlOutput = registry.bind(name, 4, qh, ());
                state.outputs.push((name, output, None));
            }
            // Version 3 has `create_immed`; the formats come from the
            // capture session, not from this global.
            "zwp_linux_dmabuf_v1" if version >= 3 => {
                state.dmabuf = Some(registry.bind(name, 3, qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, (u64, u32)> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        of: &(u64, u32),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let Some(s) = state.current(*of) else {
            return;
        };
        match event {
            Event::BufferSize { width, height } => s.pending_size = Some((width, height)),
            Event::DmabufDevice { device } => {
                s.pending_device = device
                    .get(..8)
                    .and_then(|b| b.try_into().ok())
                    .map(u64::from_ne_bytes);
            }
            Event::DmabufFormat { format, modifiers } => {
                let modifiers = modifiers
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| u64::from_ne_bytes(*b))
                    .collect();
                s.pending_dmabuf.push((format, modifiers));
            }
            Event::Done => {
                // Alpha over none (gpu::rank), so a translucent window keeps
                // its transparency where the compositor offers a format with it.
                let best = std::mem::take(&mut s.pending_dmabuf)
                    .into_iter()
                    .filter_map(|(f, m)| gpu::rank(f).map(|r| (r, f, m)))
                    .min_by_key(|(r, _, _)| *r);
                if let (Some((width, height)), Some(device), Some((_, fourcc, modifiers))) =
                    (s.pending_size, s.pending_device, best)
                {
                    let next = Constraints {
                        width,
                        height,
                        device,
                        fourcc,
                        modifiers,
                    };
                    // A resized window: the old buffer no longer fits. The
                    // loop builds a new one before the next frame. A frame
                    // in flight in the old one fails with
                    // `buffer_constraints` and is asked again.
                    if s.constraints.as_ref() != Some(&next) {
                        log::info!(
                            "jump: capture {}: buffer {width}x{height} {fourcc:#x}, {} modifiers",
                            s.id,
                            next.modifiers.len()
                        );
                        s.buffer = None;
                        s.no_buffer = None;
                        // The new one holds nothing yet.
                        s.complete = false;
                        s.ready = false;
                    }
                    s.constraints = Some(next);
                }
                s.pending_size = None;
                s.pending_device = None;
                s.pending_dmabuf.clear();
            }
            Event::Stopped => s.stopped(),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, (u64, u32)> for State {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        of: &(u64, u32),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::{Event, FailureReason};
        // Without one it is a late event: `release` destroyed the frame.
        let Some(s) = state.current(*of) else {
            return;
        };
        match event {
            Event::Ready => {
                frame.destroy();
                s.frame = None;
                s.ready = true;
                // One line per copy the compositor made, for dev/live-bench.sh.
                log::debug!(target: "posture::feed", "copy {}", s.id);
                s.frames = (s.frames + 1).min(STEADY_AFTER);
                let now = Instant::now();
                let last = s.came.replace(now);
                s.pace = (last.filter(|_| s.frames == STEADY_AFTER))
                    .map(|t| now.saturating_duration_since(t));
                // One that came by itself: the window draws, and the capture
                // hears of it.
                if s.frames > 1 {
                    s.stall = STALL;
                }
                s.reopens = 0;
                s.backoff = RESTART_MIN;
            }
            Event::Failed { reason } => {
                frame.destroy();
                s.frame = None;
                log::info!("jump: capture {}: frame failed: {reason:?}", s.id);
                match reason.into_result() {
                    // New constraints come before this; the `done` that
                    // closed them dropped the buffer.
                    Ok(FailureReason::BufferConstraints) => {}
                    Ok(FailureReason::Stopped) => s.stopped(),
                    // Nothing paces the next try but this: without it a
                    // copy that keeps failing is asked for in a tight loop.
                    _ => s.ask_at = Instant::now() + FAILED_RETRY,
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.toplevels.push((toplevel, None));
        }
    }

    wayland_client::event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                if let Some(slot) = state
                    .toplevels
                    .iter_mut()
                    .find(|(h, _)| h.id() == handle.id())
                {
                    slot.1 = Some(identifier);
                    state.toplevels_changed = true;
                }
            }
            // A closed toplevel is gone for good; its handle is only ours
            // to free.
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                state.toplevels.retain(|(h, _)| h.id() != handle.id());
                handle.destroy();
                state.toplevels_changed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(slot) = state
                .outputs
                .iter_mut()
                .find(|(_, o, _)| o.id() == output.id())
        {
            slot.2 = Some(name);
            state.toplevels_changed = true;
        }
    }
}

delegate_noop!(State: ignore ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ignore ExtImageCopyCaptureManagerV1);
delegate_noop!(State: ignore ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ignore ExtImageCaptureSourceV1);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
