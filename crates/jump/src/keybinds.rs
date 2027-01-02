//! The keybinding overlay: a glass sheet the compositor writes itself.
//!
//! The old overlay was a `foot` terminal running `cat` on a text file, shown
//! and hidden through sway window rules and two transient systemd units. It
//! looked like a terminal because it was one, and its contents were curated by
//! hand, with the instruction to "update the matching line here in the same
//! commit". That instruction is the bug: by
//! 2026-08 the sheet still advertised four screens per task (`1234 / qwer /
//! asdf / zxcv`) against a grid that had been two screens since the screens c
//! and d were retired.
//!
//! So the sheet is derived instead. Sway's IPC hands back the config it
//! actually loaded ([`ipc::config_text`]); every `bindsym` in it becomes a
//! row, and the only hand-written part is presentation: which section a command
//! belongs in, and how to say it in fewer characters than the command itself.
//! A binding whose command matches nothing still renders, under `OTHER`, with
//! its command shortened but intact. Nothing can go missing, which is the whole
//! point — a cheat sheet that silently omits a binding is worse than no cheat
//! sheet.
//!
//! A key opens and closes it ([`view`]). It takes the keyboard while it is
//! open, and typing leaves the rows that match ([`matching`]).

use posture_base_core::sway::workspace::label as workspace_label;
use posture_model::store::Names;

mod view;

pub use view::Keybinds;

// ── The sheet's structure ───────────────────────────────────────────────

/// Where a binding lands on the sheet. Order is print order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Section {
    Tasks,
    Workspaces,
    Windows,
    Apps,
    Media,
    System,
    Other,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::Tasks => "Tasks",
            Section::Workspaces => "Workspaces",
            Section::Windows => "Windows",
            Section::Apps => "Apps",
            Section::Media => "Media / display",
            Section::System => "System",
            Section::Other => "Other",
        }
    }

    const ALL: [Section; 7] = [
        Section::Tasks,
        Section::Workspaces,
        Section::Windows,
        Section::Apps,
        Section::Media,
        Section::System,
        Section::Other,
    ];
}

/// One `bindsym` line, split but not yet interpreted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub mods: Vec<String>,
    pub key: String,
    pub command: String,
}

/// The whole sheet: sections in print order, each with its rows.
pub(crate) type Sheet = Vec<(Section, Vec<Row>)>;

/// One printed line: the keys on the left, what they do on the right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// One cap for each modifier set that does it: `⌘ q` and `⌘⇧ q`.
    pub keys: Vec<String>,
    pub label: String,
    /// What a search looks in ([`findable`]).
    pub find: String,
}

/// Above this many keys a collapsed row prints `key` instead of the list.
const MAX_KEYS_PER_ROW: usize = 8;

// ── Parsing ─────────────────────────────────────────────────────────────

/// Pull the `bindsym` lines out of a sway config. Of two for the same key,
/// the later one is in force and the earlier one is left out.
///
/// Only depth 0 counts. Bindings nested in a `mode { … }` or `bar { … }`
/// block belong to a keyboard state this sheet does not describe, and
/// printing them beside the default-mode bindings would claim they are
/// reachable when they are not.
pub(crate) fn parse(config: &str) -> Vec<Binding> {
    let mut depth = 0i32;
    let mut out: Vec<(Binding, bool)> = Vec::new();

    for line in config.lines() {
        let line = line.trim();

        if line.starts_with("bindsym")
            && depth == 0
            && let Some(binding) = parse_bindsym(line)
        {
            // A key can do one thing on the way down and another on the way up.
            let release = line.split_whitespace().any(|w| w == "--release");
            out.retain(|(b, r)| *r != release || !b.same_keys(&binding));
            out.push((binding, release));
        }

        // Cheap brace tracking. Sway's own emitted config puts at most one
        // brace on a line, which is why this does not need to lex strings.
        depth += line.matches('{').count() as i32;
        depth -= line.matches('}').count() as i32;
        depth = depth.max(0);
    }

    out.into_iter().map(|(binding, _)| binding).collect()
}

impl Binding {
    fn same_keys(&self, other: &Binding) -> bool {
        self.key.eq_ignore_ascii_case(&other.key)
            && pretty_mods(&self.mods) == pretty_mods(&other.mods)
    }
}

fn parse_bindsym(line: &str) -> Option<Binding> {
    let mut tokens = line.split_whitespace();
    if tokens.next()? != "bindsym" {
        return None;
    }

    // `--release`, `--locked`, `--to-code`, `--no-warn`: modifiers on when the
    // binding fires, not on what it is bound to.
    let combo = tokens.by_ref().find(|t| !t.starts_with("--"))?;
    let command = tokens.collect::<Vec<_>>().join(" ");
    if command.is_empty() {
        return None;
    }

    let mut parts: Vec<&str> = combo.split('+').collect();
    let key = parts.pop()?.to_string();
    let mods = parts.into_iter().map(str::to_string).collect();

    Some(Binding { mods, key, command })
}

// ── Saying it shorter ───────────────────────────────────────────────────

/// The modifiers as a config spells them and as the sheet draws them. Fixed
/// order, so ⌘⇧ never renders as ⇧⌘ depending on how the config happened to
/// spell the combo.
const MODS: [(&str, &str); 6] = [
    ("Mod4", "⌘"),
    ("Ctrl", "⌃"),
    ("Control", "⌃"),
    ("Mod1", "⌥"),
    ("Alt", "⌥"),
    ("Shift", "⇧"),
];

/// What each sign is called on a PC keyboard.
const MOD_NAMES: [(&str, &str); 4] = [("⌘", "Super"), ("⌃", "Ctrl"), ("⌥", "Alt"), ("⇧", "Shift")];

/// The line under the sheet: the signs it uses, by name, and how to leave.
pub(crate) fn foot(bindings: &[Binding]) -> String {
    let mods: String = bindings.iter().map(|b| pretty_mods(&b.mods)).collect();
    MOD_NAMES
        .iter()
        .filter(|(sign, _)| mods.contains(sign))
        .map(|(sign, name)| format!("{sign} {name}"))
        .chain(["Esc closes".to_string()])
        .collect::<Vec<_>>()
        .join("   ")
}

fn pretty_mods(mods: &[String]) -> String {
    let mut out = String::new();
    for (name, glyph) in MODS {
        if mods.iter().any(|m| m == name) && !out.contains(glyph) {
            out.push_str(glyph);
        }
    }
    // Anything unrecognised still shows, spelled out, rather than vanishing.
    for m in mods {
        if !MODS.iter().any(|(name, _)| name == m) {
            out.push_str(m);
        }
    }
    out
}

/// The keys whose sign says nothing, and those without one, have a name here.
/// Any other shows what it writes.
fn pretty_key(key: &str) -> String {
    let named = match key {
        "Return" | "KP_Enter" => "↵",
        "BackSpace" => "⌫",
        "Escape" => "⎋",
        "space" => "Space",
        "Prior" => "PgUp",
        "Next" => "PgDn",
        "Super_L" | "Super_R" => "⌘",
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Tab" => "⇥",
        "Delete" => "⌦",
        "Print" => "Print",
        "XF86AudioRaiseVolume" => "Vol+",
        "XF86AudioLowerVolume" => "Vol−",
        "XF86AudioMute" => "Mute",
        "XF86AudioMicMute" => "MicMute",
        "XF86AudioPlay" => "Play",
        "XF86AudioPause" => "Pause",
        "XF86AudioNext" => "Next",
        "XF86AudioPrev" => "Prev",
        "XF86AudioStop" => "Stop",
        "XF86MonBrightnessUp" => "Bright+",
        "XF86MonBrightnessDown" => "Bright−",
        "XF86ScreenSaver" => "ScreenSaver",
        "XF86Sleep" => "Sleep",
        "Caps_Lock" => "CapsLock",
        "Num_Lock" => "NumLock",
        "Scroll_Lock" => "ScrollLock",
        other => {
            return sign(other)
                .unwrap_or_else(|| other.strip_prefix("XF86").unwrap_or(other).to_string());
        }
    };
    named.to_string()
}

/// What the key writes, where that can be read: `§` for `section`.
fn sign(key: &str) -> Option<String> {
    if let Some(accent) = key.strip_prefix("dead_") {
        return accent_of(accent);
    }
    // The name says which of two keys it is.
    if key.starts_with("KP_") {
        return None;
    }
    // sway reads a name in any case.
    let sign = gtk4::gdk::Key::from_name(key)
        .or_else(|| gtk4::gdk::Key::from_name(key.to_ascii_lowercase()))
        .and_then(|key| key.to_unicode())
        .or_else(|| by_number(key))?;
    let unseen = sign.is_whitespace()
        || sign.is_control()
        || matches!(sign, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    match sign {
        _ if unseen => None,
        // An accent that goes on the letter before it.
        '\u{300}'..='\u{36f}' => Some(format!("◌{sign}")),
        _ => Some(sign.to_string()),
    }
}

/// xkb names a character without a name of its own by its number: `U0142`.
fn by_number(key: &str) -> Option<char> {
    let digits = key.strip_prefix('U').filter(|d| d.len() >= 4)?;
    char::from_u32(u32::from_str_radix(digits, 16).ok()?)
}

/// The accent of a dead key. One that is never written alone is shown under
/// or over a circle.
fn accent_of(name: &str) -> Option<String> {
    let sign = match name {
        "grave" => "`",
        "acute" => "´",
        "circumflex" => "^",
        "tilde" | "perispomeni" => "~",
        "macron" => "¯",
        "breve" => "˘",
        "abovedot" => "˙",
        "diaeresis" => "¨",
        "abovering" => "˚",
        "doubleacute" => "˝",
        "caron" => "ˇ",
        "cedilla" => "¸",
        "ogonek" => "˛",
        "iota" => "ͺ",
        "belowdot" => "◌\u{323}",
        "hook" => "◌\u{309}",
        "horn" => "◌\u{31b}",
        "stroke" => "◌\u{338}",
        "belowcomma" => "◌\u{326}",
        _ => return None,
    };
    Some(sign.to_string())
}

/// Drop the `/nix/store/<hash>-` noise so a command reads as the script it is.
///
/// Store paths are most of the width of a generated sway config and none of
/// the meaning: `/nix/store/wf53…-my-script one` is `my-script one`.
pub(crate) fn shorten(command: &str) -> String {
    command
        .split_whitespace()
        .map(|token| {
            if !token.contains("/nix/store/") {
                return token.to_string();
            }
            let short = token.rsplit('/').next().unwrap_or(token);
            // `<32 chars of hash>-name` for a script written straight into the
            // store; a package's `bin/foo` is already just the name.
            match short.split_once('-') {
                Some((hash, name)) if hash.len() == 32 => name.to_string(),
                _ => short.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_exec(command: &str) -> &str {
    let rest = command
        .strip_prefix("exec ")
        .map(|rest| rest.strip_prefix("--no-startup-id ").unwrap_or(rest))
        .unwrap_or(command);
    // sway quotes a command containing `&&` or `;` as a whole. Those quotes
    // belong to sway's parser, not to the command, and leaving them on strands
    // an unbalanced `'` at the end of the printed label.
    for quote in ['\'', '"'] {
        if let Some(inner) = rest.strip_prefix(quote).and_then(|r| r.strip_suffix(quote)) {
            return inner;
        }
    }
    rest
}

/// A command's words, without what sway and Nix wrap around it.
/// `nop posture osd …` (a message to the shell), `posture osd …` and
/// `posture-osd …` are one command.
fn spoken(command: &str) -> Vec<String> {
    // Unquote before shortening: sway wraps a whole command in quotes when it
    // contains `&&`, and shortening a store path inside that wrapper would
    // leave the closing quote stranded on a token that no longer opens one.
    let cmd = shorten(strip_exec(command));
    // `systemd-run --user --scope … -- foot` starts foot.
    let cmd = match cmd.split_once(" -- ") {
        Some((run, inner)) if run.starts_with("systemd-run") => inner.to_string(),
        _ => cmd,
    };
    let ours = cmd
        .strip_prefix("nop posture ")
        .or_else(|| cmd.strip_prefix("posture "));
    let spelled = ours.map(|rest| format!("posture-{rest}"));
    spelled
        .as_deref()
        .unwrap_or(&cmd)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// What the user calls a command (the setting `names.keys`), and the heading
/// it goes under. The longest beginning that fits wins, in whole words.
fn named(command: &str, names: &Names) -> Option<(Section, String)> {
    let cmd = shorten(strip_exec(command));
    let (_, name) = names
        .keys
        .iter()
        .filter(|(start, _)| {
            cmd.strip_prefix(start.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
        .max_by_key(|(start, _)| start.len())?;
    let under = name.split_once(':').and_then(|(heading, label)| {
        let heading = heading.trim();
        let section = Section::ALL
            .into_iter()
            .find(|s| s.title().eq_ignore_ascii_case(heading))?;
        Some((section, label.trim().to_string()))
    });
    Some(under.unwrap_or_else(|| (Section::Apps, name.clone())))
}

/// What a command does, and which family it belongs to.
///
/// The family is how rows collapse: four `focus` bindings that differ only in
/// direction print as one row with four keys. `None` means the row stands
/// alone.
///
/// `each`: every workspace a window can be moved to is a row that names it,
/// and not one row for all of them.
fn describe(command: &str, each: bool) -> (Section, String, Option<&'static str>) {
    let cmd = shorten(strip_exec(command)).trim().to_string();
    let spoken = spoken(command);
    let words: Vec<&str> = spoken.iter().map(String::as_str).collect();

    match words.as_slice() {
        // ── Workspaces ──
        // A plain number says the same as its key: one row for all of them.
        ["workspace", "number", arg] | ["workspace", arg]
            if arg.chars().all(|c| c.is_ascii_digit()) =>
        {
            (
                Section::Workspaces,
                "Go to workspace".into(),
                Some("workspace"),
            )
        }
        ["workspace", "number", arg] | ["workspace", arg] => {
            (Section::Workspaces, place(arg), None)
        }
        ["move", "container", "to", "workspace", "number", arg]
        | ["move", "container", "to", "workspace", arg]
            if each =>
        {
            (
                Section::Workspaces,
                format!("Move window to {}", place(arg)),
                None,
            )
        }
        ["move", "workspace", "to", "output", _] => (
            Section::Workspaces,
            "Move workspace to another screen".into(),
            Some("ws-to-output"),
        ),
        ["poise_overview", ..] => (Section::Workspaces, "Overview".into(), None),
        ["move", "container", "to", "workspace", "number", _]
        | ["move", "container", "to", "workspace", _] => (
            Section::Workspaces,
            "Move window to workspace".into(),
            Some("move-to-ws"),
        ),

        // ── Windows ──
        ["focus", dir] if is_direction(dir) => {
            (Section::Windows, "Go to window".into(), Some("focus"))
        }
        ["move", dir] if is_direction(dir) => {
            (Section::Windows, "Move window".into(), Some("move"))
        }
        ["resize", ..] => (Section::Windows, "Resize".into(), Some("resize")),
        ["focus", "parent"] => (Section::Windows, "Select the group around it".into(), None),
        ["focus", "child"] => (Section::Windows, "Select the window inside".into(), None),
        ["poise_engine", layout] => (
            Section::Windows,
            format!("Layout: {}", capitalize(&layout.replace('-', " "))),
            None,
        ),
        ["poise_layout", "column_width", "cycle"] => {
            (Section::Windows, "Next column width".into(), None)
        }
        ["focus", "mode_toggle"] => (
            Section::Windows,
            "Go to floating or tiled windows".into(),
            None,
        ),
        ["mode", "resize" | "\"resize\""] => {
            (Section::Windows, "Resize with the arrows".into(), None)
        }
        ["splith"] | ["split", "h" | "horizontal"] => {
            (Section::Windows, "Next window beside".into(), None)
        }
        ["splitv"] | ["split", "v" | "vertical"] => {
            (Section::Windows, "Next window below".into(), None)
        }
        ["layout", "toggle", "split"] => (Section::Windows, "Split beside or below".into(), None),
        ["layout", "stacking"] => (Section::Windows, "Windows in a stack".into(), None),
        ["layout", "tabbed"] => (Section::Windows, "Windows in tabs".into(), None),
        ["layout", mode] => (Section::Windows, capitalize(mode), None),
        ["fullscreen", ..] => (Section::Windows, "Fullscreen".into(), None),
        ["floating", "toggle"] => (Section::Windows, "Float or tile the window".into(), None),
        ["sticky", "toggle"] => (Section::Windows, "Keep on every workspace".into(), None),
        ["kill"] => (Section::Windows, "Close the window".into(), None),
        ["scratchpad", "show"] => (Section::Windows, "Show the scratchpad".into(), None),
        ["move", "scratchpad"] => (Section::Windows, "Move to scratchpad".into(), None),

        ["posture-pin"] => (Section::Windows, "Pin the workspace".into(), None),
        ["posture-pin", "region"] => (Section::Windows, "Pin a part of a window".into(), None),

        // ── Apps ──
        ["posture-scratchpad", ..] => (Section::Windows, "Windows put away".into(), None),
        ["posture-label", ..] => (Section::Workspaces, "Name workspace".into(), None),
        ["posture-launcher", ..] => (Section::Apps, "Launcher".into(), None),
        ["poise_workspace_switcher", "next"] => {
            (Section::Workspaces, "Switch workspace".into(), None)
        }
        ["poise_workspace_switcher", "prev"] => (
            Section::Workspaces,
            "Switch workspace, backwards".into(),
            None,
        ),
        ["posture-toggle", ..] => (Section::Apps, "Launcher and controls".into(), Some("panel")),
        ["alacritty", ..] | ["foot", ..] | ["kitty", ..] => {
            (Section::Apps, "Terminal".into(), None)
        }

        // ── Media / display ──
        ["posture-osd", "--output-volume", _] => {
            (Section::Media, "Volume".into(), Some("osd-output-volume"))
        }
        ["posture-osd", "--input-volume", _] => {
            (Section::Media, "Microphone on or off".into(), None)
        }
        ["posture-osd", "--brightness", _] => {
            (Section::Media, "Brightness".into(), Some("osd-brightness"))
        }
        ["posture-osd", flag] => (
            Section::Media,
            capitalize(&flag.trim_start_matches("--").replace('-', " ")),
            None,
        ),
        ["posture-screenshot", "region"] => (Section::Media, "Screenshot of a region".into(), None),
        ["posture-screenshot", "screen"] => {
            (Section::Media, "Screenshot of the screen".into(), None)
        }
        ["posture-screenshot", "window"] => (Section::Media, "Screenshot of a window".into(), None),
        ["posture-screenshot", "pick"] => {
            (Section::Media, "Pick a colour on the screen".into(), None)
        }
        ["posture-screenshot", "record"] => (Section::Media, "Record the screen".into(), None),
        ["output", _, "hdr", on] => (Section::Media, format!("HDR {on}"), None),
        ["playerctl", "play-pause"] => (Section::Media, "Play / pause".into(), Some("play-pause")),
        ["playerctl", action] => (Section::Media, capitalize(action), None),
        ["grim", ..] if cmd.contains("wl-copy") => {
            (Section::Media, "Copy a region of the screen".into(), None)
        }
        ["grim", ..] => (Section::Media, "Save a region of the screen".into(), None),

        // ── System ──
        ["loginctl", "lock-session"] => (Section::System, "Lock the screen".into(), Some("lock")),
        ["posture-page", "logout"] => (Section::System, "Log out".into(), None),
        ["posture-keybinds", ..] => (Section::System, "This sheet".into(), None),
        ["posture-report", ..] => (Section::System, "Report a problem".into(), None),
        ["reload"] => (Section::System, "Reload the config".into(), None),
        ["exit"] => (Section::System, "End the session".into(), None),

        // ── Everything else, verbatim ──
        _ => (Section::Other, cmd, None),
    }
}

/// A workspace by its name. A label that is a picture and the workspace's key
/// (`󰍡 c` for `13:chat`) is for the bar, which has no room; beside that key it
/// says nothing, so the name stands in the letter's place.
fn place(name: &str) -> String {
    let label = workspace_label(name);
    match (label.rsplit_once(' '), name.split_once(':')) {
        (Some((picture, letter)), Some((_, word))) if letter.chars().count() == 1 => {
            format!("{picture} {word}")
        }
        _ => label,
    }
}

fn is_direction(word: &str) -> bool {
    matches!(word, "left" | "right" | "up" | "down")
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// ── Laying it out ───────────────────────────────────────────────────────

/// Turn bindings into printed rows, one list per section.
///
/// Collapsing happens here: bindings sharing a modifier set and a family
/// (`⌘ ←`, `⌘ ↑`, `⌘ ↓`, `⌘ →` all being `focus`) become one row whose keys
/// are joined. Ungrouped bindings keep their own row, in config order, which
/// for the workspace list is alphabetical by key and reads as a table.
///
/// `each` is for a search ([`describe`]).
pub(crate) fn sheet(bindings: &[Binding], names: &Names, each: bool) -> Sheet {
    /// A row under construction: its identity, its modifier prefix, and the
    /// keys collected for it so far.
    struct Pending {
        section: Section,
        family: Option<String>,
        mods: String,
        keys: Vec<String>,
        label: String,
        find: String,
    }

    let mut pending: Vec<Pending> = Vec::new();

    for binding in bindings {
        let (section, label, family) = match named(&binding.command, names) {
            // Every way to one thing is one row.
            Some((section, label)) => (section, label.clone(), Some(label)),
            None => {
                let (section, label, family) = describe(&binding.command, each);
                (section, label, family.map(str::to_string))
            }
        };
        let mods = pretty_mods(&binding.mods);
        let key = pretty_key(&binding.key);
        let find = findable(binding, &label);

        // A family collapses only within one modifier set: `⌘ ←` (focus) and
        // `⌘⇧ ←` (move) are different gestures and different rows.
        let existing = family.as_ref().and_then(|family| {
            pending.iter_mut().find(|p| {
                p.section == section && p.family.as_ref() == Some(family) && p.mods == mods
            })
        });

        match existing {
            Some(row) => {
                row.keys.push(key);
                row.find = format!("{} {find}", row.find);
            }
            None => pending.push(Pending {
                section,
                family,
                mods,
                keys: vec![key],
                label,
                find,
            }),
        }
    }

    let mut by_section: Sheet = Vec::new();
    for section in Section::ALL {
        let mut rows: Vec<Row> = pending
            .iter()
            .filter(|p| p.section == section)
            .map(|p| {
                // A family that swallowed most of the keyboard (every letter
                // moving a window to its workspace) is not a key list any
                // more; printing all 28 would set the column's width alone.
                let mut keys = p.keys.clone();
                sort_arrows(&mut keys);
                let digits = keys.iter().all(|k| matches!(k.as_bytes(), [b'0'..=b'9']));
                if digits {
                    // As on the keyboard, where 0 comes after 9.
                    keys.sort_by_key(|k| (k == "0", k.clone()));
                }
                let keys = if digits && keys.len() > 2 {
                    format!("{} … {}", keys[0], keys[keys.len() - 1])
                } else if keys.len() > MAX_KEYS_PER_ROW {
                    "key".to_string()
                } else {
                    keys.join(" ")
                };
                Row {
                    keys: vec![if p.mods.is_empty() {
                        keys
                    } else {
                        format!("{} {}", p.mods, keys)
                    }],
                    label: p.label.clone(),
                    find: p.find.clone(),
                }
            })
            .collect();
        join_same(&mut rows);
        sort_rows(section, &mut rows);
        if !rows.is_empty() {
            by_section.push((section, rows));
        }
    }
    by_section
}

/// Two ways to do one thing are one row with two caps, the one with fewer
/// modifiers first, and not the same words twice.
fn join_same(rows: &mut Vec<Row>) {
    let mut joined: Vec<Row> = Vec::with_capacity(rows.len());
    for row in rows.drain(..) {
        match joined.iter_mut().find(|r| r.label == row.label) {
            Some(same) => {
                same.keys.extend(row.keys);
                same.find = format!("{} {}", same.find, row.find);
                same.keys.sort_by_key(|k| mod_rank(k));
            }
            None => joined.push(row),
        }
    }
    *rows = joined;
}

/// Put a section's rows in the order they will be read in.
///
/// Config order is alphabetical by key, which scatters a family across the
/// section. Everywhere else the question is "what can I do", so rows sort by
/// plain modifier first and then by description.
///
/// Workspaces are the exception. That section is a lookup table answering
/// "where does this key go", so it sorts by key, and its descriptions are
/// glyphs that sort meaninglessly anyway.
fn sort_rows(section: Section, rows: &mut [Row]) {
    if section == Section::Workspaces {
        rows.sort_by(|a, b| {
            mod_rank(&a.keys[0])
                .cmp(&mod_rank(&b.keys[0]))
                .then_with(|| a.keys.cmp(&b.keys))
        });
    } else {
        rows.sort_by(|a, b| {
            mod_rank(&a.keys[0])
                .cmp(&mod_rank(&b.keys[0]))
                .then_with(|| a.label.cmp(&b.label))
        });
    }
}

/// A row of arrow keys reads in compass order. Config order is alphabetical
/// by keysym (`Down Left Right Up`), which is the one order that looks like a
/// mistake to anyone who has seen a direction pad.
fn sort_arrows(keys: &mut [String]) {
    const COMPASS: [&str; 4] = ["←", "↑", "↓", "→"];
    if !keys.iter().all(|k| COMPASS.contains(&k.as_str())) {
        return;
    }
    keys.sort_by_key(|k| COMPASS.iter().position(|c| c == k).unwrap_or(COMPASS.len()));
}

/// Rows with fewer modifiers come first: the bare key is the one reached
/// most, and its shifted and controlled variants read as its variations.
fn mod_rank(keys: &str) -> (usize, String) {
    let prefix: String = keys.chars().take_while(|c| "⌘⌃⌥⇧".contains(*c)).collect();
    (prefix.chars().count(), prefix)
}

// ── Finding one ─────────────────────────────────────────────────────────

/// The rows that have every word of `query`, under the headings they have.
///
/// A word is looked for in what the row says, its keys by name, its heading
/// and the command itself. One letter is the key of that name, or the start
/// of a word on the row: `super b` finds the key, not every row with a b.
pub(crate) fn matching(sheet: &Sheet, query: &str) -> Sheet {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    sheet
        .iter()
        .filter_map(|(section, rows)| {
            let rows: Vec<Row> = rows
                .iter()
                .filter(|row| {
                    let text = format!("{} {}", section.title(), row.find).to_lowercase();
                    words.iter().all(|word| {
                        if word.chars().count() == 1 {
                            text.split_whitespace().any(|t| t == word)
                                || row
                                    .label
                                    .to_lowercase()
                                    .split_whitespace()
                                    .any(|t| t.starts_with(word))
                        } else {
                            text.contains(word)
                        }
                    })
                })
                .cloned()
                .collect();
            (!rows.is_empty()).then_some((*section, rows))
        })
        .collect()
}

/// What a search for `binding` looks in.
fn findable(binding: &Binding, label: &str) -> String {
    let mods = pretty_mods(&binding.mods);
    let names: Vec<&str> = MOD_NAMES
        .iter()
        .filter(|(sign, _)| mods.contains(sign))
        .map(|(_, name)| *name)
        .collect();
    format!(
        "{label} {} {} {} {}",
        names.join(" "),
        binding.key,
        pretty_key(&binding.key),
        shorten(strip_exec(&binding.command)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(config: &str, query: &str) -> Vec<String> {
        matching(&sheet(&parse(config), &Names::default(), true), query)
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .map(|row| format!("{}: {}", row.keys.join(", "), row.label))
            .collect()
    }

    #[test]
    fn a_search_finds_a_key_by_name_by_deed_and_by_command() {
        let config = "\
bindsym Mod4+b workspace number 19:music
bindsym Mod4+Shift+b move container to workspace number 19:music
bindsym Mod4+Shift+c move container to workspace number 13:chat
bindsym Mod4+Ctrl+Print exec posture-screenshot window
bindsym Mod4+question nop posture keybinds
";
        // One key of a row that is one for all workspaces on the sheet.
        assert_eq!(found(config, "shift c"), ["⌘⇧ c: Move window to 13:chat"]);
        assert_eq!(
            found(config, "super b"),
            ["⌘ b: 19:music", "⌘⇧ b: Move window to 19:music"]
        );
        assert_eq!(found(config, "SHOT"), ["⌘⌃ Print: Screenshot of a window"]);
        assert_eq!(found(config, "system ?"), ["⌘ ?: This sheet"]);
        assert_eq!(found(config, "keybinds"), ["⌘ ?: This sheet"]);
        assert!(found(config, "nothing like it").is_empty());
        assert_eq!(found(config, " ").len(), 5);
    }

    /// Whatever is on the sheet is in a search too, and the other way round.
    #[test]
    fn a_search_looks_in_every_binding() {
        let config = "\
bindsym Mod4+b workspace number 19:music
bindsym Mod4+Shift+b move container to workspace number 19:music
bindsym Mod4+Left focus left
bindsym Mod4+Right focus right
bindsym Mod4+j exec something-odd
";
        for binding in parse(config) {
            let command = shorten(strip_exec(&binding.command));
            assert!(!found(config, &command).is_empty(), "{command}");
        }
    }

    #[test]
    fn a_program_in_a_unit_of_its_own_has_its_own_name() {
        let command = "exec systemd-run --user --scope --quiet --slice=app.slice -- alacritty";
        assert_eq!(describe(command, false).1, "Terminal");
    }

    #[test]
    fn a_bar_label_that_is_only_a_picture_and_the_key_gets_the_name() {
        use posture_base_core::sway::workspace::set_names;
        set_names([("93:letters".to_string(), "@ l".to_string())].into());
        assert_eq!(place("93:letters"), "@ letters");
        assert_eq!(place("94:other"), "94:other");
        set_names(Default::default());
    }

    #[test]
    fn parses_flags_modifiers_and_command() {
        let b = parse_bindsym("bindsym --release Mod4+Shift+q kill").unwrap();
        assert_eq!(b.mods, vec!["Mod4", "Shift"]);
        assert_eq!(b.key, "q");
        assert_eq!(b.command, "kill");
    }

    #[test]
    fn bindings_inside_a_block_are_not_default_mode() {
        let config = "\
bindsym Mod4+a kill
mode \"resize\" {
    bindsym Left resize shrink width 10px
}
bindsym Mod4+b reload
";
        let keys: Vec<String> = parse(config).into_iter().map(|b| b.key).collect();
        assert_eq!(keys, vec!["a", "b"]);
    }

    #[test]
    fn of_two_lines_for_a_key_the_last_is_in_force() {
        let config = "\
bindsym Mod4+Shift+e exec swaynag
bindsym --release Caps_Lock nop posture osd --caps-lock
bindsym --no-warn Shift+Mod4+E nop posture page logout
bindsym Caps_Lock kill
";
        let commands: Vec<String> = parse(config).into_iter().map(|b| b.command).collect();
        assert_eq!(
            commands,
            [
                "nop posture osd --caps-lock",
                "nop posture page logout",
                "kill"
            ]
        );
    }

    #[test]
    fn the_users_words_for_a_command_go_first() {
        let names = Names {
            keys: [
                ("mail-client", "Mail"),
                ("mover next", "Workspaces: Next project"),
                ("mover", "Workspaces: Any project"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into(),
            ..Names::default()
        };
        let config = "bindsym Mod4+m exec mail-client --new\n\
                      bindsym Mod4+n exec mover next\n\
                      bindsym Mod4+1 exec mover 1\n\
                      bindsym Mod4+2 exec mover 2\n\
                      bindsym Mod4+x exec mailer\n";
        let sheet = sheet(&parse(config), &names, false);
        let rows: Vec<(Section, &str, usize)> = sheet
            .iter()
            .flat_map(|(s, rows)| rows.iter().map(|r| (*s, r.label.as_str(), r.keys.len())))
            .collect();
        assert!(
            rows.contains(&(Section::Workspaces, "Next project", 1)),
            "{rows:?}"
        );
        assert!(
            rows.contains(&(Section::Workspaces, "Any project", 1)),
            "{rows:?}"
        );
        assert!(rows.contains(&(Section::Apps, "Mail", 1)), "{rows:?}");
        assert!(rows.iter().any(|r| r.0 == Section::Other), "{rows:?}");
    }

    /// Every key Posture ships says what it does, in words.
    #[test]
    fn the_shipped_keys_have_names() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let read = |name| std::fs::read_to_string(format!("{manifest}/../../dist/sway/{name}"));
        let config = read("posture.conf").expect("posture.conf")
            + &read("posture-poise.conf").expect("posture-poise.conf");
        let bindings = parse(&config);
        assert!(bindings.len() > 10, "{bindings:?}");
        for b in bindings {
            let (section, label, _) = describe(&b.command, false);
            assert!(section != Section::Other, "{}: {label}", b.command);
        }
    }

    #[test]
    fn store_paths_shorten_to_the_script_name() {
        assert_eq!(
            shorten("exec /nix/store/wf53rrki04h6dbmswygk9bsrjx3az69z-my-script one"),
            "exec my-script one"
        );
        assert_eq!(
            shorten("exec /nix/store/0i2v-sway-1.12/bin/swaymsg reload"),
            "exec swaymsg reload"
        );
    }

    #[test]
    fn modifier_order_is_fixed_regardless_of_config_spelling() {
        let a = pretty_mods(&["Shift".into(), "Mod4".into()]);
        let b = pretty_mods(&["Mod4".into(), "Shift".into()]);
        assert_eq!(a, b);
        assert_eq!(a, "⌘⇧");
    }

    #[test]
    fn directional_bindings_collapse_into_one_row() {
        let config = "\
bindsym Mod4+Left focus left
bindsym Mod4+Right focus right
bindsym Mod4+Up focus up
bindsym Mod4+Down focus down
";
        let sheet = sheet(&parse(config), &Names::default(), false);
        let (section, rows) = &sheet[0];
        assert_eq!(*section, Section::Windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].keys, ["⌘ ← ↑ ↓ →"]);
        assert_eq!(rows[0].label, "Go to window");
    }

    #[test]
    fn the_same_family_under_different_modifiers_stays_two_rows() {
        let config = "\
bindsym Mod4+Left focus left
bindsym Mod4+Shift+Left move left
";
        let sheet = sheet(&parse(config), &Names::default(), false);
        let rows = &sheet[0].1;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].keys, ["⌘ ←"]);
        assert_eq!(rows[1].keys, ["⌘⇧ ←"]);
    }

    #[test]
    fn two_ways_to_one_thing_are_one_row() {
        let config = "\
bindsym Mod4+Shift+q kill
bindsym Mod4+q kill
bindsym Mod4+Ctrl+l exec loginctl lock-session
bindsym XF86ScreenSaver exec loginctl lock-session
";
        let sheet = sheet(&parse(config), &Names::default(), false);
        let rows: Vec<&Row> = sheet.iter().flat_map(|(_, rows)| rows).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Close the window");
        assert_eq!(rows[0].keys, ["⌘ q", "⌘⇧ q"]);
        assert_eq!(rows[1].label, "Lock the screen");
        assert_eq!(rows[1].keys, ["ScreenSaver", "⌘⌃ l"]);
    }

    #[test]
    fn an_unrecognised_command_still_prints() {
        // A real store hash is 32 characters; `shorten` keys on that length so a
        // hyphenated package name never loses its first word.
        let config = "bindsym Mod4+j exec /nix/store/wf53rrki04h6dbmswygk9bsrjx3az69z-something-odd --flag\n";
        let sheet = sheet(&parse(config), &Names::default(), false);
        let (section, rows) = &sheet[0];
        assert_eq!(*section, Section::Other);
        assert_eq!(rows[0].keys, ["⌘ j"]);
        assert_eq!(rows[0].label, "something-odd --flag");
    }

    #[test]
    fn plain_numbers_are_one_row() {
        let config: String = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
            .iter()
            .map(|n| {
                let ws = if *n == 0 { 10 } else { *n };
                format!(
                    "bindsym Mod4+{n} workspace number {ws}\n\
                     bindsym Mod4+Shift+{n} move container to workspace number {ws}\n"
                )
            })
            .collect();
        let rows = &sheet(&parse(&config), &Names::default(), false)[0].1;
        let said: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.keys[0].as_str(), r.label.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("⌘ 1 … 0", "Go to workspace"),
                ("⌘⇧ 1 … 0", "Move window to workspace")
            ]
        );
    }

    /// Sway's own config, which a new user starts from.
    #[test]
    fn sways_own_window_keys_have_names() {
        for command in [
            "splith",
            "splitv",
            "layout stacking",
            "focus parent",
            "focus mode_toggle",
            "mode \"resize\"",
            "floating toggle",
        ] {
            assert_eq!(describe(command, false).0, Section::Windows, "{command}");
        }
    }

    #[test]
    fn the_foot_names_the_signs_in_use() {
        let config = "bindsym Mod4+Shift+q kill\nbindsym Print kill\n";
        assert_eq!(foot(&parse(config)), "⌘ Super   ⇧ Shift   Esc closes");
    }

    #[test]
    fn a_workspace_row_has_the_bars_name() {
        let config = "bindsym Mod4+b workspace number 19:music\n";
        let rows = &sheet(&parse(config), &Names::default(), false)[0].1;
        assert_eq!(rows[0].label, "19:music");
    }

    #[test]
    fn a_key_shows_its_own_sign_whatever_the_layout() {
        for (name, sign) in [
            // US, and the signs next to Return.
            ("a", "a"),
            ("B", "B"),
            ("7", "7"),
            ("comma", ","),
            ("backslash", "\\"),
            ("apostrophe", "'"),
            ("minus", "-"),
            // Swedish, and in any case, as sway reads it.
            ("section", "§"),
            ("Section", "§"),
            ("aring", "å"),
            ("adiaeresis", "ä"),
            ("Odiaeresis", "Ö"),
            // German, French, Greek, Russian, and one named by its number.
            ("ssharp", "ß"),
            ("eacute", "é"),
            ("ccedilla", "ç"),
            ("EuroSign", "€"),
            ("Greek_alpha", "α"),
            ("Cyrillic_ya", "я"),
            ("U0142", "ł"),
        ] {
            assert_eq!(pretty_key(name), sign, "{name}");
        }
        let sheet = sheet(
            &parse("bindsym Mod4+section exec alacritty"),
            &Names::default(),
            false,
        );
        assert_eq!(sheet[0].1[0].keys, ["⌘ §"]);
    }

    #[test]
    fn a_dead_key_shows_the_accent_it_makes() {
        assert_eq!(pretty_key("dead_acute"), "´");
        assert_eq!(pretty_key("dead_diaeresis"), "¨");
        assert_eq!(pretty_key("dead_circumflex"), "^");
        // No sign of its own: under the letter it would go to.
        assert_eq!(pretty_key("dead_belowdot"), "◌\u{323}");
        assert_eq!(pretty_key("dead_greek"), "dead_greek");
    }

    #[test]
    fn a_key_without_a_sign_to_read_keeps_a_name() {
        for (name, shown) in [
            ("Return", "↵"),
            ("Escape", "⎋"),
            ("Left", "←"),
            ("space", "Space"),
            ("F5", "F5"),
            ("Home", "Home"),
            ("XF86Calculator", "Calculator"),
            // On the number pad it is another key than the 1 above the letters.
            ("KP_1", "KP_1"),
            // Blank or not there to see.
            ("nobreakspace", "nobreakspace"),
            ("hyphen", "hyphen"),
            ("U200C", "U200C"),
            // Not in xkb.
            ("nosuchkey", "nosuchkey"),
            ("Undo", "Undo"),
        ] {
            assert_eq!(pretty_key(name), shown, "{name}");
        }
    }
}
