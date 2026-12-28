//! What the System tab shows. The reads block, so they run on a worker
//! thread; the parsing is pure and tested. `POSTURE_SYSTEM_FIXTURE=1` replaces
//! the read with a made-up machine, for pictures.

use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub mount: &'static str,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub host: String,
    /// The NixOS version, or the distribution's name elsewhere.
    pub version: Option<String>,
    /// The commit this Posture was built from.
    pub shell: String,
    pub kernel: Option<String>,
    pub uptime_s: Option<u64>,
    pub disks: Vec<Disk>,
    /// Available and total memory, in bytes.
    pub memory: Option<(u64, u64)>,
}

pub fn read(nixos: bool) -> Facts {
    if posture_base_core::demo::var("POSTURE_SYSTEM_FIXTURE").is_some() {
        return made_up();
    }
    let text = |path: &str| std::fs::read_to_string(Path::new(path)).ok();
    Facts {
        host: text("/proc/sys/kernel/hostname")
            .map(|h| h.trim().to_string())
            .unwrap_or_default(),
        version: if nixos {
            text("/run/current-system/nixos-version").map(|v| v.trim().to_string())
        } else {
            text("/etc/os-release").as_deref().and_then(os_name)
        },
        shell: posture_base_core::build::rev()
            .map_or("a build of your own", |r| r.get(..7).unwrap_or(r))
            .to_string(),
        kernel: text("/proc/sys/kernel/osrelease").map(|k| k.trim().to_string()),
        uptime_s: text("/proc/uptime").as_deref().and_then(uptime),
        disks: ["/", "/nix"].into_iter().filter_map(disk).collect(),
        memory: text("/proc/meminfo").as_deref().and_then(meminfo),
    }
}

/// The distribution's name from `/etc/os-release`: `PRETTY_NAME`, or `NAME`.
fn os_name(text: &str) -> Option<String> {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim_matches(['"', '\'']).to_string())
            .filter(|v| !v.is_empty())
    };
    field("PRETTY_NAME").or_else(|| field("NAME"))
}

/// `MemAvailable` and `MemTotal` from `/proc/meminfo`, in bytes.
fn meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
            .map(|kib| kib * 1024)
    };
    Some((field("MemAvailable")?, field("MemTotal")?))
}

/// The first field of `/proc/uptime`, whole seconds.
fn uptime(text: &str) -> Option<u64> {
    let secs: f64 = text.split_whitespace().next()?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
}

fn disk(mount: &'static str) -> Option<Disk> {
    let path = std::ffi::CString::new(mount).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `st` is a valid out-pointer.
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    Some(Disk {
        mount,
        free: st.f_bavail as u64 * frsize,
        total: st.f_blocks as u64 * frsize,
    })
}

fn made_up() -> Facts {
    let disk = |mount| Disk {
        mount,
        free: 182 << 30,
        total: 476 << 30,
    };
    Facts {
        host: "example-laptop".into(),
        version: Some("26.11.20260925.e94cb15".into()),
        shell: "7374675".into(),
        kernel: Some("7.2.7".into()),
        uptime_s: Some(3 * 86_400 + 4 * 3600 + 1200),
        disks: vec![disk("/"), disk("/nix")],
        memory: Some((21 << 30, 31 << 30)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_distribution_is_its_pretty_name() {
        let arch = "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n";
        assert_eq!(os_name(arch).as_deref(), Some("Arch Linux"));
        assert_eq!(os_name("NAME=Void\n").as_deref(), Some("Void"));
        assert_eq!(os_name("ID=x\nPRETTY_NAME=\"\"\n"), None);
    }

    #[test]
    fn this_machine_has_facts() {
        let f = read(false);
        assert!(!f.host.is_empty() && f.kernel.is_some() && f.memory.is_some());
        assert_eq!(f.disks[0].mount, "/");
    }

    #[test]
    fn proc_files() {
        let mem = "MemTotal:       32000000 kB\nMemFree:  100 kB\nMemAvailable:   16000000 kB\n";
        assert_eq!(meminfo(mem), Some((16_000_000 * 1024, 32_000_000 * 1024)));
        assert_eq!(meminfo("MemTotal: 1 kB\n"), None);
        assert_eq!(uptime("273600.52 1000000.00\n"), Some(273_600));
        assert_eq!(uptime("nope"), None);
    }
}
