//! Finding the compositor's socket.

use std::fs;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::SystemTime;

use swayipc::Connection;

/// Open an IPC connection, surviving a sway that restarted under us.
///
/// swayipc resolves the socket from `I3SOCK`/`SWAYSOCK`, and a process keeps
/// the environment it was started with. When systemd restarts posture
/// during a session handover, that variable can still name the *previous*
/// sway's socket: the file is gone, every reconnect fails the same way, and
/// the bar sits there with an empty workspace strip (seen 2026-08-19).
///
/// So the environment is a hint rather than the answer. Try it first — it is
/// right in the normal case and costs one connect — then any
/// `sway-ipc.*.sock` actually lying in `$XDG_RUNTIME_DIR`, newest first. A
/// live socket accepts and a stale one refuses, which is the whole test.
pub fn connect() -> Result<Connection, swayipc::Error> {
    connect_stream().map(Connection::from)
}

/// [`connect`], the bare socket: for a caller that sets a time limit on it.
pub(in crate::sway) fn connect_stream() -> Result<UnixStream, swayipc::Error> {
    first_live(socket_candidates()).map(|(_, stream)| stream)
}

/// The path of the socket [`connect`] would use now.
pub fn live_socket() -> Option<PathBuf> {
    first_live(socket_candidates()).ok().map(|(path, _)| path)
}

/// The first path that somebody answers on.
pub(super) fn first_live(paths: Vec<PathBuf>) -> Result<(PathBuf, UnixStream), swayipc::Error> {
    let mut failure = None;
    for path in paths {
        match UnixStream::connect(&path) {
            Ok(stream) => return Ok((path, stream)),
            Err(e) => failure = Some(e),
        }
    }
    Err(failure.map_or(swayipc::Error::SocketNotFound, swayipc::Error::Io))
}

/// The environment's socket paths, then the runtime directory's.
pub(super) fn socket_candidates() -> Vec<PathBuf> {
    let env = ["I3SOCK", "SWAYSOCK"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    order_candidates(env, runtime_dir_sockets())
}

/// Every `sway-ipc.<uid>.<pid>.sock` in `$XDG_RUNTIME_DIR`, with the mtime
/// that orders them. Unreadable directory or entry: skip it, the caller
/// still has the environment's path to try.
fn runtime_dir_sockets() -> Vec<(SystemTime, PathBuf)> {
    let Some(dir) = crate::paths::runtime_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("sway-ipc.") && name.ends_with(".sock")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect()
}

/// Order to try paths in: the environment's first, then the discovered ones
/// newest-mtime first — the newest socket belongs to the sway still running.
/// A discovered path equal to an environment one drops out, so the failing
/// path is not retried under a second name.
pub(super) fn order_candidates(
    env: Vec<PathBuf>,
    mut found: Vec<(SystemTime, PathBuf)>,
) -> Vec<PathBuf> {
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut paths = env;
    for (_, path) in found {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// A variable of the environment the compositor was started with, which is
/// what a command it runs gets. None when it runs as somebody else.
pub fn compositor_var(name: &str) -> Option<String> {
    use std::os::fd::AsRawFd;

    let stream = connect_stream().ok()?;
    // SAFETY: `ucred` is plain integers, for which zero is a value.
    let mut peer: libc::ucred = unsafe { std::mem::zeroed() };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the socket is open, and the pointers are to `peer` and to its
    // size, which outlive the call.
    let got = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &raw mut size,
        )
    };
    if got != 0 {
        return None;
    }
    let environ = fs::read(format!("/proc/{}/environ", peer.pid)).ok()?;
    var_in(&environ, name)
}

fn var_in(environ: &[u8], name: &str) -> Option<String> {
    environ.split(|b| *b == 0).find_map(|entry| {
        let value = entry.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
        String::from_utf8(value.to_vec()).ok()
    })
}

#[test]
fn a_variable_is_read_by_its_whole_name() {
    let environ = b"XPATH=/no\0PATHS=/no\0PATH=/bin:/usr/bin\0EMPTY=\0";
    assert_eq!(var_in(environ, "PATH").as_deref(), Some("/bin:/usr/bin"));
    assert_eq!(var_in(environ, "EMPTY").as_deref(), Some(""));
    assert_eq!(var_in(environ, "ATH"), None);
}
