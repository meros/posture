//! Settings put away for something that needs the screen: a file dialog, a
//! terminal, another window.
//!
//! Settings is a surface above all windows and has the keyboard, so nothing
//! under it can be used. [`choose_file`] and [`run`] hide it, wait, and open
//! it again on the same page with the focus on the same button, also when
//! nothing was chosen. [`step_aside`] is what both are made of.
//!
//! Nothing waits for something that never ends: settings opened by hand in
//! the meantime are simply open, and after a while they are let go of like
//! any closed settings (`SettingsWindow::is_away`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};

/// Opens settings again when it goes: whatever way the wait ends, an error
/// too, it comes back.
pub struct Back(Option<Box<dyn FnOnce()>>);

impl Back {
    pub fn new(open: impl FnOnce() + 'static) -> Back {
        Back(Some(Box::new(open)))
    }

    /// For a page that is in no settings window (a preview, a test).
    pub fn nowhere() -> Back {
        Back(None)
    }
}

impl Drop for Back {
    fn drop(&mut self) {
        if let Some(open) = self.0.take() {
            open();
        }
    }
}

/// What to do once settings are off the screen.
pub type Go = Box<dyn FnOnce(Back)>;
type Host = Rc<dyn Fn(&gtk4::Widget, Go)>;

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

/// The settings window says how it is put away: it hides, and runs the `Go`
/// when it is gone. The newest window counts.
pub fn set_host(leave: impl Fn(&gtk4::Widget, Go) + 'static) {
    HOST.set(Some(Rc::new(leave)));
}

/// Hide settings, then `go`. They open again, on `from`, when the [`Back`] is
/// dropped.
pub fn step_aside(from: &impl IsA<gtk4::Widget>, go: impl FnOnce(Back) + 'static) {
    let host = HOST.with_borrow(Clone::clone);
    match host {
        Some(leave) => leave(from.as_ref(), Box::new(go)),
        None => go(Back::nowhere()),
    }
}

/// Ask for a file with `dialog`; `chosen` gets it. After Cancel it is not
/// called.
pub fn choose_file(
    from: &impl IsA<gtk4::Widget>,
    dialog: gtk4::FileDialog,
    chosen: impl FnOnce(PathBuf) + 'static,
) {
    step_aside(from, move |back| {
        dialog.open(
            None::<&gtk4::Window>,
            None::<&gio::Cancellable>,
            move |result| {
                let _back = back;
                match result {
                    Ok(file) => {
                        if let Some(path) = file.path() {
                            chosen(path);
                        }
                    }
                    // Cancelled is the usual outcome and not worth a line;
                    // anything else is.
                    Err(e) if e.matches(gtk4::DialogError::Dismissed) => {}
                    Err(e) => log::warn!("settings: file dialog: {e}"),
                }
            },
        );
    });
}

/// Run `command` (a terminal, a program with a window of its own) until it
/// ends; `ended` hears whether it ended well.
pub fn run(from: &impl IsA<gtk4::Widget>, command: &[&OsStr], ended: impl FnOnce(bool) + 'static) {
    let command: Vec<std::ffi::OsString> = command.iter().map(|&a| a.to_owned()).collect();
    step_aside(from, move |back| {
        let args: Vec<&OsStr> = command.iter().map(|a| a.as_os_str()).collect();
        match gio::Subprocess::newv(&args, gio::SubprocessFlags::NONE) {
            Ok(child) => {
                let c = child.clone();
                child.wait_async(
                    None::<&gio::Cancellable>,
                    move |r: Result<(), glib::Error>| {
                        let _back = back;
                        ended(r.is_ok() && c.is_successful());
                    },
                );
            }
            Err(e) => {
                log::warn!("settings: {}: {e}", args[0].display());
                ended(false);
            }
        }
    });
}
