//! The pins that Poise draws, as its `poise_pins` event tells them (the
//! feature `pins` of its docs/PANELS.md).

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

use serde_json::Value;

use super::connect::connect_stream;

const SUBSCRIBE: u32 = 2;
/// The top bit marks an event, the rest its number.
const EVENT_POISE_PINS: u32 = 0x8000_1002;
/// More than any event of pins; a longer one is no message of ours.
const LONGEST: usize = 16 << 20;

/// One pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoisePin {
    /// Names it in commands.
    pub key: u64,
    /// The workspace it shows, or the one its window is on.
    pub workspace: String,
    pub label: String,
    /// Moved by hand, so it does not follow the focus.
    pub fixed: bool,
    /// A piece of a window rather than a whole workspace.
    pub region: bool,
}

/// All pins, after something about them changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoisePins {
    /// Oldest first.
    pub pins: Vec<PoisePin>,
    pub tucked: bool,
    /// Pinned (`true`) or unpinned by somebody just now. `None` for every
    /// other change, a pin that went with its window, and the state told to
    /// a new subscriber.
    pub news: Option<(bool, PoisePin)>,
}

impl PoisePins {
    fn read(event: &Value) -> Option<PoisePins> {
        let pins = event.get("pins")?.as_array()?;
        let pinned = match event.get("change")?.as_str()? {
            _ if event.get("first").and_then(Value::as_bool) == Some(true) => None,
            "pinned" => Some(true),
            "unpinned" => Some(false),
            _ => None,
        };
        Some(PoisePins {
            pins: pins.iter().filter_map(PoisePin::read).collect(),
            tucked: event.get("tucked")?.as_bool()?,
            news: pinned.zip(event.get("pin").and_then(PoisePin::read)),
        })
    }
}

impl PoisePin {
    fn read(pin: &Value) -> Option<PoisePin> {
        let text = |name: &str| Some(pin.get(name)?.as_str()?.to_string());
        Some(PoisePin {
            key: pin.get("key")?.as_u64()?,
            workspace: text("workspace")?,
            label: text("label")?,
            fixed: pin.get("fixed")?.as_bool()?,
            region: pin.get("region").is_some_and(|r| !r.is_null()),
        })
    }
}

/// Hears of the pins until it is dropped, or the connection is. Whoever
/// holds it makes a new one after a reload, which also comes when the
/// connection was made again ([`super::SwayState::reloads`]).
pub struct PinWatch(UnixStream);

impl Drop for PinWatch {
    fn drop(&mut self) {
        // Wakes the thread that reads from it.
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// Subscribe. `then` runs on the GTK thread: with how it is now, and after
/// every change. `None` when there is no compositor to ask.
pub fn watch_pins(then: impl Fn(PoisePins) + 'static) -> Option<PinWatch> {
    let stream = connect_stream()
        .map_err(|e| log::warn!("sway ipc: poise_pins cannot connect: {e}"))
        .ok()?;
    let mut reader = stream.try_clone().ok()?;
    let (tx, rx) = async_channel::unbounded();
    crate::spawn::spawn_thread("poise-pins", move || {
        if let Err(e) = follow(&mut reader, |pins| tx.send_blocking(pins).is_ok()) {
            log::debug!("sway ipc: poise_pins ended: {e}");
        }
    });
    glib::spawn_future_local(async move {
        while let Ok(pins) = rx.recv().await {
            then(pins);
        }
    });
    Some(PinWatch(stream))
}

/// Subscribe on `stream` and hand on every event, until `hear` says that
/// nobody listens or the stream ends.
fn follow(
    stream: &mut (impl Read + Write),
    mut hear: impl FnMut(PoisePins) -> bool,
) -> std::io::Result<()> {
    let payload = br#"["poise_pins"]"#;
    let mut message = b"i3-ipc".to_vec();
    message.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    message.extend_from_slice(&SUBSCRIBE.to_ne_bytes());
    message.extend_from_slice(payload);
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
        if kind != EVENT_POISE_PINS {
            continue;
        }
        if let Some(pins) = PoisePins::read(&serde_json::from_slice(&body)?)
            && !hear(pins)
        {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;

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
    fn events_tell_all_pins_and_only_news_is_news() {
        let one = json!({"key": 3, "workspace": "2", "label": "Mail", "fixed": false,
            "region": null});
        let part = json!({"key": 4, "workspace": "5:web", "label": "firefox · web",
            "fixed": true, "region": {"con_id": 9, "app_id": "firefox", "crop": [0.0, 0.0, 0.5, 1.0]}});
        let event = |change: &str, first: bool, pin: &Value, pins: Value| {
            message(
                EVENT_POISE_PINS,
                &json!({"change": change, "first": first, "pin": pin, "pins": pins,
                    "tucked": change == "tucked"}),
            )
        };
        let read = [
            message(SUBSCRIBE, &json!({"success": true})),
            event("update", true, &Value::Null, json!([one])),
            event("pinned", false, &part, json!([one, part])),
            event("tucked", false, &Value::Null, json!([one, part])),
            event("unpinned", false, &one, json!([part])),
            event("gone", false, &part, json!([])),
        ]
        .concat();
        let mut wire = Wire(Cursor::new(read), Vec::new());
        let mut heard = Vec::new();
        let end = follow(&mut wire, |pins| {
            heard.push(pins);
            true
        });
        assert_eq!(
            end.unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof,
            "to the end"
        );
        assert!(wire.1.ends_with(br#"["poise_pins"]"#));
        let news: Vec<_> = heard
            .iter()
            .map(|p| p.news.as_ref().map(|(on, pin)| (*on, pin.key)))
            .collect();
        assert_eq!(news, [None, Some((true, 4)), None, Some((false, 3)), None]);
        assert_eq!(
            heard.iter().map(|p| p.pins.len()).collect::<Vec<_>>(),
            [1, 2, 2, 1, 0]
        );
        assert!(heard[2].tucked && !heard[1].tucked);
        let part = &heard[1].pins[1];
        assert!(part.region && part.fixed && !heard[1].pins[0].region);
        assert_eq!(part.workspace, "5:web");
    }
}
