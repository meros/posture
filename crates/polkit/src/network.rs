//! Passwords for networks and VPNs: NetworkManager's questions
//! (`posture_devices::network::agent`) on a card, one at a time with
//! everything else that asks for a password.
//!
//! While the screen is locked a question waits in the queue. NetworkManager
//! gives up after two minutes, and then the agent registers anew at the
//! unlock, which makes it try again what comes up by itself.

use std::cell::RefCell;
use std::rc::Rc;

use posture_base_core::asking::Asking;
use posture_base_core::logind;
use posture_devices::network::agent::{self, Answer, Event, Handle, Quiet, Request};
use posture_model::store::{self, Settings};
use tokio::sync::oneshot;

use super::dialog::Methods;
use super::network_card::{Callbacks, NetworkCard};
use super::{Backing, Pending, PolkitState, Session, is_busy, pop_queue, ui};

/// The connections whose card was cancelled, and those whose card nobody
/// answered, over a re-exec.
const REFUSED: &str = "POSTURE_NETWORKS_REFUSED";
const UNANSWERED: &str = "POSTURE_NETWORKS_UNANSWERED";

#[derive(Default)]
pub(super) struct Networks {
    pub(super) locked: bool,
    /// The time of a question was over with nobody there.
    missed: bool,
    /// Somebody is back, so NetworkManager is to try again.
    due: bool,
    handle: Option<Rc<Handle>>,
}

impl Networks {
    /// What the next copy of this process has to know.
    pub(super) fn environment(&self) -> [(&'static str, String); 2] {
        let quiet = self.handle.as_ref().map(|h| h.quiet()).unwrap_or_default();
        [
            (REFUSED, quiet.refused.join(" ")),
            (UNANSWERED, quiet.unanswered.join(" ")),
        ]
    }

    /// Whether this process still has something to do.
    pub(super) fn is_busy(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| h.is_remembering())
    }
}

fn wanted() -> bool {
    Settings::load().network().ask_passwords
}

/// Start the agent, and route its questions to the card.
pub(super) fn register(state: &Rc<RefCell<PolkitState>>) {
    let (changed_tx, changed) = async_channel::bounded::<()>(1);
    posture_base_core::watch::files_on_thread(vec![store::path()], move || {
        let _ = changed_tx.try_send(());
    });
    let list = |name| {
        let paths = std::env::var(name).unwrap_or_default();
        paths.split_whitespace().map(str::to_string).collect()
    };
    let quiet = Quiet {
        refused: list(REFUSED),
        unanswered: list(UNANSWERED),
    };
    let missed = !quiet.unanswered.is_empty();
    let (questions, handle) = agent::start(wanted(), quiet);
    let handle = Rc::new(handle);
    // Locked until logind says otherwise, which is its first word.
    let locks = logind::watch_locked_hint();
    {
        let mut s = state.borrow_mut();
        s.network.locked = true;
        s.network.missed = missed;
        s.network.handle = Some(handle.clone());
    }

    glib::spawn_future_local(async move {
        while changed.recv().await.is_ok() {
            handle.set_on(wanted());
        }
    });
    {
        let state = state.clone();
        glib::spawn_future_local(async move {
            while let Ok(locked) = locks.recv().await {
                on_lock(&state, locked);
            }
            // Nobody knows: the card is under any lock there is.
            on_lock(&state, false);
        });
    }
    let state = state.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = questions.recv().await {
            on_event(&state, event);
        }
    });
}

pub(super) fn on_lock(state: &Rc<RefCell<PolkitState>>, locked: bool) {
    {
        let mut s = state.borrow_mut();
        s.network.locked = locked;
        if locked {
            return;
        }
        s.network.due |= std::mem::take(&mut s.network.missed);
    }
    if !state.borrow().queue.is_empty() {
        pop_queue(state);
    }
    try_again(state);
}

/// Have NetworkManager try what nobody saw, once no other question is open: the
/// agent registers anew for it, which would end that one.
fn try_again(state: &Rc<RefCell<PolkitState>>) {
    let mut s = state.borrow_mut();
    let up = matches!(&s.active, Some(a) if matches!(a.backing, Backing::Network { .. }));
    let waits = s.queue.iter().any(|p| matches!(p, Pending::Network { .. }));
    if up || waits || s.network.locked || !std::mem::take(&mut s.network.due) {
        return;
    }
    if let Some(handle) = &s.network.handle {
        handle.ask_again();
    }
}

pub(super) fn on_event(state: &Rc<RefCell<PolkitState>>, event: Event) {
    match event {
        Event::Ask(mut request, reply) => {
            let waits = state.borrow().network.locked || is_busy(state);
            if waits {
                // Whoever started it does something else by then.
                request.expected = false;
                let next = Pending::Network { request, reply };
                state.borrow_mut().queue.push_back(next);
            } else {
                start(state, request, reply);
            }
        }
        Event::Gone { id, expired } => {
            {
                let mut s = state.borrow_mut();
                s.queue
                    .retain(|p| !matches!(p, Pending::Network { request, .. } if request.id == id));
                s.network.missed |= expired;
            }
            end(state, id, None, "NetworkManager gave up");
            try_again(state);
        }
    }
}

fn card(state: &Rc<RefCell<PolkitState>>) -> Rc<NetworkCard> {
    let ui = ui(state);
    ui.network.get_or_init(|| NetworkCard::new(&ui.app)).clone()
}

pub(super) fn start(
    state: &Rc<RefCell<PolkitState>>,
    request: Request,
    reply: oneshot::Sender<Option<Answer>>,
) {
    let id = request.id;
    {
        let mut s = state.borrow_mut();
        s.sessions += 1;
        s.active = Some(Session {
            backing: Backing::Network { id, reply },
            link: None,
            race_pid: None,
            methods: Methods::default(),
            buffered_password: None,
            waiting_password: false,
            answered: false,
            refused: false,
            face: None,
            settled: false,
            _asking: Asking::new(),
        });
    }
    let (answered, cancelled) = (state.clone(), state.clone());
    card(state).present(
        &request,
        Callbacks {
            on_answer: Rc::new(move |answer| {
                end(&answered, id, Some(Some(answer)), "answered");
            }),
            on_cancel: Rc::new(move |by| end(&cancelled, id, Some(None), by.as_str())),
        },
    );
}

fn is_up(s: &PolkitState, id: u64) -> bool {
    let active = s.active.as_ref().map(|a| &a.backing);
    matches!(active, Some(Backing::Network { id: up, .. }) if *up == id)
}

/// Take the card of `id` down. Without an `answer`, NetworkManager is not
/// waiting for one.
fn end(state: &Rc<RefCell<PolkitState>>, id: u64, answer: Option<Option<Answer>>, why: &str) {
    let active = {
        let mut s = state.borrow_mut();
        if !is_up(&s, id) {
            return;
        }
        s.active.take()
    };
    log::info!("network passwords: card ended: {why}");
    if let Some(Backing::Network { reply, .. }) = active.map(|a| a.backing)
        && let Some(answer) = answer
    {
        let _ = reply.send(answer);
    }
    card(state).hide();
    pop_queue(state);
    try_again(state);
}

#[cfg(test)]
mod tests;
