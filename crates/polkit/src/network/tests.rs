//! What waits for what, without a card on a screen.

use std::collections::VecDeque;

use super::*;

fn locked() -> Rc<RefCell<PolkitState>> {
    let network = Networks {
        locked: true,
        ..Networks::default()
    };
    Rc::new(RefCell::new(PolkitState {
        ui: None,
        active: None,
        queue: VecDeque::new(),
        sessions: 0,
        network,
    }))
}

fn ask(state: &Rc<RefCell<PolkitState>>, id: u64) -> oneshot::Receiver<Option<Answer>> {
    let (reply, answer) = oneshot::channel();
    let request = Request {
        id,
        title: String::new(),
        message: String::new(),
        fields: Vec::new(),
        again: false,
        can_remember: false,
        everyone: false,
        expected: false,
    };
    on_event(state, Event::Ask(request, reply));
    answer
}

#[test]
fn a_question_waits_while_the_screen_is_locked_and_goes_when_it_is_given_up() {
    let state = locked();
    let mut first = ask(&state, 1);
    let mut second = ask(&state, 2);
    // Neither GTK nor a card.
    assert!(state.borrow().ui.is_none() && state.borrow().active.is_none());
    pop_queue(&state);
    assert_eq!(state.borrow().queue.len(), 2);

    let closed = |r: &mut oneshot::Receiver<Option<Answer>>| {
        matches!(r.try_recv(), Err(oneshot::error::TryRecvError::Closed))
    };
    on_event(
        &state,
        Event::Gone {
            id: 1,
            expired: true,
        },
    );
    assert!(closed(&mut first) && !closed(&mut second));
    assert!(state.borrow().network.missed);
    let gone = Event::Gone {
        id: 2,
        expired: false,
    };
    on_event(&state, gone);
    assert!(state.borrow().queue.is_empty());
    // The unlock asks NetworkManager to try again, once.
    on_lock(&state, false);
    let s = state.borrow();
    assert!(!s.network.missed && !s.network.due && !s.network.locked);
}

#[test]
fn an_unlock_does_not_end_a_question_that_is_open() {
    let state = locked();
    let mut open = ask(&state, 1);
    // One that NetworkManager ended itself is not tried again.
    let gone = |expired| Event::Gone { id: 9, expired };
    on_event(&state, gone(false));
    assert!(!state.borrow().network.missed);
    on_event(&state, gone(true));
    {
        let mut s = state.borrow_mut();
        s.network.locked = false;
        s.network.due = true;
    }
    // Registering anew would end it, so that waits for its end.
    try_again(&state);
    assert!(state.borrow().network.due && open.try_recv().is_err());
    let last = Event::Gone {
        id: 1,
        expired: false,
    };
    on_event(&state, last);
    assert!(!state.borrow().network.due);
}
