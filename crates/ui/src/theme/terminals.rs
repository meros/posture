//! The shell's colours, written for terminals.
//!
//! One file for each terminal the person has switched on
//! (`look.colours_*`), in `$XDG_STATE_HOME/posture/colours`, which their own
//! config includes. That config is theirs: nothing here opens it. A terminal
//! that is switched off keeps its last file, because foot and kitty complain
//! about an include that is not there.
//!
//! Alacritty follows the file by itself. The others are told with the signal
//! their manual names, and only a process that expects that signal gets it:
//! to one that does not, it is the end.
//!
//! Another terminal is one more entry in [`ALL`] and its template.

use std::fmt::Write as _;
use std::path::PathBuf;

use posture_base_core::{fs, paths, process};
use posture_model::store::Look;
use posture_tokens::{Inputs, Mode, Rgb, Terminal as Colours, terminal};

/// SIGUSR1 and SIGUSR2 on every Linux that GTK runs on but MIPS.
const USR1: i32 = 10;
const USR2: i32 = 12;

pub struct Terminal {
    /// The program's name, which its process has.
    pub program: &'static str,
    file: &'static str,
    /// Where its own config is, under `~/.config`.
    pub config: &'static str,
    /// The line for that config; `{}` is the file.
    include: &'static str,
    /// The signal that makes open windows take the colours of a mode.
    signal: fn(Mode) -> Option<i32>,
    template: fn(&Palettes) -> String,
    pub get: fn(&Look) -> bool,
    pub set: fn(&mut Look, bool),
}

/// What a template draws from.
struct Palettes {
    mode: Mode,
    dark: Colours,
    light: Colours,
}

impl Palettes {
    fn new(inputs: Inputs) -> Self {
        let of = |mode| terminal(Inputs { mode, ..inputs });
        Self {
            mode: inputs.mode,
            dark: of(Mode::Dark),
            light: of(Mode::Light),
        }
    }

    /// The colours of the mode on screen.
    fn now(&self) -> &Colours {
        match self.mode {
            Mode::Dark => &self.dark,
            Mode::Light => &self.light,
        }
    }
}

pub static ALL: [Terminal; 4] = [
    Terminal {
        program: "alacritty",
        file: "alacritty.toml",
        config: "alacritty/alacritty.toml",
        include: "general.import = [\"{}\"]",
        signal: |_| None,
        template: alacritty,
        get: |l| l.colours_alacritty,
        set: |l, on| l.colours_alacritty = on,
    },
    Terminal {
        program: "foot",
        file: "foot.ini",
        config: "foot/foot.ini",
        include: "include={}",
        // It has no reload: a window has both palettes from its start, and
        // each signal picks one.
        signal: |mode| {
            Some(match mode {
                Mode::Dark => USR1,
                Mode::Light => USR2,
            })
        },
        template: foot,
        get: |l| l.colours_foot,
        set: |l, on| l.colours_foot = on,
    },
    Terminal {
        program: "ghostty",
        file: "ghostty.conf",
        config: "ghostty/config",
        include: "config-file = {}",
        signal: |_| Some(USR2),
        template: ghostty,
        get: |l| l.colours_ghostty,
        set: |l, on| l.colours_ghostty = on,
    },
    Terminal {
        program: "kitty",
        file: "kitty.conf",
        config: "kitty/kitty.conf",
        include: "include {}",
        signal: |_| Some(USR1),
        template: kitty,
        get: |l| l.colours_kitty,
        set: |l, on| l.colours_kitty = on,
    },
];

impl Terminal {
    fn path(&self) -> PathBuf {
        paths::app_state_dir("colours").join(self.file)
    }

    /// The line the person adds to [`Self::config`].
    pub fn include_line(&self) -> String {
        let path = self.path();
        let short = paths::home()
            .and_then(|home| Some(format!("~/{}", path.strip_prefix(home).ok()?.display())));
        let path = short.unwrap_or_else(|| path.display().to_string());
        self.include.replace("{}", &path)
    }
}

/// The files `look` asks for, drawn with `inputs`: which terminal, and what
/// its file says.
pub(super) fn wanted(look: &Look, inputs: Inputs) -> Vec<(&'static Terminal, Mode, String)> {
    if !ALL.iter().any(|t| (t.get)(look)) {
        return Vec::new();
    }
    let palettes = Palettes::new(inputs);
    ALL.iter()
        .filter(|t| (t.get)(look))
        .map(|t| (t, inputs.mode, (t.template)(&palettes)))
        .collect()
}

/// Write the files that differ, and tell the terminals. On the worker.
pub(super) fn write(files: Vec<(&'static Terminal, Mode, String)>) {
    for (terminal, mode, text) in files {
        let path = terminal.path();
        if std::fs::read_to_string(&path).is_ok_and(|now| now == text) {
            continue;
        }
        if let Err(e) = fs::write_atomic(&path, &text) {
            log::warn!("theme: {} not written: {e}", path.display());
            continue;
        }
        let told = (terminal.signal)(mode).map_or(0, |signal| {
            process::signal_program(terminal.program, signal)
        });
        log::info!(
            "theme: {} has the new colours ({told} told)",
            terminal.program
        );
    }
}

const HEADER: &str = "# Written by Posture whenever its colours change. Edits are lost.\n";

/// The ANSI colours' names, normal and bright alike.
const NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

fn alacritty(p: &Palettes) -> String {
    let c = p.now();
    let mut out = format!(
        "{HEADER}[colors.primary]\nbackground = \"{}\"\nforeground = \"{}\"\n\n\
         [colors.cursor]\ncursor = \"{}\"\ntext = \"{}\"\n\n\
         [colors.selection]\nbackground = \"{}\"\ntext = \"{}\"\n",
        c.background.css(),
        c.foreground.css(),
        c.cursor.css(),
        c.cursor_text.css(),
        c.selection.css(),
        c.selection_text.css(),
    );
    for (name, colours) in [("normal", &c.ansi[..8]), ("bright", &c.ansi[8..])] {
        let _ = writeln!(out, "\n[colors.{name}]");
        for (name, colour) in NAMES.iter().zip(colours) {
            let _ = writeln!(out, "{name} = \"{}\"", colour.css());
        }
    }
    out
}

fn foot(p: &Palettes) -> String {
    let hex = |c: Rgb| c.css().trim_start_matches('#').to_string();
    let initial = match p.mode {
        Mode::Dark => "dark",
        Mode::Light => "light",
    };
    let mut out = format!("{HEADER}[main]\ninitial-color-theme={initial}\n");
    for (name, c) in [("dark", &p.dark), ("light", &p.light)] {
        let _ = write!(
            out,
            "\n[colors-{name}]\nbackground={}\nforeground={}\ncursor={} {}\n\
             selection-background={}\nselection-foreground={}\n",
            hex(c.background),
            hex(c.foreground),
            hex(c.cursor_text),
            hex(c.cursor),
            hex(c.selection),
            hex(c.selection_text),
        );
        for (i, colour) in c.ansi.iter().enumerate() {
            let kind = if i < 8 { "regular" } else { "bright" };
            let _ = writeln!(out, "{kind}{}={}", i % 8, hex(*colour));
        }
    }
    out
}

fn ghostty(p: &Palettes) -> String {
    let c = p.now();
    let mut out = format!(
        "{HEADER}background = {}\nforeground = {}\ncursor-color = {}\ncursor-text = {}\n\
         selection-background = {}\nselection-foreground = {}\n",
        c.background.css(),
        c.foreground.css(),
        c.cursor.css(),
        c.cursor_text.css(),
        c.selection.css(),
        c.selection_text.css(),
    );
    for (i, colour) in c.ansi.iter().enumerate() {
        let _ = writeln!(out, "palette = {i}={}", colour.css());
    }
    out
}

fn kitty(p: &Palettes) -> String {
    let c = p.now();
    let mut out = format!(
        "{HEADER}background {}\nforeground {}\ncursor {}\ncursor_text_color {}\n\
         selection_background {}\nselection_foreground {}\n",
        c.background.css(),
        c.foreground.css(),
        c.cursor.css(),
        c.cursor_text.css(),
        c.selection.css(),
        c.selection_text.css(),
    );
    for (i, colour) in c.ansi.iter().enumerate() {
        let _ = writeln!(out, "color{i} {}", colour.css());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark() -> Inputs {
        Inputs {
            mode: Mode::Dark,
            ..Inputs::default()
        }
    }

    #[test]
    fn only_what_is_switched_on_is_written() {
        assert!(wanted(&Look::default(), dark()).is_empty());
        for t in &ALL {
            let mut look = Look::default();
            assert!(!(t.get)(&look), "{} is opt-in", t.program);
            (t.set)(&mut look, true);
            let files = wanted(&look, dark());
            let names: Vec<&str> = files.iter().map(|(t, _, _)| t.program).collect();
            assert_eq!(names, [t.program]);
        }
    }

    #[test]
    fn each_file_has_every_colour_and_follows_mode_and_accent() {
        let light = Inputs {
            mode: Mode::Light,
            ..dark()
        };
        let other = Inputs {
            accent: posture_tokens::Accent::Red,
            ..dark()
        };
        let c = terminal(dark());
        for t in &ALL {
            let text = |inputs| (t.template)(&Palettes::new(inputs));
            let now = text(dark());
            for colour in c.ansi.iter().chain([&c.background, &c.cursor]) {
                let hex = colour.css();
                assert!(now.contains(&hex[1..]), "{}: {hex}", t.program);
            }
            assert_ne!(now, text(light), "{}", t.program);
            assert_ne!(now, text(other), "{}", t.program);
        }
    }

    #[test]
    fn a_file_is_written_once_and_the_line_names_it() {
        let mut look = Look::default();
        (ALL[1].set)(&mut look, true);
        write(wanted(&look, dark()));
        let path = ALL[1].path();
        let at = || std::fs::metadata(&path).unwrap().modified().unwrap();
        let first = at();
        write(wanted(&look, dark()));
        assert_eq!(at(), first, "nothing changed");
        assert_eq!(
            ALL[1].include_line(),
            "include=~/.local/state/posture/colours/foot.ini"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
