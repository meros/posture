//! POSIX process-group helpers for cancellable child processes, and whether a
//! program is installed ([`on_path`]).
//!
//! Spawning a shell command (`sh -c ...`) often creates grandchild processes
//! (pipelines, compilers, background subshells). Putting the child into its own
//! process group via [`become_process_group_leader`] inside `pre_exec` lets
//! [`kill_process_group`] terminate the entire process tree atomically without
//! leaving orphans behind, while [`wait_without_reap`] waits for exit without
//! releasing the PID back to the OS until the kill guard has been cleared.

use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::PermissionsExt as _;

/// Whether `program` is an executable in one of `PATH`'s folders.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| is_in(&path, program))
}

fn is_in(path: &OsStr, program: &str) -> bool {
    std::env::split_paths(path).any(|dir| {
        std::fs::metadata(dir.join(program))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// Place the current process into a new process group whose PGID equals its
/// own PID (`setpgid(0, 0)`). Safe to call inside `CommandExt::pre_exec`
/// because `setpgid` is async-signal-safe.
pub fn become_process_group_leader() -> io::Result<()> {
    // SAFETY: `setpgid(0, 0)` is async-signal-safe per POSIX.1-2008 and has no
    // memory preconditions.
    let rc = unsafe { libc::setpgid(0, 0) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Send `SIGKILL` to every process in the process group `pgid`.
///
/// Silently ignores `ESRCH` (process group already gone).
pub fn kill_process_group(pgid: u32) {
    let Ok(pid) = i32::try_from(pgid) else {
        return;
    };
    if pid <= 0 {
        return;
    }
    // SAFETY: `kill(-pid, SIGKILL)` targets process group `pid` (always > 0, so
    // `-pid` is never -1 or 0).
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
}

/// Block until child `pid` has exited, **without** reaping its zombie entry
/// (`waitid(P_PID, pid, ..., WEXITED | WNOWAIT)`).
///
/// Leaving the zombie unreaped guarantees the kernel cannot recycle `pid`
/// while callers still hold a kill handle to its process group. Call
/// `Child::wait()` afterward to reap.
pub fn wait_without_reap(pid: u32) -> io::Result<()> {
    if pid == 0 {
        return Ok(());
    }
    loop {
        // SAFETY: zero-initialized `siginfo_t` is valid as an out-parameter for
        // `waitid`.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` points to valid stack storage for `siginfo_t`.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(err);
    }
}

/// Whether process `pid` still exists and is not a zombie (used in tests to
/// verify zero orphan or surviving child processes after cancellation).
pub fn is_alive(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    if raw <= 0 {
        return false;
    }
    // Check `/proc/<pid>/stat` when available so zombies don't look alive.
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some(after_comm) = stat.rfind(") ")
    {
        let state = stat[after_comm + 2..].chars().next();
        if matches!(state, Some('Z' | 'X')) {
            return false;
        }
    }
    // SAFETY: signal 0 tests process existence without delivering a signal.
    unsafe { libc::kill(raw, 0) == 0 }
}

/// Send `signal` to every process of this user that runs `program` and
/// expects that signal, and say how many there were. One that does not is
/// left alone: most signals end such a process.
pub fn signal_program(program: &str, signal: i32) -> usize {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: `getuid` has no preconditions and cannot fail.
    let me = unsafe { libc::getuid() };
    let Ok(all) = std::fs::read_dir("/proc") else {
        return 0;
    };
    all.flatten()
        .filter(|entry| {
            let dir = entry.path();
            entry.metadata().is_ok_and(|m| m.uid() == me)
                && std::fs::read_to_string(dir.join("comm"))
                    .is_ok_and(|comm| program_name(&comm) == program)
                && std::fs::read_to_string(dir.join("status"))
                    .is_ok_and(|status| expects(&status, signal))
        })
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        // SAFETY: `kill` takes any pid; a process that is gone is an error.
        .filter(|pid| unsafe { libc::kill(*pid, signal) } == 0)
        .count()
}

/// The program a `/proc/<pid>/comm` names. A Nix wrapper's is
/// `.kitty-wrapped`, cut at 15 characters.
fn program_name(comm: &str) -> &str {
    let name = comm.trim();
    match name.strip_prefix('.') {
        Some(wrapped) => wrapped.split("-wrap").next().unwrap_or(wrapped),
        None => name,
    }
}

/// Whether a `/proc/<pid>/status` says that `signal` does not end the
/// process: it has a handler (`SigCgt`), or holds the signal back to read it
/// from a file descriptor (`SigBlk`), as kitty does.
fn expects(status: &str, signal: i32) -> bool {
    status
        .lines()
        .filter_map(|line| {
            line.strip_prefix("SigCgt:")
                .or_else(|| line.strip_prefix("SigBlk:"))
        })
        .filter_map(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .any(|mask| mask >> (signal - 1) & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_an_executable_file_in_any_of_the_folders() {
        let base = std::env::temp_dir().join(format!("posture-on-path-{}", std::process::id()));
        let (empty, bin) = (base.join("empty"), base.join("bin"));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(bin.join("folder")).unwrap();
        for (name, mode) in [("tool", 0o755), ("notes", 0o644)] {
            std::fs::write(bin.join(name), "").unwrap();
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(bin.join(name), mode).unwrap();
        }
        let path = std::env::join_paths([&empty, &bin]).unwrap();
        assert!(is_in(&path, "tool"));
        assert!(!is_in(&path, "notes"));
        assert!(!is_in(&path, "folder"));
        assert!(!is_in(&path, "missing"));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_program_is_known_in_its_nix_wrapper() {
        assert_eq!(program_name("kitty\n"), "kitty");
        assert_eq!(program_name(".kitty-wrapped\n"), "kitty");
        assert_eq!(program_name(".ghostty-wrappe\n"), "ghostty");
    }

    #[test]
    fn a_signal_goes_only_to_a_process_that_expects_it() {
        assert!(expects("Name:\tx\nSigCgt:\t0000000000000200\n", 10));
        assert!(!expects("SigCgt:\t0000000000000200\n", 12));
        assert!(expects(
            "SigBlk:\t0000000000000200\nSigCgt:\t0000000000000000\n",
            10
        ));
        assert!(!expects("Name:\tx\n", 10));

        // `sleep` does not expect it, so the signal would end it.
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let comm = format!("/proc/{}/comm", child.id());
        while std::fs::read_to_string(&comm).unwrap().trim() != "sleep" {
            std::thread::yield_now();
        }
        assert_eq!(signal_program("sleep", libc::SIGUSR1), 0);
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
