//! Persistent sway IPC service — the bar's source for workspace and
//! window state.
//!
//! One background thread owns two IPC sockets: an event subscription
//! (workspace, window, output, tick) and a query connection. On every
//! event it rebuilds the full model from `get_workspaces` + `get_tree` and
//! ships it to the GTK thread over an async channel — snapshots, not
//! deltas, so a missed event can never leave the cache stale. If the
//! socket drops (sway restart) the thread reconnects with exponential
//! backoff.
//!
//! GTK side is an [`Observed`] snapshot behind an `Rc` service (shared
//! skeleton in `crate::service`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use swayipc::Connection;

use crate::clients::ClientWindow;
use crate::service::{Changes, Observed};
use crate::sway::put_away::{self, PutAway};

mod ask;
mod bindings;
mod command;
mod connect;
mod keyboard;
mod news;
mod pins;
mod poise_events;
mod read;
#[cfg(test)]
mod tests;
mod worker;

pub(super) use ask::version_json;
pub use ask::{config_from, config_text, inputs_json, tree_json};
pub use bindings::watch_panel_bindings;
pub use command::{
    OrderedQueue, exec_line, run_command, run_command_blocking, run_command_then, run_commands,
    sh_quote, sway_refuses,
};
pub(super) use connect::connect_stream;
pub use connect::{compositor_var, connect, live_socket};
pub use keyboard::{next_keyboard_layout, watch_keyboard_layout};
pub use news::{PoiseNews, watch_news};
pub use pins::{PoisePin, PoisePins, watch_pins};
pub use poise_events::PoiseWatch;

use worker::{Snapshot, run};

// ── Model ───────────────────────────────────────────────────────────────

/// One sway workspace, reduced to what the bar needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceInfo {
    /// The compositor's own id: a rename keeps it, and a workspace that
    /// went and came back has another one.
    pub id: i64,
    /// Leading number, or -1 for purely named workspaces.
    pub num: i32,
    pub name: String,
    pub output: String,
    pub focused: bool,
    pub urgent: bool,
    /// Showing on some output right now (multi-monitor: several can be
    /// visible while only one is focused).
    pub visible: bool,
}

/// One connected output and where it sits in the layout, so consumers can
/// order per-output UI the way the screens actually stand on the desk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
}

/// Full cached model, replaced wholesale on every sway event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SwayState {
    pub workspaces: Vec<WorkspaceInfo>,
    /// Connected outputs in tree order; [`OutputInfo`] carries placement.
    pub outputs: Vec<OutputInfo>,
    /// The focused view is fullscreen — OSD interjections route to the
    /// center card instead of the bar (docs/internals/BAR.md).
    pub focused_fullscreen: bool,
    /// A window is fullscreen on the output holding the focused workspace,
    /// whether or not it has focus (quiet by context).
    pub fullscreen_on_focused_output: bool,
    /// Two outputs show the same part of the layout, or wl-mirror is up
    /// (quiet by context).
    pub mirrored: bool,
    /// Current binding mode ("default" at rest; "" only before the first
    /// snapshot). The hazard lane shows non-default modes (docs/internals/BAR.md).
    pub binding_mode: String,
    /// How many times sway reloaded its config or this connection was made
    /// again (a Poise replaced by another build says reload too). A reload
    /// puts every layer_effects back to the config's, dropping what this
    /// process set at runtime (the glass tuning); a change here is the cue
    /// to set it again.
    pub reloads: u32,
}

// ── GTK-side service ────────────────────────────────────────────────────

/// Sway model service; [`Observed`] documents the `Rc` lifetime story.
pub struct SwayService {
    state: Rc<Observed<SwayState>>,
    /// Windows of the messaging clients only, with their titles. A separate
    /// model, so a title that changes does not wake the observers of
    /// [`SwayState`], which deliberately ignore titles.
    clients: Rc<Observed<Vec<ClientWindow>>>,
    /// The scratchpad's windows, each in the place it had. A model of its
    /// own for the reason `clients` is one.
    put_away: Rc<Observed<Vec<PutAway>>>,
    /// [`windows_signature`] of the last snapshot.
    windows: Cell<u64>,
    on_windows: Changes,
}

impl SwayService {
    pub fn start() -> Rc<Self> {
        let service = Rc::new(Self {
            state: Rc::new(Observed::new(SwayState::default())),
            clients: Rc::new(Observed::new(Vec::new())),
            put_away: Rc::new(Observed::new(Vec::new())),
            windows: Cell::new(0),
            on_windows: Changes::new(),
        });

        let (tx, rx) = async_channel::unbounded::<Snapshot>();
        crate::spawn::spawn_thread("sway-ipc", move || run(tx));

        let for_events = service.clone();
        service.state.follow_with(
            rx,
            move |state, (snapshot, windows, clients, scratchpad)| {
                for_events.clients.set_if_changed(clients);
                let next =
                    (for_events.put_away).with(|before| put_away::in_order(before, scratchpad));
                for_events.put_away.set_if_changed(next);
                // Window events fire per keystroke in some terminals (title
                // changes) without altering this model; dropping no-op
                // snapshots keeps observers from re-rendering.
                let changed = state.set_if_changed(snapshot);
                let moved = for_events.windows.replace(windows) != windows;
                if changed || moved {
                    for_events.on_windows.fire();
                }
            },
        );
        service
    }

    /// A service that holds `state` and follows nothing, for tests of the
    /// widgets that observe it.
    pub fn fixture(state: SwayState) -> Rc<Self> {
        Rc::new(Self {
            state: Rc::new(Observed::new(state)),
            clients: Rc::new(Observed::new(Vec::new())),
            put_away: Rc::new(Observed::new(Vec::new())),
            windows: Cell::new(0),
            on_windows: Changes::new(),
        })
    }

    /// Put `windows` in the scratchpad of a [`Self::fixture`].
    pub fn set_put_away(&self, windows: Vec<PutAway>) {
        self.put_away.set_if_changed(windows);
    }

    /// Changes to [`SwayState`].
    pub fn changes(&self) -> &Changes {
        self.state.changes()
    }

    /// Fires when a messaging client's window opens, closes, moves, gains
    /// or loses focus, or changes its title.
    pub fn client_window_changes(&self) -> &Changes {
        self.clients.changes()
    }

    /// The messaging clients' windows, from the last snapshot.
    pub fn client_windows(&self) -> Vec<ClientWindow> {
        self.clients.with(Clone::clone)
    }

    /// Fires when a window comes into the scratchpad or leaves it, is shown
    /// or hidden, asks for attention, or changes its title there.
    pub fn put_away_changes(&self) -> &Changes {
        self.put_away.changes()
    }

    /// The scratchpad's windows, from the last snapshot. One keeps its place
    /// for as long as it is there.
    pub fn put_away(&self) -> Vec<PutAway> {
        self.put_away.with(Clone::clone)
    }

    /// Read the tree again although nothing in it moved, for a list of
    /// messaging clients that did ([`crate::clients::set`]). The worker waits
    /// on the compositor, so the compositor is asked for an event.
    pub fn reread(&self) {
        crate::spawn::spawn_work(
            || connect().and_then(|mut c| c.send_tick("posture reread")),
            |sent| {
                if let Err(e) = sent {
                    log::warn!("sway ipc: tick failed: {e}");
                }
            },
        );
    }

    /// Fires on every change [`Self::changes`] reports, and also when only
    /// the windows changed: one opened, closed or moved, resized, or mapped
    /// again under a new identifier. A title change is not one. A new
    /// connection to the compositor is.
    pub fn window_changes(&self) -> &Changes {
        &self.on_windows
    }

    /// Full state snapshot (cloned — the model is a handful of small rows).
    pub fn snapshot(&self) -> SwayState {
        self.state.with(Clone::clone)
    }

    /// The focused output's connector name, from the last snapshot: the
    /// output holding the focused workspace. `None` before the first
    /// snapshot has arrived.
    pub fn focused_output(&self) -> Option<String> {
        self.state.with(|s| {
            s.workspaces
                .iter()
                .find(|w| w.focused)
                .map(|w| w.output.clone())
        })
    }
}

/// The focused output, read from `service` when this process runs one and
/// it has reported, else by [`focused_output`]'s blocking round trip. The
/// panel starts a [`SwayService`] only when it hosts the bar, and the
/// service knows nothing until its first snapshot lands; both cases take the
/// round trip rather than go without an answer.
pub fn focused_output_from(service: Option<&SwayService>) -> Option<String> {
    service
        .and_then(SwayService::focused_output)
        .or_else(focused_output)
}

/// The focused output's connector name, or `None` when sway cannot say.
///
/// Blocking. The popup stack has to pin a card's surface to an output
/// *before* the surface exists, so the answer cannot arrive later on a worker
/// thread's callback; in the panel it reads the [`SwayService`] instead
/// ([`focused_output_from`]), and this round trip is the fallback for a
/// process without one. One `get_outputs` round trip on a local socket, with
/// the connection kept between calls so a burst of notifications is not a
/// burst of connects.
///
/// A dropped socket (sway restarted under us) costs one reconnect and then
/// gives up for this call. The caller's fallback is to let the compositor
/// place the surface, which is what it did before this existed.
pub fn focused_output() -> Option<String> {
    thread_local! {
        static CONN: RefCell<Option<Connection>> = const { RefCell::new(None) };
    }
    CONN.with(|slot| {
        let mut slot = slot.borrow_mut();
        for attempt in 0..2 {
            if slot.is_none() {
                match connect() {
                    Ok(c) => *slot = Some(c),
                    Err(e) => {
                        log::warn!("sway ipc: get_outputs cannot connect: {e}");
                        return None;
                    }
                }
            }
            match slot.as_mut()?.get_outputs() {
                Ok(outputs) => return outputs.into_iter().find(|o| o.focused).map(|o| o.name),
                Err(e) => {
                    // The kept connection is the likely casualty, so drop it
                    // and let the second pass reconnect.
                    *slot = None;
                    if attempt == 1 {
                        log::warn!("sway ipc: get_outputs failed: {e}");
                    }
                }
            }
        }
        None
    })
}
