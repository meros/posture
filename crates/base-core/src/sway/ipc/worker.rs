//! The thread that follows the compositor for [`SwayService`](super::SwayService).

use std::cell::Cell;

use swayipc::{Connection, EventType};

use crate::clients::ClientWindow;
use crate::service::reconnect;
use crate::sway::put_away::{self, PutAway};

use super::SwayState;
use super::connect::connect;
use super::read::{
    client_windows, focused_fullscreen, fullscreen_on_focused_output, mirrored, output_infos,
    windows_signature, workspace_infos,
};

/// One model per sway event: the state, the windows signature, the
/// messaging clients' windows, and those in the scratchpad.
pub(super) type Snapshot = (SwayState, u64, Vec<ClientWindow>, Vec<PutAway>);

pub(super) fn run(tx: async_channel::Sender<Snapshot>) {
    let mut connections = 0;
    let reloads = Cell::new(None);
    reconnect(
        "sway ipc",
        || {
            connections += 1;
            session(&tx, connections, &reloads)
        },
        |_| true,
    );
}

/// One connection lifetime. `Ok(())` means the GTK side hung up; `Err`
/// means the socket dropped and the caller should reconnect. `connection`
/// counts them: a new one counts as a change to the windows, since another
/// build of the compositor may be at the other end (Poise's live switch).
/// `reloads` is [`SwayState::reloads`], `None` before the first connection.
fn session(
    tx: &async_channel::Sender<Snapshot>,
    connection: u64,
    reloads: &Cell<Option<u32>>,
) -> Result<(), swayipc::Error> {
    let mut query = connect()?;
    let mut snapshot = || {
        snapshot(&mut query).map(|(state, windows, clients, scratchpad)| {
            (state, windows.wrapping_add(connection), clients, scratchpad)
        })
    };
    let mut first = snapshot()?;
    let mut count = reloads.get().map_or(0, |n| n + 1);
    reloads.set(Some(count));
    first.0.reloads = count;
    if tx.send_blocking(first).is_err() {
        return Ok(());
    }

    // Mode rides the existing subscription — a few events per day, no
    // poll (docs/internals/BAR.md, cadence).
    let events = connect()?.subscribe([
        EventType::Workspace,
        EventType::Window,
        EventType::Output,
        EventType::Tick,
        EventType::Mode,
    ])?;
    for event in events {
        if let swayipc::Event::Workspace(ws) = event?
            && ws.change == swayipc::WorkspaceChange::Reload
        {
            count += 1;
            reloads.set(Some(count));
        }
        let (mut state, windows, clients, scratchpad) = snapshot()?;
        state.reloads = count;
        if tx
            .send_blocking((state, windows, clients, scratchpad))
            .is_err()
        {
            return Ok(());
        }
    }
    Ok(()) // unreachable: the stream only ends by erroring
}

pub(super) fn snapshot(query: &mut Connection) -> Result<Snapshot, swayipc::Error> {
    let tree = query.get_tree()?;
    let windows = windows_signature(&tree);
    let workspaces = workspace_infos(query.get_workspaces()?);
    let scratchpad = put_away::read(&tree, &workspaces);
    let state = SwayState {
        fullscreen_on_focused_output: fullscreen_on_focused_output(&tree, &workspaces),
        mirrored: mirrored(&tree),
        workspaces,
        // From the tree we already fetched — get_outputs would be a third
        // round-trip per event for the same two numbers.
        outputs: output_infos(&tree),
        focused_fullscreen: focused_fullscreen(&tree),
        binding_mode: query.get_binding_state()?,
        reloads: 0,
    };
    Ok((state, windows, client_windows(&tree), scratchpad))
}
