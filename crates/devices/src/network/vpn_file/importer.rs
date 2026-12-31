//! NetworkManager's own importer, without NetworkManager.
//!
//! What reads a WireGuard or an OpenVPN file lives in `nmcli` and in the
//! plugin it loads. `nmcli connection import` also saves the result, for
//! everybody and ready to connect by itself, before anyone has seen what is
//! in the file. So it runs here on a socket of its own, with this module on
//! the other end in NetworkManager's place: it takes the connection that
//! `nmcli` wants saved, and ends it. Nothing reaches the system's bus, and
//! what the user is shown is what the importer made of the file.
//!
//! The plugin writes the keys that are in the file to files. Its home is a
//! folder in `$XDG_RUNTIME_DIR` that only the user can open, which is gone
//! when this is done.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use zbus::message::Type;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use super::Kind;
use crate::network::nm;
use crate::network::snapshot::Settings;

/// The importer reads a small file. One that takes longer reads something
/// else.
const PATIENCE: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(20);
/// The memory it may have. What a file names is read whole, and it may name
/// something without an end.
const MEMORY: u64 = 1 << 30;
/// The largest file it may write.
const WRITES: u64 = 16 << 20;
/// How much of what it says is read.
const WORDS: u64 = 8 << 10;

/// What came out: the connection, and the files with keys that it names.
pub struct Imported {
    pub settings: Settings,
    pub files: Vec<KeyFile>,
}

/// A key or a certificate that was in the file itself.
pub struct KeyFile {
    /// Where the connection says it is.
    pub at: PathBuf,
    pub contents: Vec<u8>,
}

/// Why there is nothing. `Said` has the importer's words, which may repeat
/// what is in the file: not for a log, and not for the screen.
pub enum Failed {
    NoImporter,
    Said(String),
    Broken(String),
}

impl From<std::io::Error> for Failed {
    fn from(e: std::io::Error) -> Self {
        Failed::Broken(format!("the importer did not run: {}", e.kind()))
    }
}

impl From<zbus::Error> for Failed {
    fn from(_: zbus::Error) -> Self {
        // It may have a message in it.
        Failed::Broken("the importer did not answer".into())
    }
}

/// A folder that only the user can open, until this is dropped.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> std::io::Result<Folder> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let base = posture_base_core::paths::runtime_dir().unwrap_or_else(std::env::temp_dir);
        let path = base.join(format!("posture-vpn-{}-{n}", std::process::id()));
        // One left by a crash. Another user's cannot be removed, and then
        // the next line fails.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Folder(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Ends the importer however this ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What the importer makes of `file`. Blocking.
pub fn import(kind: Kind, file: &Path, folder: &Folder) -> Result<Imported, Failed> {
    import_with("nmcli", kind, file, folder)
}

pub(super) fn import_with(
    nmcli: &str,
    kind: Kind,
    file: &Path,
    folder: &Folder,
) -> Result<Imported, Failed> {
    let socket = folder.path().join("bus");
    let home = folder.path().join("home");
    std::fs::create_dir(&home)?;
    let settings = zbus::block_on(async {
        let listener = tokio::net::UnixListener::bind(&socket)?;
        let child = Command::new(nmcli)
            .args(["connection", "import", "type", kind.nm_name(), "file"])
            .arg(file)
            .env("DBUS_SYSTEM_BUS_ADDRESS", address(&socket))
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env_remove("NM_CERT_PATH")
            .env_remove("LANGUAGE")
            .env("LC_ALL", "C.UTF-8")
            .current_dir(&home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Failed::NoImporter,
                _ => e.into(),
            })?;
        let mut child = Running(child);
        // It has read nothing yet: it waits for the bus first.
        posture_base_core::spawn::confine(&child.0, MEMORY, WRITES);
        stand_in(&listener, &mut child).await
    })?;
    Ok(Imported {
        settings,
        files: key_files(&home),
    })
}

/// D-Bus wants everything but these escaped in an address.
fn address(socket: &Path) -> String {
    use std::fmt::Write;
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("unix:path=");
    for &b in socket.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_/.".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02x}");
        }
    }
    out
}

/// Wait for what `next` gives, unless the importer ends or takes too long.
async fn or_ended<T>(
    next: impl Future<Output = T>,
    child: &mut Running,
    deadline: Instant,
) -> Result<T, Failed> {
    tokio::pin!(next);
    loop {
        tokio::select! {
            got = &mut next => return Ok(got),
            () = tokio::time::sleep(LOOK_EVERY) => {}
        }
        if child.0.try_wait()?.is_some() {
            let mut said = String::new();
            if let Some(err) = child.0.stderr.take() {
                let _ = err.take(WORDS).read_to_string(&mut said);
            }
            return Err(Failed::Said(said));
        }
        if Instant::now() > deadline {
            return Err(Failed::Broken("the importer did not end".into()));
        }
    }
}

/// Be the bus and NetworkManager for one program, until it adds a
/// connection.
async fn stand_in(
    listener: &tokio::net::UnixListener,
    child: &mut Running,
) -> Result<Settings, Failed> {
    let deadline = Instant::now() + PATIENCE;
    let (stream, _) = or_ended(listener.accept(), child, deadline).await??;
    let greet = zbus::connection::Builder::unix_stream(stream)
        .server(zbus::Guid::generate())?
        .p2p()
        // It says its first word at once, before a stream made later hears.
        .build_message_stream();
    let mut calls = or_ended(greet, child, deadline).await??;
    let conn = zbus::Connection::from(&calls);
    while let Some(Ok(call)) = or_ended(calls.next(), child, deadline).await? {
        let header = call.header();
        if header.message_type() != Type::MethodCall {
            continue;
        }
        let answered = match header.member().map(|m| m.as_str()).unwrap_or_default() {
            "Hello" => conn.reply(&header, &":1.2").await,
            "AddMatch" | "RemoveMatch" => conn.reply(&header, &()).await,
            "GetNameOwner" => conn.reply(&header, &":1.1").await,
            "GetManagedObjects" => conn.reply(&header, &objects()?).await,
            "GetPermissions" => {
                let none: HashMap<&str, &str> = HashMap::new();
                conn.reply(&header, &none).await
            }
            // There is no answer: it is ended instead.
            "AddConnection" | "AddConnectionUnsaved" => {
                return Ok(call.body().deserialize::<Settings>()?);
            }
            "AddConnection2" => {
                type Args = (Settings, u32, HashMap<String, OwnedValue>);
                return Ok(call.body().deserialize::<Args>()?.0);
            }
            _ => {
                let error = "org.freedesktop.DBus.Error.UnknownMethod";
                conn.reply_error(&header, error, &"not here").await
            }
        };
        if answered.is_err() {
            break;
        }
    }
    // It hung up, and says why as it ends.
    or_ended(std::future::pending(), child, deadline).await
}

type Objects<'a> = HashMap<ObjectPath<'a>, HashMap<&'a str, HashMap<&'a str, Value<'a>>>>;

/// A NetworkManager that runs and has nothing.
fn objects() -> Result<Objects<'static>, zbus::Error> {
    let manager = HashMap::from([
        ("Version", Value::from("1.0.0")),
        ("NetworkingEnabled", Value::from(true)),
        ("Startup", Value::from(false)),
        ("State", Value::from(70u32)),
    ]);
    let settings = HashMap::from([
        ("CanModify", Value::from(true)),
        ("Connections", Value::from(Vec::<ObjectPath>::new())),
    ]);
    Ok(HashMap::from([
        (
            ObjectPath::try_from(nm::MANAGER_PATH)?,
            HashMap::from([(nm::IFACE_MANAGER, manager)]),
        ),
        (
            ObjectPath::try_from(nm::SETTINGS_PATH)?,
            HashMap::from([(nm::IFACE_SETTINGS, settings)]),
        ),
    ]))
}

/// The files that the plugin wrote.
fn key_files(home: &Path) -> Vec<KeyFile> {
    let dir = home.join("data").join(super::KEYS);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            Some(KeyFile {
                contents: std::fs::read(e.path()).ok()?,
                at: e.path(),
            })
        })
        .collect()
}
