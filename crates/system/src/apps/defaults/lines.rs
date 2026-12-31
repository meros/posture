//! Changing single lines of a file that somebody else keeps, and putting
//! them back: `mimeapps.list` and `xdg-terminals.list`.
//!
//! Text in, text out. Every line that is not changed stays as it is, to the
//! byte, with its place and its line end.

use serde::{Deserialize, Serialize};

/// What was done to the lines of one key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Change {
    /// The lines as they were, without their ends; empty when there was none.
    pub(super) before: Vec<String>,
    /// The lines in their place.
    pub(super) wrote: Vec<String>,
}

const DEFAULTS: &str = "[Default Applications]";

/// A line without its end.
fn body(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn end(line: &str) -> &str {
    &line[body(line).len()..]
}

/// The lines of `text`, each with its end and whether it is an entry of the
/// default apps.
fn walk(text: &str) -> impl Iterator<Item = (bool, &str)> {
    let mut inside = false;
    text.split_inclusive('\n').map(move |line| {
        let words = line.trim();
        if words.starts_with('[') {
            inside = words == DEFAULTS;
            return (false, line);
        }
        let entry = !words.starts_with('#') && words.contains('=');
        (inside && entry, line)
    })
}

/// The key and the value of an entry.
fn entry(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

fn is_of(line: &str, mime: &str) -> bool {
    entry(line).is_some_and(|(key, _)| key == mime)
}

/// The line that has `mime` open in `id` first, and in what `line` named
/// after it. A line that says so already stays as it is.
fn with_first(line: &str, mime: &str, id: &str) -> String {
    let (_, value) = entry(line).unwrap_or_default();
    let ids = || value.split(';').map(str::trim).filter(|i| !i.is_empty());
    // `xdg-mime` reads no line with space around the `=`.
    if ids().next() == Some(id) && line.starts_with(&format!("{mime}=")) {
        return line.to_string();
    }
    let all: Vec<&str> = std::iter::once(id)
        .chain(ids().filter(|i| *i != id))
        .collect();
    let last = if value.ends_with(';') { ";" } else { "" };
    format!("{mime}={}{last}", all.join(";"))
}

/// `text` with `mime` open in `id`, and what that changed. Two lines for one
/// type are both changed: of the programs that read the file, some go by the
/// first and some by the last.
pub(super) fn set_default(text: &str, mime: &str, id: &str) -> (String, Change) {
    let mut change = Change::default();
    let mut out = String::with_capacity(text.len() + 64);
    // Where a new line goes: after the group's last entry, or its name.
    let mut place = None;
    for (inside, line) in walk(text) {
        if inside && is_of(line, mime) {
            let new = with_first(body(line), mime, id);
            out.push_str(&new);
            out.push_str(end(line));
            change.before.push(body(line).to_string());
            change.wrote.push(new);
        } else {
            out.push_str(line);
        }
        if inside || line.trim() == DEFAULTS {
            place = Some(out.len());
        }
    }
    if !change.wrote.is_empty() {
        return (out, change);
    }
    let new = format!("{mime}={id}");
    change.wrote.push(new.clone());
    let ends = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let at = place.unwrap_or_else(|| {
        if !out.is_empty() {
            if !out.ends_with('\n') {
                out.push_str(ends);
            }
            out.push_str(ends);
        }
        out.push_str(DEFAULTS);
        out.push_str(ends);
        out.len()
    });
    insert(&mut out, at, &new, ends);
    (out, change)
}

/// Put the line `new` at `at`, on a line of its own.
fn insert(text: &mut String, at: usize, new: &str, ends: &str) {
    let before = if at > 0 && !text[..at].ends_with('\n') {
        ends
    } else {
        ""
    };
    // The file goes on not ending its last line, if it did not.
    let after = if before.is_empty() { ends } else { "" };
    text.insert_str(at, &format!("{before}{new}{after}"));
}

/// `text` with the lines of `mime` as they were before `change`. `None` when
/// they are no longer what the change wrote: somebody else has the word.
pub(super) fn undo_default(text: &str, mime: &str, change: &Change) -> Option<String> {
    let now: Vec<&str> = walk(text)
        .filter(|(inside, line)| *inside && is_of(line, mime))
        .map(|(_, line)| body(line))
        .collect();
    if now != change.wrote {
        return None;
    }
    let mut before = change.before.iter();
    let mut out = String::with_capacity(text.len());
    for (inside, line) in walk(text) {
        if !(inside && is_of(line, mime)) {
            out.push_str(line);
        } else if let Some(old) = before.next() {
            out.push_str(old);
            out.push_str(end(line));
        }
    }
    Some(out)
}

// ── The list of terminals ───────────────────────────────────────────────

/// The terminals `text` names, the first choice first. Lines that begin with
/// something else than a name are orders to `xdg-terminal-exec`.
pub(super) fn terminals(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| names_one(l))
}

fn names_one(line: &str) -> bool {
    line.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}

/// The desktop file in a line of the list, without the action after it.
pub(super) fn terminal_id(line: &str) -> &str {
    line.split_once(':').map_or(line, |(id, _)| id)
}

/// `text` with `id` in front of the terminals it names, and what that
/// changed. No line of theirs is touched.
pub(super) fn set_terminal(text: &str, id: &str) -> (String, Change) {
    if terminals(text).next().is_some_and(|l| terminal_id(l) == id) {
        return (text.to_string(), Change::default());
    }
    let mut at = 0;
    let mut place = text.len();
    for line in text.split_inclusive('\n') {
        if names_one(line.trim()) {
            place = at;
            break;
        }
        at += line.len();
    }
    let ends = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    insert(&mut out, place, id, ends);
    let change = Change {
        before: Vec::new(),
        wrote: vec![id.to_string()],
    };
    (out, change)
}

/// `text` without the line that [`set_terminal`] put first. `None` when it is
/// no longer the first.
pub(super) fn undo_terminal(text: &str, change: &Change) -> Option<String> {
    let ours = change.wrote.first()?;
    (terminals(text).next() == Some(ours)).then(|| without_first(text, ours))
}

fn without_first(text: &str, line: &str) -> String {
    let mut gone = false;
    text.split_inclusive('\n')
        .filter(|l| {
            let this = !gone && l.trim() == line;
            gone |= this;
            !this
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What people and programs leave in this file, and more.
    const THEIRS: &str = "# my own list, do not touch\n\
        \n\
        [Added Associations]\n\
        text/html=editor.desktop;\n\
        x-scheme-handler/https=other.desktop;\n\
        \n\
        [Default Applications]\n\
        # the browser\n\
        text/html=one.desktop;two.desktop;\n\
        x-scheme-handler/https = one.desktop\n\
        a line that means nothing\n\
        application/x-unknown=thing.desktop\n\
        \n\
        # images\n\
        image/png=view.desktop\n\
        \n\
        [X-Something Else]\n\
        text/html=kept\n\
        last=line";

    #[test]
    fn only_the_line_of_the_type_changes() {
        let (new, change) = set_default(THEIRS, "text/html", "two.desktop");
        let expected = THEIRS.replace(
            "text/html=one.desktop;two.desktop;",
            "text/html=two.desktop;one.desktop;",
        );
        assert_eq!(new, expected);
        assert_eq!(undo_default(&new, "text/html", &change).unwrap(), THEIRS);

        // Space around the `=` hides a line from `xdg-mime`.
        let (new, change) = set_default(THEIRS, "x-scheme-handler/https", "one.desktop");
        assert_eq!(
            new,
            THEIRS.replace("https = one.desktop", "https=one.desktop")
        );
        assert_eq!(
            undo_default(&new, "x-scheme-handler/https", &change).unwrap(),
            THEIRS
        );
    }

    #[test]
    fn a_new_line_goes_to_the_end_of_its_group() {
        let (new, change) = set_default(THEIRS, "application/pdf", "read.desktop");
        let expected = THEIRS.replace(
            "image/png=view.desktop\n",
            "image/png=view.desktop\napplication/pdf=read.desktop\n",
        );
        assert_eq!(new, expected);
        assert_eq!(
            undo_default(&new, "application/pdf", &change).unwrap(),
            THEIRS
        );
    }

    #[test]
    fn a_line_that_says_so_already_stays() {
        let (new, _) = set_default(THEIRS, "text/html", "one.desktop");
        assert_eq!(new, THEIRS);
    }

    #[test]
    fn a_type_named_twice_is_changed_twice() {
        let text = "[Default Applications]\na/b=x.desktop\nc/d=x.desktop\na/b=y.desktop\n";
        let (new, change) = set_default(text, "a/b", "z.desktop");
        assert_eq!(
            new,
            "[Default Applications]\na/b=z.desktop;x.desktop\nc/d=x.desktop\na/b=z.desktop;y.desktop\n"
        );
        assert_eq!(undo_default(&new, "a/b", &change).unwrap(), text);
    }

    #[test]
    fn files_that_are_short_of_something() {
        let set = |text: &str| set_default(text, "a/b", "x.desktop").0;
        let group = "[Default Applications]\na/b=x.desktop\n";
        assert_eq!(set(""), group);
        assert_eq!(set("[Default Applications]\n"), group);
        assert_eq!(set("[Default Applications]"), group.trim_end());
        assert_eq!(set("[Other]\nk=v"), format!("[Other]\nk=v\n\n{group}"));
        assert_eq!(
            set("[Default Applications]\r\nc/d=y.desktop\r\n"),
            "[Default Applications]\r\nc/d=y.desktop\r\na/b=x.desktop\r\n"
        );
        // A comment is no entry.
        assert_eq!(
            set("[Default Applications]\n#a/b=y.desktop\n"),
            "[Default Applications]\na/b=x.desktop\n#a/b=y.desktop\n"
        );
    }

    #[test]
    fn what_somebody_changed_since_is_theirs() {
        let (new, change) = set_default(THEIRS, "image/png", "paint.desktop");
        let edited = new.replace("image/png=paint", "image/png=gimp");
        assert_eq!(undo_default(&edited, "image/png", &change), None);
        // Another line, though, does not matter.
        let edited = new.replace("# images", "# pictures");
        assert_eq!(
            undo_default(&edited, "image/png", &change).unwrap(),
            THEIRS.replace("# images", "# pictures")
        );
    }

    const LIST: &str =
        "# terminals\n/execarg_default:b.desktop:-x\n\n-c.desktop\nb.desktop:new\na.desktop\n";

    #[test]
    fn a_terminal_goes_in_front_and_comes_out_again() {
        assert_eq!(
            terminals(LIST).collect::<Vec<_>>(),
            ["b.desktop:new", "a.desktop"]
        );
        let (one, change) = set_terminal(LIST, "a.desktop");
        assert_eq!(
            one,
            LIST.replace("b.desktop:new", "a.desktop\nb.desktop:new")
        );
        assert_eq!(undo_terminal(&one, &change).unwrap(), LIST);
        // Their first line, chosen.
        assert_eq!(
            set_terminal(LIST, "b.desktop"),
            (LIST.into(), Change::default())
        );
        // Somebody put another in front.
        assert_eq!(undo_terminal(&format!("q.desktop\n{one}"), &change), None);
        assert_eq!(set_terminal("", "a.desktop").0, "a.desktop\n");
        assert_eq!(set_terminal("# x", "a.desktop").0, "# x\na.desktop");
    }
}
