//! The video's surfaces, one on each screen, and the buffers they show.
//!
//! The pictures go to the compositor as they lie in the graphics card's memory. All screens show
//! the same decoded picture.

use std::collections::{HashMap, HashSet};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_output::{self, WlOutput},
    wl_region::WlRegion,
    wl_registry::{self, WlRegistry},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::{self, WlSurface},
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::color_representation::v1::client::{
    wp_color_representation_manager_v1::{self as cr, WpColorRepresentationManagerV1},
    wp_color_representation_surface_v1::{self as crs, WpColorRepresentationSurfaceV1},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
pub use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::decode::{Colours, Info, Memory, Picture};
use crate::pace::{Beat, fill};

/// What the compositor calls the surfaces.
pub const NAMESPACE: &str = "posture-video";

/// Tells apart the surfaces of a decoder from those of the one before it, which start at the same
/// numbers.
pub type Generation = u32;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct BufferKey {
    screen: u32,
    generation: Generation,
    surface: u32,
}

struct Shown {
    buffer: WlBuffer,
    /// Kept while the compositor reads the buffer.
    picture: Option<Rc<Picture>>,
}

struct Screen {
    output: WlOutput,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    colours: Option<WpColorRepresentationSurfaceV1>,
    said: Option<Colours>,
    size: Option<(u32, u32)>,
    /// A new picture was committed, and the compositor has not asked for the next one. It does not
    /// ask while nothing of the surface can be seen.
    waits: bool,
    /// Something is on the surface.
    mapped: bool,
    /// The size of the picture on it.
    filled: Option<(u32, u32)>,
    period: Duration,
}

struct Globals {
    compositor: WlCompositor,
    layers: ZwlrLayerShellV1,
    viewporter: WpViewporter,
    shm: Option<WlShm>,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    colours: Option<WpColorRepresentationManagerV1>,
}

/// What the compositor said about dmabufs.
#[derive(Default)]
struct Feedback {
    device: Option<u64>,
    table: Vec<(u32, u64)>,
    formats: HashSet<(u32, u64)>,
}

pub struct State {
    globals: Globals,
    qh: QueueHandle<State>,
    layer: Layer,
    screens: HashMap<u32, Screen>,
    buffers: HashMap<BufferKey, Shown>,
    generation: Generation,
    feedback: Feedback,
    coefficients: HashSet<(u32, u32)>,
    pub beat: Beat,
    /// The surfaces are taken away (a black wallpaper).
    hidden: bool,
    /// The compositor does not take the card's pictures as they are.
    pub refused: bool,
}

pub struct Desktop {
    pub connection: Connection,
    queue: EventQueue<State>,
    pub state: State,
}

impl Desktop {
    pub fn connect(layer: Layer) -> Result<Desktop, String> {
        let connection = Connection::connect_to_env().map_err(|e| format!("no Wayland: {e}"))?;
        let (globals, mut queue) =
            registry_queue_init::<State>(&connection).map_err(|e| format!("Wayland: {e}"))?;
        let qh = queue.handle();
        let missing = |e| format!("the compositor lacks something the video needs: {e}");
        let bound = Globals {
            compositor: globals.bind(&qh, 4..=6, ()).map_err(missing)?,
            layers: globals.bind(&qh, 1..=4, ()).map_err(missing)?,
            viewporter: globals.bind(&qh, 1..=1, ()).map_err(missing)?,
            shm: globals.bind(&qh, 1..=1, ()).ok(),
            dmabuf: globals.bind(&qh, 4..=4, ()).ok(),
            colours: globals.bind(&qh, 1..=1, ()).ok(),
        };
        if let Some(dmabuf) = &bound.dmabuf {
            dmabuf.get_default_feedback(&qh, ());
        }
        let mut state = State {
            globals: bound,
            qh: qh.clone(),
            layer,
            screens: HashMap::new(),
            buffers: HashMap::new(),
            generation: 0,
            feedback: Feedback::default(),
            coefficients: HashSet::new(),
            beat: Beat::default(),
            hidden: false,
            refused: false,
        };
        state.first_screens(&globals);
        // The formats, then the size of each surface.
        for _ in 0..2 {
            queue
                .roundtrip(&mut state)
                .map_err(|e| format!("Wayland: {e}"))?;
        }
        Ok(Desktop {
            connection,
            queue,
            state,
        })
    }

    /// Hand over what was committed.
    pub fn send(&self) -> Result<(), String> {
        match self.connection.flush() {
            // The compositor does not read. It gets the rest later.
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
            done => done.map_err(|e| format!("the compositor is gone: {e}")),
        }
    }

    /// Take in what has arrived, and wait for more until `until` if `wait` is set. Returns whether
    /// `other` can be read.
    pub fn listen(&mut self, wait: Option<Duration>, other: Option<i32>) -> Result<bool, String> {
        let lost = |e: &dyn std::fmt::Display| format!("the compositor is gone: {e}");
        if self
            .queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| lost(&e))?
            > 0
        {
            self.send()?;
            return Ok(false);
        }
        self.send()?;
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(false);
        };
        let poll = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [
            poll(guard.connection_fd().as_raw_fd()),
            poll(other.unwrap_or(-1)),
        ];
        let limit = wait.map(|w| libc::timespec {
            tv_sec: w.as_secs() as libc::time_t,
            tv_nsec: w.subsec_nanos().into(),
        });
        // SAFETY: the array and the time outlive the call.
        let n = unsafe {
            libc::ppoll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                limit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                std::ptr::null(),
            )
        };
        if n > 0 && fds[0].revents != 0 {
            match guard.read() {
                // Less than a whole message has come.
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                done => drop(done.map_err(|e| lost(&e))?),
            }
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(|e| lost(&e))?;
        }
        Ok(n > 0 && fds[1].revents != 0)
    }
}

impl State {
    fn first_screens(&mut self, globals: &GlobalList) {
        let registry = globals.registry().clone();
        globals.contents().with_list(|list| {
            for g in list
                .iter()
                .filter(|g| g.interface == WlOutput::interface().name)
            {
                self.add_screen(&registry, g.name, g.version);
            }
        });
    }

    fn add_screen(&mut self, registry: &WlRegistry, name: u32, version: u32) {
        let qh = &self.qh;
        let output: WlOutput = registry.bind(name, version.min(4), qh, name);
        let surface = self.globals.compositor.create_surface(qh, name);
        // Clicks go to what is behind, the desktop.
        let nothing = self.globals.compositor.create_region(qh, ());
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        let layer = self.globals.layers.get_layer_surface(
            &surface,
            Some(&output),
            self.layer,
            NAMESPACE.into(),
            qh,
            name,
        );
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let viewport = self.globals.viewporter.get_viewport(&surface, qh, ());
        let colours = (self.globals.colours.as_ref()).map(|m| m.get_surface(&surface, qh, ()));
        surface.commit();
        self.screens.insert(
            name,
            Screen {
                output,
                surface,
                layer,
                viewport,
                colours,
                said: None,
                size: None,
                waits: false,
                mapped: false,
                filled: None,
                period: Duration::ZERO,
            },
        );
    }

    fn remove_screen(&mut self, name: u32) {
        let Some(s) = self.screens.remove(&name) else {
            return;
        };
        if let Some(c) = &s.colours {
            c.destroy();
        }
        s.viewport.destroy();
        s.layer.destroy();
        s.surface.destroy();
        if s.output.version() >= 3 {
            s.output.release();
        }
        self.buffers.retain(|key, shown| {
            let keep = key.screen != name;
            if !keep {
                shown.buffer.destroy();
            }
            keep
        });
        self.follow_fastest();
    }

    /// The pace is that of the fastest screen.
    fn follow_fastest(&mut self) {
        let fastest = self
            .screens
            .values()
            .map(|s| s.period)
            .filter(|p| !p.is_zero())
            .min();
        self.beat.set_period(fastest.unwrap_or_default());
    }

    /// The render node of the card the compositor draws with.
    pub fn card(&self) -> Option<PathBuf> {
        let device = self.feedback.device?;
        let (major, minor) = (libc::major(device), libc::minor(device));
        let nodes = std::fs::read_dir(format!("/sys/dev/char/{major}:{minor}/device/drm")).ok()?;
        nodes
            .filter_map(Result::ok)
            .map(|e| e.file_name())
            .find(|n| n.to_string_lossy().starts_with("renderD"))
            .map(|n| PathBuf::from("/dev/dri").join(n))
    }

    /// Whether the compositor takes this kind of buffer as it is.
    pub fn takes(&self, fourcc: u32, modifier: u64) -> bool {
        self.feedback.formats.contains(&(fourcc, modifier))
    }

    /// Whether any screen shows a surface that can take the next picture.
    pub fn wants_picture(&self) -> bool {
        !self.hidden && self.screens.values().any(|s| s.size.is_some() && !s.waits)
    }

    /// Whether a screen has no picture yet, or one at a size that it no longer has.
    pub fn has_empty_screen(&self) -> bool {
        let empty = |s: &Screen| s.size.is_some() && !s.waits && s.filled != s.size;
        !self.hidden && self.screens.values().any(empty)
    }

    pub fn screens(&self) -> usize {
        self.screens.len()
    }

    /// The pictures from here on come from another decoder.
    pub fn new_decoder(&mut self) {
        self.generation += 1;
        let now = self.generation;
        self.buffers.retain(|key, shown| {
            let keep = key.generation == now || shown.picture.is_some();
            if !keep {
                shown.buffer.destroy();
            }
            keep
        });
    }

    /// Put `picture` on every screen that has shown the one before. Returns on how many.
    pub fn show(&mut self, picture: &Rc<Picture>, info: &Info) -> Result<usize, String> {
        if self.hidden {
            return Ok(0);
        }
        let ready: Vec<u32> = self
            .screens
            .iter()
            .filter(|(_, s)| s.size.is_some() && !s.waits)
            .map(|(name, _)| *name)
            .collect();
        for name in &ready {
            let (buffer, colours) = self.buffer(*name, picture, info)?;
            self.attach(*name, &buffer, colours, info);
        }
        Ok(ready.len())
    }

    /// `colours` is `None` for a copy in RGB.
    fn attach(&mut self, name: u32, buffer: &WlBuffer, colours: Option<Colours>, info: &Info) {
        let representation = colours.and_then(|c| self.representation(c));
        let Some(s) = self.screens.get_mut(&name) else {
            return;
        };
        let Some(size) = s.size else { return };
        match (&s.colours, representation) {
            (Some(c), Some((matrix, range))) if s.said != colours => {
                c.set_coefficients_and_range(matrix, range);
                s.said = colours;
            }
            // A matrix that was said for video is an error with RGB.
            (Some(c), None) if s.said.is_some() => {
                c.destroy();
                s.colours = None;
            }
            _ => {}
        }
        let (x, y, w, h) = fill((info.width, info.height), info.pixel_aspect, size);
        s.viewport.set_source(x, y, w, h);
        s.viewport.set_destination(size.0 as i32, size.1 as i32);
        s.surface.attach(Some(buffer), 0, 0);
        s.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        s.surface.frame(&self.qh, name);
        s.surface.commit();
        s.waits = true;
        s.mapped = true;
        s.filled = Some(size);
    }

    /// Whether the compositor shows YUV with these colours as they are: it can be told, or they are
    /// what every driver takes YUV for that nobody says anything about.
    pub fn shows(&self, c: Colours) -> bool {
        self.representation(c).is_some() || (matches!(c.matrix, 5 | 6) && !c.full_range)
    }

    fn representation(&self, c: Colours) -> Option<(crs::Coefficients, crs::Range)> {
        let matrix = match c.matrix {
            1 => crs::Coefficients::Bt709,
            5 | 6 => crs::Coefficients::Bt601,
            7 => crs::Coefficients::Smpte240,
            9 => crs::Coefficients::Bt2020,
            _ => return None,
        };
        let range = if c.full_range {
            crs::Range::Full
        } else {
            crs::Range::Limited
        };
        self.coefficients
            .contains(&(matrix as u32, range as u32))
            .then_some((matrix, range))
    }

    fn buffer(
        &mut self,
        screen: u32,
        picture: &Rc<Picture>,
        info: &Info,
    ) -> Result<(WlBuffer, Option<Colours>), String> {
        let Memory::Surface(surface) = picture.memory() else {
            return Ok((self.copied(screen, picture, info)?, None));
        };
        let coded = (!picture.rgb).then_some(info.colours);
        let key = BufferKey {
            screen,
            generation: self.generation,
            surface,
        };
        if let Some(shown) = self.buffers.get_mut(&key) {
            shown.picture = Some(picture.clone());
            return Ok((shown.buffer.clone(), coded));
        }
        let d = picture.dmabuf()?;
        if !self.takes(d.fourcc, d.modifier) {
            if !std::mem::replace(&mut self.refused, true) {
                log::warn!(
                    "the compositor does not take {} with modifier {:#x}: each picture is copied",
                    String::from_utf8_lossy(&d.fourcc.to_le_bytes()),
                    d.modifier
                );
            }
            return Ok((self.copied(screen, picture, info)?, None));
        }
        let dmabuf = self.globals.dmabuf.as_ref().ok_or("no dmabufs")?;
        let params = dmabuf.create_params(&self.qh, ());
        for (i, p) in d.planes.iter().enumerate() {
            let (high, low) = ((d.modifier >> 32) as u32, d.modifier as u32);
            params.add(p.fd.as_fd(), i as u32, p.offset, p.stride, high, low);
        }
        let flags = zwp_linux_buffer_params_v1::Flags::empty();
        let (w, h) = (d.width as i32, d.height as i32);
        let buffer = params.create_immed(w, h, d.fourcc, flags, &self.qh, key);
        params.destroy();
        let shown = Shown {
            buffer: buffer.clone(),
            picture: Some(picture.clone()),
        };
        self.buffers.insert(key, shown);
        Ok((buffer, coded))
    }

    /// A copy in shared memory, in RGB: for a picture that the processor decoded, or a compositor
    /// that takes no video buffers.
    fn copied(
        &mut self,
        screen: u32,
        picture: &Rc<Picture>,
        info: &Info,
    ) -> Result<WlBuffer, String> {
        let shm = self.globals.shm.as_ref().ok_or("no shared memory")?;
        let (w, h) = (info.width as usize, info.height as usize);
        let (stride, len) = (w * 4, w * h * 4);
        // SAFETY: a new file that only this function maps, unmapped before it returns; the length
        // is that of the file.
        let fd = unsafe {
            let fd = libc::memfd_create(c"posture-video".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let access = libc::PROT_READ | libc::PROT_WRITE;
            let at = libc::mmap(
                std::ptr::null_mut(),
                len,
                access,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            );
            if at == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let done = picture.rgb_into(std::slice::from_raw_parts_mut(at.cast(), len), stride);
            libc::munmap(at, len);
            done?;
            fd
        };
        let pool = shm.create_pool(fd.as_fd(), len as i32, &self.qh, ());
        // No surface of the card has this number: the buffer goes when it is released.
        let key = BufferKey {
            screen,
            generation: 0,
            surface: 0,
        };
        let format = wl_shm::Format::Xrgb8888;
        let buffer =
            pool.create_buffer(0, w as i32, h as i32, stride as i32, format, &self.qh, key);
        pool.destroy();
        Ok(buffer)
    }

    /// Take the surfaces off the screens, or let the next picture put them back.
    pub fn hide(&mut self, hidden: bool) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        for s in self.screens.values_mut().filter(|s| s.mapped || !hidden) {
            if hidden {
                s.surface.attach(None, 0, 0);
                s.mapped = false;
                s.waits = false;
                s.size = None;
                s.filled = None;
            }
            // Without a buffer this asks for a new size, as the first commit does.
            s.surface.commit();
        }
    }
}

// ── What the compositor says ────────────────────────────────────────────

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.add_screen(registry, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => state.remove_screen(name),
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Mode {
            refresh,
            flags: WEnum::Value(flags),
            ..
        } = event
            && flags.contains(wl_output::Mode::Current)
            && let Some(s) = state.screens.get_mut(name)
        {
            s.period = if refresh > 0 {
                Duration::from_nanos(1_000_000_000_000 / refresh as u64)
            } else {
                Duration::ZERO
            };
            state.follow_fastest();
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u32> for State {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                if let Some(s) = state.screens.get_mut(name) {
                    s.size = (width > 0 && height > 0).then_some((width, height));
                    // The next picture has the new size, also when this one was not seen.
                    s.waits = false;
                }
            }
            // The screen goes, or the compositor wants the surface gone.
            zwlr_layer_surface_v1::Event::Closed => state.remove_screen(*name),
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wl_callback::Event::Done { callback_data } = event else {
            return;
        };
        if let Some(s) = state.screens.get_mut(name) {
            s.waits = false;
            let paces = s.period;
            if state
                .screens
                .values()
                .all(|o| o.period >= paces || o.period.is_zero())
            {
                state.beat.heard(near(callback_data, crate::now()));
            }
        }
    }
}

/// The compositor's time, milliseconds that wrap around, as one near `now`.
fn near(ms: u32, now: Duration) -> Duration {
    let age = (now.as_millis() as u32).wrapping_sub(ms);
    // Another clock, or a time that lies ahead: then now is the best guess.
    if age > 1000 {
        now
    } else {
        now - Duration::from_millis(age.into())
    }
}

impl Dispatch<WlBuffer, BufferKey> for State {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        key: &BufferKey,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wl_buffer::Event::Release = event else {
            return;
        };
        if key.generation != state.generation {
            state.buffers.remove(key);
            buffer.destroy();
        } else if let Some(shown) = state.buffers.get_mut(key) {
            shown.picture = None;
        }
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_linux_dmabuf_feedback_v1::Event;
        let feedback = &mut state.feedback;
        match event {
            Event::FormatTable { fd, size } => {
                feedback.table = read_table(&fd, size as usize).unwrap_or_default();
            }
            Event::MainDevice { device } => {
                feedback.device = device.as_slice().try_into().ok().map(u64::from_ne_bytes);
                feedback.formats.clear();
            }
            Event::TrancheFormats { indices } => {
                let (table, formats) = (&feedback.table, &mut feedback.formats);
                formats.extend(
                    indices
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .filter_map(|i| table.get(usize::from(u16::from_ne_bytes(*i))).copied()),
                );
            }
            _ => {}
        }
    }
}

/// The table's entries: a format, four bytes of nothing, and a modifier.
fn read_table(fd: &OwnedFd, size: usize) -> std::io::Result<Vec<(u32, u64)>> {
    // SAFETY: a private mapping, read before it is unmapped.
    let bytes = unsafe {
        let how = (libc::PROT_READ, libc::MAP_PRIVATE);
        let at = libc::mmap(std::ptr::null_mut(), size, how.0, how.1, fd.as_raw_fd(), 0);
        if at == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        let bytes = std::slice::from_raw_parts(at.cast::<u8>(), size).to_vec();
        libc::munmap(at, size);
        bytes
    };
    let word = |b: &[u8]| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
    Ok(bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|e| {
            let modifier = u64::from(word(&e[8..])) | (u64::from(word(&e[12..])) << 32);
            (word(e), modifier)
        })
        .collect())
}

impl Dispatch<WpColorRepresentationManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &WpColorRepresentationManagerV1,
        event: cr::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let cr::Event::SupportedCoefficientsAndRanges {
            coefficients: WEnum::Value(c),
            range: WEnum::Value(r),
        } = event
        {
            state.coefficients.insert((c as u32, r as u32));
        }
    }
}

impl Dispatch<WlSurface, u32> for State {
    fn event(
        _: &mut Self,
        _: &WlSurface,
        _: wl_surface::Event,
        _: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpColorRepresentationSurfaceV1);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
