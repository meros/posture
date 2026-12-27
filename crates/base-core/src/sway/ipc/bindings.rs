//! The keys the compositor passes on to the panel.

use swayipc::EventType;

use crate::service::reconnect;

use super::connect::connect;

/// The words a sway binding sends to the panel without starting a process:
/// `bindsym Mod4+space nop posture toggle` runs nothing, and sway tells
/// every `binding` subscriber the command it ran. `None` for any other
/// binding. A `posture …` word list, as `posture <words>` would give.
pub fn panel_words(command: &str) -> Option<Vec<String>> {
    // A binding can chain commands (`nop posture toggle; mode default`):
    // the first one is ours or none is.
    let first = command.split([';', ',']).next()?;
    let mut words = first.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("nop") || words.next()? != "posture" {
        return None;
    }
    Some(words.map(str::to_string).collect())
}

/// Every `nop posture …` binding sway runs, as its words
/// ([`panel_words`]), from a thread of its own that does nothing else.
///
/// The key path with no process in it. `exec posture toggle` forks a
/// shell, which loads the whole GTK binary, registers on the session bus
/// and forwards one word over D-Bus: 40-90 ms on an idle laptop, 80-150 ms
/// with every core busy, against 5-10 ms for the kept Helm to draw. Over
/// this socket the panel reads the key a fraction of a millisecond after
/// sway does. The thread asks rtkit for a high priority ([`crate::priority`])
/// so a busy machine does not delay its wakeup.
pub fn watch_panel_bindings() -> async_channel::Receiver<Vec<String>> {
    let (tx, rx) = async_channel::unbounded();
    crate::spawn::spawn_thread("sway-bindings", move || {
        crate::priority::raise_this_thread("sway-bindings");
        crate::service::reconnect(
            "sway bindings",
            || -> Result<(), swayipc::Error> {
                for event in connect()?.subscribe([EventType::Binding])? {
                    let swayipc::Event::Binding(binding) = event? else {
                        continue;
                    };
                    if let Some(words) = panel_words(&binding.binding.command)
                        && tx.send_blocking(words).is_err()
                    {
                        return Ok(());
                    }
                }
                Ok(())
            },
            |_| !tx.is_closed(),
        );
    });
    rx
}
