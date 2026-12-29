//! The last lines this process logged, kept in memory for a report.
//!
//! A report is filed from the panel process, and the lines that explain a
//! problem are the ones it logged just before. The journal has them too, but
//! reading it back means a subprocess, a unit name that differs between the
//! session and the harness, and nothing at all when the process runs outside
//! systemd. So the logger keeps its own tail.
//!
//! `RUST_LOG` still decides what reaches stderr, exactly as `env_logger` did;
//! the ring takes info and above regardless, because the default filter is
//! errors only and a report of errors alone leaves out what led to them.

use std::collections::VecDeque;
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

/// How many lines the ring holds. A report takes the last
/// `LOG_LINES` (crates/quality/src/mod.rs).
const CAPACITY: usize = 200;

static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

struct Ring {
    inner: env_logger::Logger,
}

impl Log for Ring {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Info || self.inner.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if self.inner.matches(record) {
            self.inner.log(record);
        }
        if record.level() <= Level::Info {
            push(line(record));
        }
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

fn line(record: &Record) -> String {
    let time = glib::DateTime::now_local()
        .and_then(|t| t.format("%H:%M:%S"))
        .map(|s| s.to_string())
        .unwrap_or_default();
    format!(
        "{time} {:<5} {}: {}",
        record.level(),
        record.target(),
        record.args()
    )
}

fn push(line: String) {
    let Ok(mut lines) = LINES.lock() else {
        return;
    };
    lines.push_back(line);
    while lines.len() > CAPACITY {
        lines.pop_front();
    }
}

/// Install the logger: `env_logger` as before, plus the ring.
pub fn init() {
    install(env_logger::Builder::from_default_env().build());
}

/// [`init`], with `filter` in force when `RUST_LOG` is unset: for a process
/// whose every line is an event worth keeping in the journal (the polkit
/// agent), where the env_logger default of errors only hid why a request
/// failed.
pub fn init_with_default(filter: &str) {
    install(
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(filter)).build(),
    );
}

fn install(inner: env_logger::Logger) {
    let max = inner.filter().max(LevelFilter::Info);
    if log::set_boxed_logger(Box::new(Ring { inner })).is_ok() {
        log::set_max_level(max);
    }
}

/// The last `n` lines, oldest first.
pub fn tail(n: usize) -> Vec<String> {
    let Ok(lines) = LINES.lock() else {
        return Vec::new();
    };
    lines
        .iter()
        .skip(lines.len().saturating_sub(n))
        .cloned()
        .collect()
}

/// `text` for the log, with what stands between quotes left out. The log
/// goes along with a report, and what a service or the compositor quotes is a
/// name: a network, a file, a workspace.
///
/// A `'` opens a quote only at the start of a word and closes one only at the
/// end of a word, so an apostrophe is neither. A quote that is not closed
/// runs to the end.
pub fn unnamed(text: &str) -> String {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut before = None;
    while let Some(c) = chars.next() {
        out.push(c);
        let close = match c {
            '"' | '`' => c,
            '\'' if !word(before) => c,
            '“' => '”',
            '‘' => '’',
            _ => {
                before = Some(c);
                continue;
            }
        };
        out.push('…');
        while let Some(c) = chars.next() {
            if c == close && !(matches!(c, '\'' | '’') && word(chars.peek().copied())) {
                out.push(c);
                break;
            }
        }
        before = Some(close);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_quoted_is_not_logged() {
        for (said, logged) in [
            (
                "Connection 'Ada's net' is not available on device wlan0",
                "Connection '…' is not available on device wlan0",
            ),
            (
                "Unable to access background file \"/home/ada/x.png\": no",
                "Unable to access background file \"…\": no",
            ),
            ("“Office VPN” is not active", "“…” is not active"),
            ("it can't, and `won't`", "it can't, and `…`"),
            ("cut off: 'Ada's ne", "cut off: '…"),
            ("no quotes", "no quotes"),
        ] {
            assert_eq!(unnamed(said), logged);
        }
    }
}
