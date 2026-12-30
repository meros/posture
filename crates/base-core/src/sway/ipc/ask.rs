//! What the compositor is asked once: its tree, its inputs, its config.

use std::os::unix::net::UnixStream;
use std::time::Duration;

use swayipc::Connection;

use super::connect::{connect, socket_candidates};

/// `get_inputs` as sway sends it, on a fresh connection.
///
/// Blocking, for a worker thread. Raw JSON rather than swayipc's typed
/// reply, which drops `accel_profile` and the keyboard's repeat settings,
/// the values the Keyboard & pointer page shows beside its rows.
pub fn inputs_json() -> Result<serde_json::Value, String> {
    json(GET_INPUTS, "get_inputs")
}

/// `get_tree` as the compositor sends it, on a fresh connection.
///
/// Blocking, for a worker thread. swayipc's `Node` drops what it does not
/// know, such as Poise's `poise_private`.
pub fn tree_json() -> Result<serde_json::Value, String> {
    json(GET_TREE, "get_tree")
}

/// `get_version` as the compositor sends it, waiting at most `patience` for
/// each part of the answer. swayipc's `Version` drops `poise_features`.
pub(in crate::sway) fn version_json(patience: Duration) -> Result<serde_json::Value, String> {
    ask(GET_VERSION, "get_version", Some(patience))
}

pub(super) fn json(kind: u32, name: &str) -> Result<serde_json::Value, String> {
    ask(kind, name, None)
}

pub(super) fn ask(
    kind: u32,
    name: &str,
    patience: Option<Duration>,
) -> Result<serde_json::Value, String> {
    let mut failure = "no sway socket".to_string();
    for path in socket_candidates() {
        match UnixStream::connect(&path) {
            Ok(stream) => {
                return stream
                    .set_read_timeout(patience)
                    .and_then(|()| stream.set_write_timeout(patience))
                    .and_then(|()| raw_request(stream, kind))
                    .map_err(|e| format!("sway ipc: {name} failed: {e}"));
            }
            Err(e) => failure = e.to_string(),
        }
    }
    Err(format!("sway ipc: {name} cannot connect: {failure}"))
}

const GET_TREE: u32 = 4;
const GET_VERSION: u32 = 7;
const GET_INPUTS: u32 = 100;

/// One i3-ipc message with an empty payload, and its reply parsed. The
/// header is the magic, the payload length and the type, in host order.
fn raw_request(mut stream: UnixStream, kind: u32) -> std::io::Result<serde_json::Value> {
    use std::io::{Read, Write};
    let mut message = b"i3-ipc".to_vec();
    message.extend_from_slice(&0u32.to_ne_bytes());
    message.extend_from_slice(&kind.to_ne_bytes());
    stream.write_all(&message)?;
    let mut header = [0u8; 14];
    stream.read_exact(&mut header)?;
    let len = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

/// The config sway loaded, with its includes and variables resolved
/// ([`crate::sway::config`]).
///
/// Blocking, so it runs on a worker thread (`spawn::spawn_work`); the reply
/// arrives in a few milliseconds.
pub fn config_text() -> Result<String, String> {
    connect()
        .and_then(|mut c| config_from(&mut c))
        .map_err(|e| format!("sway ipc: get_config failed: {e}"))
}

/// [`config_text`] over a connection the caller has.
pub fn config_from(c: &mut Connection) -> Result<String, swayipc::Error> {
    let text = c.get_config()?.config;
    let file = if crate::sway::config::has_include(&text) {
        c.get_version()?.loaded_config_file_name
    } else {
        String::new()
    };
    Ok(crate::sway::config::flatten(&text, file.as_ref()))
}
