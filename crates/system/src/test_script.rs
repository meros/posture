//! A program for a test to start.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Write `script` to `path`, ready to be started.
///
/// Another process writes it. While this one has the file open, a child that
/// a test beside this one starts gets a copy of that, and keeps it until it
/// runs its own program: until then the kernel refuses to start the script
/// ("Text file busy").
pub fn write(path: &Path, script: &str) {
    let mut writer = Command::new("sh")
        .args(["-c", r#"cat >"$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = writer.stdin.take().unwrap();
    to.write_all(script.as_bytes()).unwrap();
    drop(to);
    assert!(writer.wait().unwrap().success(), "{}", path.display());
}
