//! Which services outside Posture may help with a login: the face service and
//! the sudo card's PAM module. docs/AUTH_PROVIDERS.md is the guide.
//!
//! Both are off until `/etc/posture/auth-providers.json` names them. That file
//! belongs to the system on purpose: whoever answers on the face socket can
//! open the lock screen, and whoever is behind the sudo card is sent a typed
//! password. So it is not a setting, no environment variable moves it, and a
//! file that somebody other than root could have written counts as absent.
//!
//! Every fault here turns a provider off, and off means the password.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

const CONFIG: &str = "/etc/posture/auth-providers.json";

/// The version of both protocols this build speaks.
const PROTOCOL: u64 = 1;

/// Larger than any real file by far.
const CONFIG_MAX: u64 = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthProviders {
    /// The face service's session socket (docs/protocols/FACE.md).
    pub face: Option<PathBuf>,
    /// The name, under `$XDG_RUNTIME_DIR`, of the socket the sudo card listens
    /// on (docs/protocols/SUDO_CARD.md).
    pub sudo_card: Option<String>,
}

/// What this computer's system configuration turns on. Read once per process.
pub fn get() -> &'static AuthProviders {
    static HERE: OnceLock<AuthProviders> = OnceLock::new();
    HERE.get_or_init(|| match read(Path::new(CONFIG), 0) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AuthProviders::default(),
        Err(e) => {
            log::warn!("auth providers: {CONFIG} ignored: {e}");
            AuthProviders::default()
        }
    })
}

/// The file's text, when only `owner` can have written it. Asked of the open
/// file and not of the path, so it cannot be swapped in between; NixOS keeps
/// it behind symlinks, which are followed.
fn read(path: &Path, owner: u32) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    let refused = |why| {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            why,
        ))
    };
    if !meta.is_file() {
        return refused("not a file");
    }
    if meta.uid() != owner {
        return refused("not owned by root");
    }
    if meta.mode() & 0o022 != 0 {
        return refused("writable by others than root");
    }
    let mut text = String::new();
    file.take(CONFIG_MAX).read_to_string(&mut text)?;
    Ok(text)
}

/// One provider that is wrong does not turn the other off.
fn parse(text: &str) -> AuthProviders {
    let config: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            log::warn!("auth providers: {CONFIG} ignored: {e}");
            return AuthProviders::default();
        }
    };
    let entry = |key: &str, valid: fn(&str) -> bool| {
        let entry = config.get(key).filter(|v| !v.is_null())?;
        if entry.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
            log::warn!("auth providers: {key} is off: this Posture speaks protocol {PROTOCOL}");
            return None;
        }
        match entry.get("socket").and_then(Value::as_str) {
            Some(socket) if valid(socket) => Some(socket.to_string()),
            _ => {
                log::warn!("auth providers: {key} is off: its socket is missing or not valid");
                None
            }
        }
    };
    AuthProviders {
        face: entry("face", |s| s.starts_with('/')).map(PathBuf::from),
        sudo_card: entry("sudo_card", is_socket_name),
    }
}

/// A bare file name ending in `.sock`. The listener removes what is there
/// before it binds, so the name must not reach another folder, or the
/// session's `bus`.
fn is_socket_name(name: &str) -> bool {
    name.strip_suffix(".sock").is_some_and(|stem| {
        !stem.is_empty()
            && !stem.starts_with('.')
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    })
}

/// The uid on the other end, or `None` when the kernel will not say. For a
/// connection we made it is whoever called `listen`: systemd, for a socket
/// unit of the system.
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a live socket, and a buffer of the length given.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (rc == 0).then_some(cred.uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn both_are_off_until_named() {
        for text in ["", "{}", "[]", "null", r#"{"face":null}"#, "not json"] {
            assert_eq!(parse(text), AuthProviders::default(), "{text}");
        }
    }

    #[test]
    fn a_named_provider_is_on() {
        let p = parse(
            r#"{ "face": { "protocol": 1, "socket": "/run/example-face/session.sock" },
                 "sudo_card": { "protocol": 1, "socket": "posture-sudo.sock" } }"#,
        );
        assert_eq!(
            p.face.as_deref(),
            Some(Path::new("/run/example-face/session.sock"))
        );
        assert_eq!(p.sudo_card.as_deref(), Some("posture-sudo.sock"));
    }

    #[test]
    fn a_wrong_provider_is_off_and_leaves_the_other() {
        for face in [
            r#"{"protocol":2,"socket":"/run/f.sock"}"#,
            r#"{"socket":"/run/f.sock"}"#,
            r#"{"protocol":1}"#,
            r#"{"protocol":1,"socket":"run/f.sock"}"#,
            r#"{"protocol":1,"socket":""}"#,
            r#""/run/f.sock""#,
        ] {
            let p = parse(&format!(
                r#"{{"face":{face},"sudo_card":{{"protocol":1,"socket":"a.sock"}}}}"#
            ));
            assert_eq!(p.face, None, "{face}");
            assert!(p.sudo_card.is_some(), "{face}");
        }
    }

    #[test]
    fn the_card_listens_only_on_a_socket_name_of_its_own() {
        assert!(is_socket_name("posture-sudo.sock"));
        for bad in [
            "",
            ".sock",
            "..sock",
            "bus",
            "../bus.sock",
            "/run/x.sock",
            "a/b.sock",
            "a b.sock",
        ] {
            assert!(!is_socket_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_file_somebody_else_could_write_is_refused() {
        let dir = std::env::temp_dir().join(format!("posture-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth-providers.json");
        std::fs::write(&path, "{}").unwrap();
        let mode = |m| std::fs::set_permissions(&path, PermissionsExt::from_mode(m)).unwrap();
        let me = std::fs::metadata(&path).unwrap().uid();

        mode(0o644);
        assert_eq!(read(&path, me).unwrap(), "{}");
        assert!(read(&path, me + 1).is_err(), "another owner");
        mode(0o664);
        assert!(read(&path, me).is_err(), "group");
        mode(0o646);
        assert!(read(&path, me).is_err(), "everybody");
        assert!(read(&dir, me).is_err(), "a folder");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_kernel_names_the_peer() {
        let (a, _b) = UnixStream::pair().unwrap();
        // SAFETY: no arguments, cannot fail.
        assert_eq!(peer_uid(&a), Some(unsafe { libc::getuid() }));
    }
}
