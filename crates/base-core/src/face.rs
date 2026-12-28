//! The confirm agent: the human half of face authentication for sudo and pkexec.
//!
//! Why this lives in the panel and not in PAM
//! ------------------------------------------
//! The obvious place to ask "press to confirm" is the PAM conversation, and
//! it is the wrong place. A PAM prompt is answerable by a pipe: `yes | sudo
//! -S id` satisfies it, and so does SUDO_ASKPASS pointing at a script. If the
//! confirmation lived there, a face merely being in front of the camera plus
//! a one-line shell pipeline would be a root shell.
//!
//! So the face service collects the confirmation here instead, from an agent registered
//! over the session socket. A pipe cannot register one: it would have to be
//! running in the user's compositor session, holding a connection open, and
//! drawing something the user can see.
//!
//! What the daemon sends
//! ---------------------
//! Four stages on one held stream. `announce` when the camera opens, so the
//! user learns immediately that something asked for elevation, can see what
//! asked, and knows to look at the lens while the burst runs. `progress`
//! carries the same looking/dark/face states the lock screen renders, so one
//! indicator means one thing wherever it appears. `confirm` once the face has
//! matched, which is when a press becomes meaningful. `cancel` when the
//! attempt ends, by any route including success.
//!
//! The peer fields say which process is asking. They are the whole reason the
//! announce stage exists: a confirmation prompt with no attribution trains
//! the user to press a key whenever one appears, which is exactly the
//! behaviour an attacker wants.

use async_channel::Sender;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::Value;

use crate::auth_providers;

/// The interface's name on the wire (docs/protocols/FACE.md).
const INTERFACE: &str = "se.meros.Face1";

/// Twice what the protocol allows for one message.
const FRAME_MAX: u64 = 16 * 1024;

/// Whether the system configuration names a face service.
pub fn configured() -> bool {
    auth_providers::get().face.is_some()
}

/// Whether that service is there. Its socket is there from the boot on, also
/// while the service itself sleeps.
pub fn exists() -> bool {
    auth_providers::get()
        .face
        .as_ref()
        .is_some_and(|socket| socket.exists())
}

/// What the panel is asked to show.
#[derive(Clone, Debug)]
pub struct Request {
    pub id: String,
    pub stage: Stage,
    /// The user whose face is being checked.
    pub target_user: String,
    /// The process asking for elevation. This is the whole reason the
    /// announce stage exists: a confirmation prompt with no attribution
    /// trains the user to press a key whenever one appears, which is exactly
    /// the behaviour an attacker wants.
    pub peer_exe: String,
    pub peer_cmdline: String,
    /// The pid of the process asking — `sudo`, or polkit's helper. It is what
    /// the elevation agent joins this to a card already on screen with.
    pub peer_pid: u32,
    /// The engine state, on `Progress` only: `looking`, `dark` or `face`.
    pub state: String,
    /// The face service's hint beside the state, on `Progress` only, or empty.
    pub hint: String,
    /// How the attempt ended, on `Cancel` only: an Outcome (`no_face`,
    /// `no_match`, `too_dark`, `deadline`, `preempted`, `declined`, `match`)
    /// or `error`. A card that stays up after the camera gives up needs to
    /// say which, and must not guess.
    pub outcome: String,
}

impl Request {
    /// `None` for a message without an id or with a stage this build does not
    /// know: ignored rather than guessed.
    fn parse(message: &Value) -> Option<Request> {
        let id = text(message, "/parameters/id");
        if id.is_empty() {
            return None;
        }
        let pid = message.pointer("/parameters/peer/pid");
        Some(Request {
            id: id.to_string(),
            stage: Stage::parse(text(message, "/parameters/stage"))?,
            target_user: text(message, "/parameters/target_user").to_string(),
            peer_exe: text(message, "/parameters/peer/exe").to_string(),
            peer_cmdline: text(message, "/parameters/peer/cmdline").to_string(),
            peer_pid: pid
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .unwrap_or(0),
            state: text(message, "/parameters/state").to_string(),
            hint: text(message, "/parameters/hint").to_string(),
            outcome: text(message, "/parameters/outcome").to_string(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// The camera has opened. Tell the user what is asking; no press yet.
    Announce,
    /// The burst is running and the engine's state has changed. Carries no
    /// biometric content, only what the indicator should be doing.
    Progress,
    /// The face matched. A press now authorises.
    Confirm,
    /// The attempt ended without a decision. Take the surface down.
    Cancel,
}

impl Stage {
    fn parse(s: &str) -> Option<Stage> {
        match s {
            "announce" => Some(Stage::Announce),
            "progress" => Some(Stage::Progress),
            "confirm" => Some(Stage::Confirm),
            "cancel" => Some(Stage::Cancel),
            _ => None,
        }
    }
}

/// The next message on the stream, or `None` once the service has hung up.
/// Messages are separated by a NUL, which cannot occur inside JSON text;
/// anything that is not JSON is skipped, and one that never ends is an error.
fn next_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut frame = Vec::new();
    loop {
        frame.clear();
        if reader.by_ref().take(FRAME_MAX).read_until(0, &mut frame)? == 0 {
            return Ok(None);
        }
        if frame.last() == Some(&0) {
            frame.pop();
        } else if frame.len() as u64 == FRAME_MAX {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "the face service is not speaking the protocol",
            ));
        }
        if let Ok(message) = serde_json::from_slice(&frame) {
            return Ok(Some(message));
        }
    }
}

/// The text at `path` (a JSON pointer) in `message`, or empty.
fn text<'a>(message: &'a Value, path: &str) -> &'a str {
    message
        .pointer(path)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Connect to the face service, if the system configuration names one. Only
/// root may be listening: what answers here can open the lock screen.
fn connect() -> std::io::Result<UnixStream> {
    let Some(path) = &auth_providers::get().face else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no face service is configured",
        ));
    };
    let stream = UnixStream::connect(path)?;
    match auth_providers::peer_uid(&stream) {
        Some(0) => Ok(stream),
        other => {
            log::warn!(
                "face: {} belongs to uid {other:?}, not root",
                path.display()
            );
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the face service does not run as root",
            ))
        }
    }
}

fn send(stream: &mut UnixStream, msg: &str) -> std::io::Result<()> {
    stream.write_all(msg.as_bytes())?;
    stream.write_all(&[0])?;
    stream.flush()
}

/// Answer a request. Opens its own connection, because the agent's own stream
/// is held open by the daemon for the life of the registration.
pub fn reply(id: &str, allow: bool) {
    let decision = if allow { "allow" } else { "deny" };
    let msg = serde_json::json!({
        "method": format!("{INTERFACE}.ConfirmReply"),
        "parameters": { "id": id, "decision": decision },
    })
    .to_string();
    match connect().and_then(|mut s| send(&mut s, &msg)) {
        Ok(()) => log::info!("face: confirm {decision} for {id}"),
        Err(e) => log::warn!("face: could not answer confirm {id}: {e}"),
    }
}

/// Hold the confirm registration and forward requests to the panel.
fn run(tx: &Sender<Request>) -> std::io::Result<()> {
    let mut stream = connect()?;
    send(
        &mut stream,
        &format!(
            "{{\"method\":\"{INTERFACE}.RegisterAgent\",\"more\":true,\
             \"parameters\":{{\"role\":\"confirm\"}}}}"
        ),
    )?;

    let mut reader = BufReader::new(stream);
    let mut registered = false;

    while let Some(message) = next_message(&mut reader)? {
        if message.get("error").is_some() {
            log::warn!("face: agent registration refused: {message}");
            return Ok(());
        }
        if !registered {
            registered = true;
            log::info!("face: confirm agent registered");
            continue;
        }
        let Some(request) = Request::parse(&message) else {
            continue;
        };
        if tx.send_blocking(request).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

/// Start the agent, reconnecting when the daemon restarts.
///
/// Reconnection matters more than it looks. The face service is socket activated and may
/// legitimately come and go, and an agent that gave up after the first
/// disconnect would leave elevation permanently refused with nothing in the
/// journal to explain why.
///
/// Without a face service in the system configuration there is nobody to wait
/// for, and `tx` is dropped.
pub fn start(tx: Sender<Request>) {
    if !configured() {
        return;
    }
    std::thread::spawn(move || {
        let mut backoff = Duration::from_millis(500);
        loop {
            match run(&tx) {
                Ok(()) => backoff = Duration::from_millis(500),
                Err(e) => {
                    log::debug!("face: agent connection ended: {e}");
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
            std::thread::sleep(backoff);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"parameters":{"id":"q7","stage":"confirm","purpose":"elevate","target_user":"alex","peer":{"uid":0,"pid":31844,"exe":"/run/wrappers/bin/sudo","cmdline":"sudo systemctl restart foo"},"expires_ms":6000},"continues":true}"#;

    #[test]
    fn a_registration_is_alive_until_faced_closes_it_even_behind_its_reply() {
        let (ours, service) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        assert!(still_registered(&ours), "nothing sent yet is alive");

        (&service)
            .write_all(b"{\"parameters\":{\"ok\":true}}\0")
            .unwrap();
        assert!(
            still_registered(&ours),
            "the reply is drained, not read as gone"
        );
        assert!(still_registered(&ours), "and stays alive after the drain");

        // The face service restarts: its reply was already drained, and a second one
        // waiting in front of the end-of-file must not hide it.
        (&service)
            .write_all(b"{\"parameters\":{\"ok\":true}}\0")
            .unwrap();
        drop(service);
        assert!(!still_registered(&ours));
    }

    fn request(json: &str) -> Option<Request> {
        Request::parse(&serde_json::from_str(json).unwrap())
    }

    #[test]
    fn a_confirm_request_is_read_off_the_stream() {
        let r = request(SAMPLE).unwrap();
        assert_eq!(r.id, "q7");
        assert_eq!(r.stage, Stage::Confirm);
        assert_eq!(r.target_user, "alex");
        assert_eq!(r.peer_exe, "/run/wrappers/bin/sudo");
        assert_eq!(r.peer_cmdline, "sudo systemctl restart foo");
        assert_eq!(r.peer_pid, 31844);
    }

    #[test]
    fn the_asking_process_cannot_pose_as_another_field() {
        // A command line can hold anything, and what the user is shown is the
        // thing an attacker most wants to corrupt.
        let r = request(
            r#"{ "parameters": { "stage": "announce", "id": "z1", "peer":
                { "pid": 7, "cmdline": "sudo sh -c \"\"stage\":\"confirm\"\"" } } }"#,
        )
        .unwrap();
        assert_eq!(r.stage, Stage::Announce);
        assert_eq!(r.peer_cmdline, r#"sudo sh -c ""stage":"confirm"""#);
        assert!(request(r#"{"parameters":{"stage":"confirm"}}"#).is_none());
    }

    #[test]
    fn messages_are_split_at_the_nul_and_junk_is_skipped() {
        let mut stream: &[u8] = b"{\"a\": 1}\0junk\0\0{\"a\":2}\0";
        let mut a = || {
            next_message(&mut stream)
                .unwrap()
                .and_then(|m| m["a"].as_i64())
        };
        assert_eq!((a(), a(), a()), (Some(1), Some(2), None));
    }

    #[test]
    fn a_message_without_an_end_is_refused() {
        let mut stream: &[u8] = &vec![b'x'; 2 * FRAME_MAX as usize];
        assert!(next_message(&mut stream).is_err());
    }

    #[test]
    fn an_attempt_that_ended_in_an_error_is_not_a_refused_registration() {
        let json = r#"{"parameters":{"id":"q7","stage":"cancel","outcome":"error"}}"#;
        assert!(
            serde_json::from_str::<Value>(json)
                .unwrap()
                .get("error")
                .is_none()
        );
        let r = request(json).unwrap();
        assert_eq!((r.stage, r.outcome.as_str()), (Stage::Cancel, "error"));
    }

    #[test]
    fn a_match_must_answer_the_question_that_was_asked() {
        let exit = |json: &str| {
            Verdict::parse(&serde_json::from_str(json).unwrap(), "n1", true).map(|v| v.exit)
        };
        let result = |exit: i32, outcome: &str, nonce: &str| {
            format!(
                r#"{{"parameters":{{"event":"result","exit":{exit},"outcome":"{outcome}","nonce":"{nonce}"}}}}"#
            )
        };
        assert_eq!(exit(&result(0, "match", "n1")), Some(0));
        assert_eq!(exit(&result(0, "match", "n2")), Some(16));
        assert_eq!(exit(&result(0, "no_match", "n1")), Some(16));
        assert_eq!(exit(&result(11, "no_match", "n1")), Some(11));
        assert_eq!(
            exit(r#"{"parameters":{"event":"result","exit":0}}"#),
            Some(16)
        );
        assert_eq!(
            exit(r#"{"parameters":{"event":"result","outcome":"match","nonce":"n1"}}"#),
            Some(11)
        );
        assert_eq!(
            exit(r#"{"error":"se.meros.Face1.LockedOut","parameters":{}}"#),
            Some(15)
        );
        assert_eq!(exit(r#"{"error":"org.example.New"}"#), Some(11));
        assert_eq!(exit(r#"{"parameters":{"event":"progress"}}"#), None);
    }

    #[test]
    fn an_unknown_stage_is_ignored_rather_than_guessed() {
        assert_eq!(Stage::parse("allow"), None);
        assert_eq!(Stage::parse("confirm"), Some(Stage::Confirm));
        assert_eq!(Stage::parse("progress"), Some(Stage::Progress));
    }

    #[test]
    fn a_progress_frame_carries_the_engine_state() {
        let r = request(r#"{"parameters":{"id":"q7","stage":"progress","state":"dark"}}"#).unwrap();
        assert_eq!((r.stage, r.state.as_str()), (Stage::Progress, "dark"));
    }

    #[test]
    fn a_hint_refines_the_face_state_and_an_unknown_one_is_ignored() {
        let p = Progress::parse("face", Some("look_at_screen"));
        assert_eq!(p, Some(Progress::TurnToScreen));
        assert_eq!(p.unwrap().text(), "Look at the screen");
        assert!(p.unwrap().saw_face());
        assert_eq!(Progress::parse("face", Some("blink")), Some(Progress::Face));
        assert_eq!(
            Progress::parse("looking", Some("hold_still")),
            Some(Progress::Looking)
        );
        assert_eq!(Progress::parse("nope", None), None);
    }
}

// ── Verification, streamed ──────────────────────────────────────────────
//
// The lock screen used to fork `howdy-verify` per attempt and get one exit
// code back three seconds later. There was nothing to show the user in
// between, so the lock screen sat inert through the entire attempt and then
// either unlocked or did not.
//
// The face service streams `looking` / `dark` / `face` while the burst runs. Holding the
// connection here instead of forking a process turns that into something the
// UI can render, and costs one socket rather than an interpreter start.

/// What the daemon is doing right now. Carries no biometric content.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    /// Frames arriving, no face found yet. The user should move into frame.
    Looking,
    /// Not one frame in the burst carried usable illumination. NOT the
    /// user's fault and not the room's: this camera brings its own infrared
    /// light, so if nothing is lit then the emitter or the relay is wrong,
    /// and telling someone to reposition their face or turn a lamp on would
    /// be actively misleading.
    ///
    /// It used to be reported far more often than it was true. The face service latched
    /// this on the first frame that failed its darkness gate, and the first
    /// frame of every burst fails it -- the sensor has only just been
    /// streamed on -- so every attempt that simply found no face announced a
    /// lighting fault instead.
    Dark,
    /// A face was found and is being compared. Hold still.
    Face,
    /// A face is in view but turned away, so the face service will not compare it.
    TurnToScreen,
    /// A face is in view but moving, so the face service will not compare it yet.
    HoldStill,
    /// A face is in view but too far away to compare.
    MoveCloser,
}

impl Progress {
    /// Whether the face service saw a face at all in this state.
    pub fn saw_face(self) -> bool {
        !matches!(self, Progress::Looking | Progress::Dark)
    }

    /// What to tell the user. One wording, wherever the indicator appears.
    pub fn text(self) -> &'static str {
        match self {
            Progress::Looking => "Looking for you",
            // Never phrased as the user's fault: the emitter or the relay is
            // what is wrong, and telling somebody to move their face sends
            // them after nothing.
            Progress::Dark => "No infrared light",
            Progress::Face | Progress::HoldStill => "Hold still",
            Progress::TurnToScreen => "Look at the screen",
            Progress::MoveCloser => "Move closer",
        }
    }

    /// The engine state, refined by the face service's hint when it sent one. A hint
    /// this build does not know falls back to the state alone, so a newer
    /// daemon never breaks an older locker.
    pub fn parse(state: &str, hint: Option<&str>) -> Option<Progress> {
        let base = match state {
            "looking" => Progress::Looking,
            "dark" => Progress::Dark,
            "face" => Progress::Face,
            _ => return None,
        };
        Some(match (base, hint) {
            (Progress::Face, Some("look_at_screen")) => Progress::TurnToScreen,
            (Progress::Face, Some("hold_still")) => Progress::HoldStill,
            (Progress::Face, Some("move_closer")) => Progress::MoveCloser,
            _ => base,
        })
    }
}

/// A terminal verdict.
pub struct Verdict {
    /// The authoritative exit code, taken off the reply rather than derived.
    pub exit: i32,
    pub outcome: String,
    /// Whether a face was seen at any point in the burst.
    ///
    /// This is what separates "didn't recognise you" from "didn't see you",
    /// which send the user to completely different actions. The daemon knows
    /// which it was; the UI must not guess.
    pub saw_face: bool,
}

impl Verdict {
    /// The verdict in `message`, or `None` when it is not a final one.
    ///
    /// A match counts only when the whole reply agrees that it is one: the
    /// exit code, the outcome, and the nonce of the question asked here.
    fn parse(message: &Value, nonce: &str, saw_face: bool) -> Option<Verdict> {
        if message.get("error").is_some() {
            // Errors are refusals from before the camera opened. Map the ones
            // with distinct handling; anything unrecognised becomes 11, which
            // the caller treats as retryable. An unknown refusal must not
            // disable face unlock for the session.
            let name = text(message, "/error");
            let short = name.rsplit('.').next().unwrap_or(name);
            let exit = match short {
                "NoModel" | "RecipeMismatch" => 10,
                "Busy" | "Cooldown" => 14,
                "LockedOut" => 15,
                "Unavailable" => 1,
                "Denied" | "Replay" | "InvalidArgument" => 16,
                _ => 11,
            };
            return Some(Verdict {
                exit,
                outcome: short.to_string(),
                saw_face,
            });
        }
        if text(message, "/parameters/event") != "result" {
            return None;
        }
        let outcome = text(message, "/parameters/outcome");
        let mut exit = message
            .pointer("/parameters/exit")
            .and_then(Value::as_i64)
            .and_then(|exit| i32::try_from(exit).ok())
            .unwrap_or(11);
        if exit == 0 && (outcome != "match" || text(message, "/parameters/nonce") != nonce) {
            log::warn!("face: refused a match that does not answer this question");
            exit = 16;
        }
        Some(Verdict {
            exit,
            outcome: outcome.to_string(),
            saw_face,
        })
    }
}

fn nonce() -> std::io::Result<String> {
    use std::io::Read;
    let mut buf = [0u8; 12];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Register as the lock agent and keep the stream open.
///
/// The returned stream must be held for the whole lock episode: the face service treats
/// the connection itself as the registration, so dropping it deregisters. That
/// is what lets the daemon refuse unlock verification when no lock screen is
/// actually up.
pub fn register_lock() -> std::io::Result<UnixStream> {
    let mut stream = connect()?;
    send(
        &mut stream,
        &format!(
            "{{\"method\":\"{INTERFACE}.RegisterAgent\",\"more\":true,\
             \"parameters\":{{\"role\":\"lock\"}}}}"
        ),
    )?;
    // Only `still_registered` reads from here on. Non-blocking so that check
    // cannot park the face worker.
    stream.set_nonblocking(true)?;
    Ok(stream)
}

/// Whether the face service still holds a registration made by [`register_lock`].
///
/// A face service restart (every `nx` that touches it) closes the connection, and
/// with it the registration, while the lock screen holding it lives on. The face service
/// then refuses every unlock verification for the rest of that lock, and the
/// user types a password with face unlock looking enabled.
///
/// Reads and discards whatever is waiting (the face service's `{"ok":true}` reply to the
/// registration; nothing else is sent on it), because unread bytes would sit
/// in front of the end-of-file and hide it. Gone only on end-of-file or a real
/// error: a wrong "gone" makes the caller register again, which the face service refuses
/// while the old registration is alive.
pub fn still_registered(stream: &UnixStream) -> bool {
    let mut buf = [0u8; 256];
    let mut reader = stream;
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return false,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return true,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

/// Run one verification, reporting progress as it arrives.
pub fn verify(mut on_progress: impl FnMut(Progress)) -> std::io::Result<Verdict> {
    let mut stream = connect()?;
    let nonce = nonce()?;
    send(
        &mut stream,
        &format!(
            "{{\"method\":\"{INTERFACE}.Verify\",\"more\":true,\"parameters\":\
             {{\"purpose\":\"unlock\",\"nonce\":\"{nonce}\",\"progress\":true}}}}"
        ),
    )?;

    let mut reader = BufReader::new(stream);
    let mut saw_face = false;

    while let Some(message) = next_message(&mut reader)? {
        if let Some(verdict) = Verdict::parse(&message, &nonce, saw_face) {
            return Ok(verdict);
        }
        if text(&message, "/parameters/event") == "progress" {
            let state = text(&message, "/parameters/progress/state");
            let hint = text(&message, "/parameters/progress/hint");
            if let Some(state) = Progress::parse(state, Some(hint)) {
                saw_face |= state.saw_face();
                on_progress(state);
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "the face service closed without a verdict",
    ))
}
