//! Events that only Poise has (its docs/PANELS.md). The library swayipc
//! knows none of them, so each is read here from a connection of its own.
//! Ask first whether the compositor promises it (`sway::features`): sway
//! refuses the subscription.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

use serde_json::Value;

use super::connect::connect_stream;

const SUBSCRIBE: u32 = 2;
/// More than any event; a longer one is no message of ours.
const LONGEST: usize = 16 << 20;

/// One kind of event.
#[derive(Clone, Copy)]
pub(super) struct Event {
    pub name: &'static str,
    /// The top bit marks an event, the rest its number.
    pub number: u32,
}

/// Hears of an event until it is dropped, or the connection is. Whoever
/// holds it makes a new one after a reload, which also comes when the
/// connection was made again ([`super::SwayState::reloads`]).
pub struct PoiseWatch(UnixStream);

impl Drop for PoiseWatch {
    fn drop(&mut self) {
        // Wakes the thread that reads from it.
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// Subscribe. `then` runs on the GTK thread, with what `read` makes of each
/// event. `None` when there is no compositor to ask.
pub(super) fn watch<T: Send + 'static>(
    event: Event,
    read: fn(&Value) -> Option<T>,
    then: impl Fn(T) + 'static,
) -> Option<PoiseWatch> {
    let name = event.name;
    let stream = connect_stream()
        .map_err(|e| log::warn!("sway ipc: {name} cannot connect: {e}"))
        .ok()?;
    let mut reader = stream.try_clone().ok()?;
    let (tx, rx) = async_channel::unbounded();
    crate::spawn::spawn_thread(name, move || {
        let hear = |value: &Value| read(value).is_none_or(|heard| tx.send_blocking(heard).is_ok());
        if let Err(e) = follow(&mut reader, event, hear) {
            log::debug!("sway ipc: {name} ended: {e}");
        }
    });
    glib::spawn_future_local(async move {
        while let Ok(heard) = rx.recv().await {
            then(heard);
        }
    });
    Some(PoiseWatch(stream))
}

/// Subscribe on `stream` and hand on every event, until `hear` says that
/// nobody listens or the stream ends.
fn follow(
    stream: &mut (impl Read + Write),
    event: Event,
    mut hear: impl FnMut(&Value) -> bool,
) -> std::io::Result<()> {
    let payload = format!("[\"{}\"]", event.name);
    let mut message = b"i3-ipc".to_vec();
    message.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    message.extend_from_slice(&SUBSCRIBE.to_ne_bytes());
    message.extend_from_slice(payload.as_bytes());
    stream.write_all(&message)?;
    loop {
        let mut header = [0u8; 14];
        stream.read_exact(&mut header)?;
        let word = |at: usize| u32::from_ne_bytes([0, 1, 2, 3].map(|i| header[at + i]));
        let (length, kind) = (word(6) as usize, word(10));
        if length > LONGEST {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body)?;
        if kind == event.number && !hear(&serde_json::from_slice(&body)?) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;

    const EVENT: Event = Event {
        name: "poise_test",
        number: 0x8000_1fff,
    };

    /// What it reads, and what it wrote.
    struct Wire(Cursor<Vec<u8>>, Vec<u8>);

    impl Read for Wire {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Wire {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.1.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn message(kind: u32, body: &Value) -> Vec<u8> {
        let body = body.to_string();
        let mut m = b"i3-ipc".to_vec();
        m.extend_from_slice(&(body.len() as u32).to_ne_bytes());
        m.extend_from_slice(&kind.to_ne_bytes());
        m.extend_from_slice(body.as_bytes());
        m
    }

    #[test]
    fn only_the_event_asked_for_is_heard_until_nobody_listens() {
        let read = [
            message(SUBSCRIBE, &json!({"success": true})),
            message(EVENT.number, &json!(1)),
            message(EVENT.number - 1, &json!(2)),
            message(EVENT.number, &json!(3)),
        ]
        .concat();
        let mut wire = Wire(Cursor::new(read.clone()), Vec::new());
        let mut heard = Vec::new();
        let end = follow(&mut wire, EVENT, |value| {
            heard.push(value.clone());
            true
        });
        assert_eq!(
            end.unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof,
            "to the end"
        );
        assert!(wire.1.ends_with(br#"["poise_test"]"#));
        assert_eq!(heard, [json!(1), json!(3)]);

        let mut wire = Wire(Cursor::new(read), Vec::new());
        let mut count = 0;
        let end = follow(&mut wire, EVENT, |_| {
            count += 1;
            false
        });
        assert!(end.is_ok() && count == 1);
    }
}
