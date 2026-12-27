//! Live window pixels, over `ext-image-copy-capture-v1`: one worker for the
//! whole process, one capture for each window.
//!
//! A picture is a [`View`]: a window, or a piece of it, at the size it is
//! drawn. However many views a window has, and at whatever sizes, the
//! compositor copies it once per picture it draws, into one dmabuf, and the
//! worker averages that into each view's own small dmabuf, which GTK draws
//! one pixel to one (`gpu.rs`). Frames never touch the CPU.
//!
//! What is on screen plays at full speed, whatever its size. What saves work
//! is that nothing is done twice or for nobody:
//!
//! - The compositor answers a capture only when the window has drawn, so an
//!   idle window costs its first frame.
//! - A frame is asked for only when a picture has painted an earlier one
//!   (`pace.rs`). The screen's refresh is the most there is, and a picture
//!   nobody sees asks for nothing.
//! - A frame that looks as the last one did is not sent (`gpu::Drawn::Same`).
//! - Nothing here ticks. The worker sleeps on the compositor's socket and on
//!   a bell that the main thread rings; it wakes by itself only to try again
//!   what failed. It ends [`LINGER`] after the last view, and its connection
//!   and its GPU context with it.
//!
//! It is one thread with its own Wayland connection for the reason
//! `screenshot::capture` gives: the toplevel handles a capture source needs
//! only exist on the connection that bound the list.
//!
//! There is no CPU path. A window the compositor offers no dmabuf for, or a
//! session without a GPU context, gets no frames, and its picture keeps the
//! app icon it starts with (`card.rs`); the journal says why. A screenshot,
//! which wants the pixels in memory, is taken by `screenshot::capture`.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use wayland_client::protocol::wl_output;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;

use super::gpu::{self, Gpu, GpuFrame};
use super::pace::{Bell, Gate, Permit};

mod events;
mod source;
#[cfg(test)]
mod tests;

use events::State;
use source::Sent;
// For the tests of `gpu.rs`.
#[cfg(test)]
pub(super) use source::out_size;

/// One view's frame, averaged to the size its picture is drawn at.
pub struct Frame {
    /// The `foreign_toplevel_identifier` the compositor reports for the
    /// window.
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub buffer: GpuFrame,
    /// The [`View::number`] it is for.
    pub view: u64,
    /// Held until it is painted (`pace.rs`); more than one when frames were
    /// skipped on the way to the picture.
    pub permits: Vec<Permit>,
}

/// A piece of a window, as fractions of it: x, y, width, height in 0..=1.
pub type Crop = (f64, f64, f64, f64);

/// What a [`Want`]'s `id` starts with when it names a whole output by its
/// connector (`output:eDP-1`) instead of a window: the Displays tab's
/// pictures of each screen. Everything after the worker (the feed, the
/// pictures, the last-frame cache) keys by the id and needs no other case.
pub const OUTPUT: &str = "output:";

/// The [`Want`] id of output `connector`.
pub fn output_id(connector: &str) -> String {
    format!("{OUTPUT}{connector}")
}

/// One window, or one output (`output_id`), as one view shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    /// The `foreign_toplevel_identifier` the compositor reports for the
    /// window.
    pub id: String,
    /// Only this piece of it, cut from the full buffer before scaling, so a
    /// small piece stays as sharp as the window is.
    pub crop: Option<Crop>,
    /// The box its picture is drawn in, in device pixels. The frame is
    /// that box's size where the window's shape fills it, and contained in
    /// it otherwise, never larger than the window: GTK then draws it one
    /// pixel to one.
    pub size: (u32, u32),
}

/// A picture that is kept live: dropping it stops its frames.
///
/// The worker outlives what goes wrong under it. A window whose session
/// stops (it closed, or the compositor replaced its capture) is asked for
/// again with a growing delay, and found again when it comes back under the
/// same identifier; a lost connection is made again the same way. A picture
/// therefore never freezes because its capture died: it freezes only while
/// its window draws nothing.
pub struct View {
    number: u64,
}

impl View {
    /// Send every picture `want`'s window draws to `tx`, the first one at
    /// once, for as long as the ones before are painted.
    pub fn start(want: Want, tx: async_channel::Sender<Frame>) -> View {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        order(Order::Show { number, want, tx });
        View { number }
    }

    /// What its frames carry as [`Frame::view`].
    pub fn number(&self) -> u64 {
        self.number
    }
}

impl Drop for View {
    fn drop(&mut self) {
        order(Order::Forget(self.number));
    }
}

/// Several views with one receiver, for a card that has its own pictures.
pub struct Stream {
    _views: Vec<View>,
}

impl Stream {
    /// Every window of `wants`, each cut as it asks, until dropped.
    pub fn start_wants(wants: Vec<Want>, tx: async_channel::Sender<Frame>) -> Stream {
        Stream {
            _views: (wants.into_iter())
                .map(|want| View::start(want, tx.clone()))
                .collect(),
        }
    }
}

// ── The way to the worker ───────────────────────────────────────────────

enum Order {
    Show {
        number: u64,
        want: Want,
        tx: async_channel::Sender<Frame>,
    },
    Forget(u64),
}

struct Link {
    orders: mpsc::Sender<Order>,
    bell: Arc<Bell>,
}

/// The running worker, if one runs.
static WORKER: Mutex<Option<Link>> = Mutex::new(None);

/// Hand `order` to the worker, started for the first view.
fn order(order: Order) {
    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    if worker.is_none() {
        if matches!(order, Order::Forget(_)) {
            return;
        }
        *worker = start_worker();
    }
    let Some(link) = &*worker else { return };
    match link.orders.send(order) {
        Ok(()) => link.bell.ring(),
        // It panicked. The next view starts another; the ones it had are
        // still pictures, which keep their last frame.
        Err(_) => {
            log::warn!("jump: the capture worker is gone");
            *worker = None;
        }
    }
}

fn start_worker() -> Option<Link> {
    let bell = Bell::new()
        .map_err(|e| log::warn!("jump: live capture bell: {e}"))
        .ok()?;
    let (orders, taken) = mpsc::channel();
    let ring = bell.clone();
    std::thread::Builder::new()
        .name("jump-live".into())
        .spawn(move || work(&taken, &ring))
        .map_err(|e| log::warn!("jump: live capture thread: {e}"))
        .ok()?;
    Some(Link { orders, bell })
}

/// How long the worker waits for another view before it ends. A panel
/// opened again within it has its first frame without a new connection and
/// GPU context.
const LINGER: Duration = Duration::from_secs(10);
/// How long a window stays captured without a view: a list rebuilt on a
/// keystroke lets its views go and starts them again at once.
const GRACE: Duration = Duration::from_millis(500);
/// The first delay before a stopped window, or a lost connection, is tried
/// again, and the longest one: each failure in a row doubles it.
const RESTART_MIN: Duration = Duration::from_millis(100);
const RESTART_MAX: Duration = Duration::from_secs(5);
/// How long a frame goes unanswered before the capture is made anew. Sway
/// answers a frame only on new damage, and has been seen to stop answering
/// one for a window that went on drawing. A new session gets the window's
/// current frame at once, so one that was stuck catches up. A window that
/// was only idle has then cost one frame, so each time that is all that
/// came the wait doubles, to the longest.
const STALL: Duration = Duration::from_secs(10);
const STALL_MAX: Duration = Duration::from_secs(600);
/// A window that drew at least this often was drawing steadily, and one that
/// then falls silent for this long is looked at again at once ([`hush`]).
///
/// Sway answers a copy only when the window draws, and a window out of sight
/// is told to draw only by a copy that is answered. A video whose workspace
/// is left in the middle of a refresh waits for a word that never comes; the
/// first copy of a new session is always answered, and breaks the tie. One
/// that only paused has cost that one copy.
const STEADY: Duration = Duration::from_millis(100);
/// Pictures one session must have brought before their pace counts. The
/// first few of a new one may come close together for a window at rest, and
/// that window must not be looked at again and again.
const STEADY_AFTER: u32 = 5;

/// How long a new session may take to send its first frame. Sway answers a
/// new session at once, so a longer wait means the window was not asked to
/// draw (seen on a hidden workspace: 10 s of nothing, and the window drew
/// again the moment the session was reopened). The session is reopened
/// instead of waited on, up to [`FIRST_FRAME_TRIES`] times in a row.
const FIRST_FRAME: Duration = Duration::from_millis(1500);
const FIRST_FRAME_TRIES: u32 = 6;
/// How soon a frame that found every output buffer on screen tries again:
/// GTK lets one go after its next render, well within a refresh.
const SLOT_RETRY: Duration = Duration::from_millis(4);
/// How long after a failed copy the next one is asked for.
const FAILED_RETRY: Duration = Duration::from_millis(100);

/// How long a window that drew `pace` apart may be silent before that is
/// looked at. `None` for one that draws now and then, whose silence is
/// nothing special.
fn hush(pace: Option<Duration>) -> Option<Duration> {
    pace.filter(|p| *p <= STEADY).map(|p| (p * 3).max(STEADY))
}

/// The delay after `d` when the retry after `d` failed too.
fn next_backoff(d: Duration) -> Duration {
    (d * 2).clamp(RESTART_MIN, RESTART_MAX)
}

/// The worker's GPU context, if it has one.
enum GpuState {
    /// The context could not be made.
    Off,
    /// Not needed yet.
    Untried,
    On(Rc<Gpu>),
}

impl GpuState {
    /// The context for the compositor's dmabuf device `dev`, made on first
    /// use.
    fn for_device(&mut self, dev: u64) -> Option<Rc<Gpu>> {
        if matches!(self, GpuState::Untried) {
            *self = match Gpu::open(dev) {
                Ok(g) => GpuState::On(Rc::new(g)),
                Err(e) => {
                    log::info!("jump: no gpu frames: {e}");
                    GpuState::Off
                }
            };
        }
        match self {
            GpuState::On(g) if g.serves(dev) => Some(g.clone()),
            _ => None,
        }
    }
}

// ── The worker ──────────────────────────────────────────────────────────

/// A view, on the worker's side.
struct Shown {
    number: u64,
    want: Want,
    tx: async_channel::Sender<Frame>,
    gate: Arc<Gate>,
    /// The buffers its frames are averaged into, and the context they are
    /// of, from its first frame on.
    out: gpu::Pool,
    gpu: Option<Rc<Gpu>>,
    /// The window's captured picture is newer than what this view was sent.
    behind: bool,
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Some(gpu) = &self.gpu {
            gpu.release_pool(&mut self.out);
        }
    }
}

/// What the worker keeps while connections come and go.
struct Desk<'a> {
    orders: &'a mpsc::Receiver<Order>,
    bell: &'a Arc<Bell>,
    views: Vec<Shown>,
    /// When the last view went; `None` while there is one.
    empty_since: Option<Instant>,
}

impl Desk<'_> {
    /// Take what the main thread asked for since the last pass.
    fn take_orders(&mut self) {
        self.bell.hush();
        while let Ok(order) = self.orders.try_recv() {
            match order {
                Order::Show { number, want, tx } => self.views.push(Shown {
                    number,
                    want,
                    tx,
                    gate: Gate::new(self.bell.clone()),
                    out: gpu::Pool::default(),
                    gpu: None,
                    behind: true,
                }),
                Order::Forget(number) => self.views.retain(|v| v.number != number),
            }
        }
        self.views.retain(|v| !v.tx.is_closed());
        if self.views.is_empty() {
            self.empty_since.get_or_insert_with(Instant::now);
        } else {
            self.empty_since = None;
        }
    }

    /// When the worker ends, if no view comes.
    fn ends(&self) -> Option<Instant> {
        self.empty_since.map(|t| t + LINGER)
    }

    /// End the worker, unless a view was ordered this instant.
    fn end(&mut self) -> bool {
        let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
        self.take_orders();
        if self.views.is_empty() {
            *worker = None;
        }
        self.views.is_empty()
    }
}

fn work(orders: &mpsc::Receiver<Order>, bell: &Arc<Bell>) {
    log::info!("jump: capture worker start");
    let mut desk = Desk {
        orders,
        bell,
        views: Vec::new(),
        empty_since: None,
    };
    // Made on the first dmabuf device the compositor names, and kept across
    // reconnects: the context belongs to this thread.
    let mut gpu = GpuState::Untried;
    let mut backoff = RESTART_MIN;
    loop {
        let started = Instant::now();
        match run(&mut desk, &mut gpu) {
            Ok(()) => break,
            // Every time: the backoff below spaces them out to one in 5 s at
            // most, and a picture that froze needs the reason in the journal.
            Err(e) => log::info!("jump: capture: {e}; again in {backoff:?}"),
        }
        if started.elapsed() > Duration::from_secs(10) {
            backoff = RESTART_MIN;
        }
        let until = Instant::now() + backoff;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            wait(bell.fd(), None, Some(left));
            desk.take_orders();
        }
        backoff = next_backoff(backoff);
        if desk.views.is_empty() && desk.end() {
            break;
        }
    }
    log::info!("jump: capture worker end");
}

/// Serve the desk's views over one connection, until there are none left to
/// serve or the connection fails.
fn run(desk: &mut Desk, gpu: &mut GpuState) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect: {e}"))?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());

    let mut state = State::default();
    // The first round trip brings the globals, the second the toplevels'
    // `identifier` events.
    for _ in 0..2 {
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("wayland roundtrip: {e}"))?;
    }
    let globals = Globals {
        manager: state
            .manager
            .clone()
            .ok_or("compositor does not advertise ext-image-copy-capture-v1")?,
        // Each kind of source is needed only by the views of that kind; one
        // the compositor lacks leaves those without frames, said once.
        toplevel_sources: state.toplevel_sources.clone(),
        output_sources: state.output_sources.clone(),
        dmabuf: state
            .dmabuf
            .clone()
            .ok_or("compositor does not advertise zwp_linux_dmabuf_v1 3")?,
    };

    let result = loop {
        desk.take_orders();
        let now = Instant::now();
        state.follow(&desk.views, now);
        // Nothing left to do by itself: the socket and the bell say when.
        let mut wake: Option<Instant> = None;
        let mut by = |t: Instant| wake = Some(wake.map_or(t, |w| w.min(t)));
        if let Some(end) = desk.ends() {
            if now >= end && desk.end() {
                break Ok(());
            }
            by(end);
        }
        // A toplevel came or went since the last pass: a window waiting for
        // its identifier looks again now instead of after its delay.
        let toplevels_changed = std::mem::take(&mut state.toplevels_changed);
        let (toplevels, outputs) = (&state.toplevels, &state.outputs);
        for s in &mut state.sources {
            if let Some(since) = s.spare_since {
                by(since + GRACE);
            }
            if s.capture.is_none() && (now >= s.retry_at || toplevels_changed) {
                match globals.source(&s.id, toplevels, outputs, &qh) {
                    Ok(source) => s.open(&globals.manager, source, &qh, now),
                    Err(why) => s.missing(why),
                }
            }
            s.reopen_if_stuck(now);
            if s.take_picture() {
                for v in desk.views.iter_mut().filter(|v| v.want.id == s.id) {
                    v.behind = true;
                }
            }
            let mut wanted = false;
            for v in desk.views.iter_mut().filter(|v| v.want.id == s.id) {
                if v.behind && s.complete && v.gate.open() {
                    match s.send(v) {
                        Sent::Done => v.behind = false,
                        // Every output buffer is still GTK's. The picture
                        // stays in the capture buffer and goes out when one
                        // is free.
                        Sent::Busy => by(now + SLOT_RETRY),
                    }
                }
                // A view that has not painted what it was sent asks for no
                // more; its gate rings when it has.
                wanted |= (!v.behind || !s.complete) && v.gate.open();
            }
            if wanted {
                s.ask(gpu, &globals.dmabuf, &qh, now);
            }
            if let Some(at) = s.next_try(now) {
                by(at);
            }
        }
        let timeout = wake.map(|w| w.saturating_duration_since(Instant::now()));
        if let Err(e) = dispatch(&conn, &mut queue, &mut state, desk.bell, timeout) {
            break Err(e);
        }
    };

    // The captures first, and the compositor's word that it has let go of
    // them: a copy it still had to start would find the buffer freed under
    // it, or keep it busy (`Gpu::release_capture`).
    let mut sources = std::mem::take(&mut state.sources);
    for s in &mut sources {
        s.stop();
    }
    if result.is_ok() {
        let _ = queue.roundtrip(&mut state);
    }
    drop(sources);
    let _ = conn.flush();
    result
}

/// What a capture is made from.
struct Globals {
    manager: ExtImageCopyCaptureManagerV1,
    toplevel_sources: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    output_sources: Option<ExtOutputImageCaptureSourceManagerV1>,
    dmabuf: ZwpLinuxDmabufV1,
}

impl Globals {
    fn source(
        &self,
        id: &str,
        toplevels: &[(ExtForeignToplevelHandleV1, Option<String>)],
        outputs: &[(u32, wl_output::WlOutput, Option<String>)],
        qh: &QueueHandle<State>,
    ) -> Result<ExtImageCaptureSourceV1, &'static str> {
        if let Some(connector) = id.strip_prefix(OUTPUT) {
            let sources = (self.output_sources.as_ref())
                .ok_or("compositor does not advertise ext-output-image-capture-source-v1")?;
            let (_, output, _) = (outputs.iter())
                .find(|(_, _, name)| name.as_deref() == Some(connector))
                .ok_or("no such output yet")?;
            return Ok(sources.create_source(output, qh, ()));
        }
        let sources = self
            .toplevel_sources
            .as_ref()
            .ok_or("compositor does not advertise ext-foreign-toplevel-image-capture-source-v1")?;
        let (handle, _) = (toplevels.iter())
            .find(|(_, ident)| ident.as_deref() == Some(id))
            .ok_or("no such window yet")?;
        Ok(sources.create_source(handle, qh, ()))
    }
}

/// Flush, then read and dispatch what comes until the bell rings or
/// `timeout` has gone; without one, for as long as it takes.
fn dispatch(
    conn: &Connection,
    queue: &mut wayland_client::EventQueue<State>,
    state: &mut State,
    bell: &Bell,
    timeout: Option<Duration>,
) -> Result<(), String> {
    let failed = |e| format!("wayland dispatch: {e}");
    let had = queue.dispatch_pending(state).map_err(failed)?;
    conn.flush().map_err(|e| format!("wayland flush: {e}"))?;
    // What was already here may be what the caller waits for.
    if had > 0 {
        return Ok(());
    }
    let Some(guard) = conn.prepare_read() else {
        return Ok(());
    };
    let fd = std::os::fd::AsRawFd::as_raw_fd(&guard.connection_fd());
    if wait(bell.fd(), Some(fd), timeout) {
        guard.read().map_err(|e| format!("wayland read: {e}"))?;
        queue.dispatch_pending(state).map_err(failed)?;
    }
    Ok(())
}

/// Sleep until the bell or the socket has something, or `timeout` has gone.
/// Whether the socket has.
fn wait(bell: i32, socket: Option<i32>, timeout: Option<Duration>) -> bool {
    let fd = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // A negative descriptor is passed over.
    let mut fds = [fd(socket.unwrap_or(-1)), fd(bell)];
    // Rounded up: a wake just before the time would only sleep again.
    let millis = timeout.map_or(-1, |t| {
        t.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32
    });
    // SAFETY: two initialised pollfds, for the length of the call.
    let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) };
    // Interrupted reads as nothing: the caller looks again.
    n > 0 && fds[0].revents != 0
}

#[cfg(test)]
mod session {
    //! Against the real session. Ignored: needs a compositor.
    //!
    //! `JUMP_LIVE_IDS` is a comma-separated list of sway
    //! `foreign_toplevel_identifier`s; every window is captured for three
    //! seconds and the test prints how many frames each one sent.

    #[test]
    #[ignore]
    fn windows_keep_sending_frames() {
        let ids: Vec<String> = std::env::var("JUMP_LIVE_IDS")
            .expect("JUMP_LIVE_IDS")
            .split(',')
            .map(str::to_string)
            .collect();
        let (tx, rx) = async_channel::unbounded();
        let wants = ids
            .iter()
            .map(|id| super::Want {
                id: id.clone(),
                crop: None,
                size: (640, 400),
            })
            .collect();
        let stream = super::Stream::start_wants(wants, tx);
        std::thread::sleep(std::time::Duration::from_secs(3));
        drop(stream);
        let mut counts = std::collections::HashMap::<String, (usize, u32, u32)>::new();
        while let Ok(frame) = rx.try_recv() {
            let e = counts.entry(frame.id).or_default();
            *e = (e.0 + 1, frame.width, frame.height);
        }
        for id in ids {
            let (n, w, h) = counts.get(&id).copied().unwrap_or_default();
            println!("{id}: {n} frames, {w}x{h}");
        }
    }
}
