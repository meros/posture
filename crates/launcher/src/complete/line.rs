//! Reading a command line as far as completing a word of it needs: which word
//! the cursor is in, what it says so far, and whether it names a command.
//!
//! Nothing is evaluated. `~` and the variables of the environment are filled
//! in, since a path cannot be found without them. A word with anything else
//! that a shell would work out (`$(…)`, a pattern, `${x:-y}`) has no value
//! here, and gets no completions.

use std::path::{Path, PathBuf};

use super::quote::{Quote, Shell};

/// What a line is read against.
pub struct Context<'a> {
    pub shell: Shell,
    /// The folder the command would run in.
    pub folder: &'a Path,
    pub var: &'a dyn Fn(&str) -> Option<String>,
    /// The home folder of a user, by name.
    pub home_of: &'a dyn Fn(&str) -> Option<String>,
}

/// What the word at the cursor is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Command,
    /// A word after a command: the command and the words between, None for one
    /// with no value here.
    Argument(Vec<Option<String>>),
    /// The file of a `>` or a `<`.
    Redirect,
    /// Nothing that can be completed: a number of a redirect, an option of `sudo`.
    Other,
}

/// The word at the cursor. Offsets into the line are bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub place: Place,
    pub cursor: usize,
    /// Where it ends in the line.
    pub end: usize,
    /// Its value up to the cursor.
    pub text: Vec<u8>,
    /// Its value after the cursor, and for each byte of that the offset in the
    /// line after it; None where it has no value.
    pub rest: Option<Vec<(u8, usize)>>,
    /// The quotes at the cursor.
    pub quote: Quote,
    /// Where in `text` the path begins: 0, or after the `=` of `--file=`.
    pub path_at: usize,
    /// Where in `text` the last part of the path begins.
    pub name_at: usize,
    /// Where in the line that part begins, and the quotes there. None when a
    /// variable wrote some of it.
    pub name_raw: Option<(usize, Quote)>,
    /// The `=` that a path could also begin after: its offset in `text`, and
    /// in the line.
    pub equals: Option<(usize, usize)>,
    /// The name of a variable that ends at the cursor: `$HO`.
    pub variable: Option<String>,
    /// The word is `~` and no more.
    pub tilde: bool,
    /// A word of the program's own completes it, not a file.
    pub of_program: bool,
    /// The folder that a relative path starts from; None when an earlier `cd`
    /// went somewhere unknown.
    pub folder: Option<PathBuf>,
}

impl Word {
    pub fn dir(&self) -> &[u8] {
        &self.text[self.path_at..self.name_at]
    }

    pub fn name(&self) -> &[u8] {
        &self.text[self.name_at..]
    }

    /// The same word with its path read from after the `=`.
    pub fn after_equals(&self) -> Option<Word> {
        let (at, raw) = self.equals?;
        if self.path_at > at {
            return None;
        }
        let mut word = self.clone();
        word.path_at = at + 1;
        if word.name_at <= at {
            word.name_at = at + 1;
            word.name_raw = Some((raw + 1, Quote::None));
        }
        Some(word)
    }
}

/// The word being read.
#[derive(Clone, Default)]
struct Reading {
    /// Its value, each byte with the offset in the line after it.
    text: Vec<(u8, usize)>,
    active: bool,
    /// It has no value here.
    unknown: bool,
    name_at: usize,
    name_raw: Option<(usize, Quote)>,
    equals: Option<(usize, usize)>,
    variable: Option<String>,
    tilde: bool,
}

impl Reading {
    fn value(&self) -> Option<String> {
        let bytes = self.text.iter().map(|(b, _)| *b).collect();
        (!self.unknown).then(|| String::from_utf8(bytes).ok())?
    }
}

/// One level of the line: the line itself, or what is inside `$(…)`.
struct Frame {
    closer: Option<char>,
    /// The words of the command so far.
    words: Vec<Option<String>>,
    redirect: Option<Place>,
    word: Reading,
    quote: Quote,
    folder: Option<PathBuf>,
    /// Arithmetic, where words are not commands.
    sums: bool,
}

struct Snapshot {
    depth: usize,
    word: Reading,
    quote: Quote,
    place: Place,
    folder: Option<PathBuf>,
}

struct Reader<'a> {
    line: &'a str,
    cx: &'a Context<'a>,
    cursor: usize,
    frames: Vec<Frame>,
    taken: Option<Snapshot>,
    done: Option<Word>,
    /// There is nothing to complete at the cursor.
    stopped: bool,
    /// Variables that the line itself sets: the environment's value is not theirs.
    assigned: Vec<String>,
}

/// The word of `line` that the cursor (a byte offset) is in or beside. None
/// where nothing can be completed.
pub fn word_at(line: &str, cursor: usize, cx: &Context<'_>) -> Option<Word> {
    if !line.is_char_boundary(cursor) {
        return None;
    }
    let mut r = Reader {
        line,
        cx,
        cursor,
        frames: vec![Frame::new(None, Some(cx.folder.to_path_buf()))],
        taken: None,
        done: None,
        stopped: false,
        assigned: Vec::new(),
    };
    r.read();
    r.done
}

/// Words before a command that are not the command, with those of their
/// options that take a value.
const BEFORE_A_COMMAND: &[(&str, &[&str])] = &[
    ("!", &[]),
    ("{", &[]),
    ("and", &[]),
    ("begin", &[]),
    ("builtin", &[]),
    ("command", &[]),
    ("do", &[]),
    ("doas", &["-u", "-C"]),
    ("elif", &[]),
    ("else", &[]),
    ("env", &["-u", "-C", "-S", "--unset", "--chdir"]),
    ("exec", &["-a"]),
    ("if", &[]),
    ("nice", &["-n"]),
    ("nohup", &[]),
    ("not", &[]),
    ("or", &[]),
    ("setsid", &[]),
    (
        "sudo",
        &[
            "-u", "-g", "-h", "-p", "-C", "-D", "-r", "-R", "-t", "-T", "-U",
        ],
    ),
    ("then", &[]),
    ("time", &["-f", "-o"]),
    ("until", &[]),
    ("while", &[]),
    ("xargs", &["-a", "-d", "-E", "-I", "-L", "-n", "-P", "-s"]),
];

/// The variable that `word` sets, if it is `NAME=value`.
fn assigns(word: &str) -> Option<&str> {
    let (name, _) = word.split_once('=')?;
    let mut chars = name.chars();
    let ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    ok.then_some(name)
}

/// What a word after `words` is.
fn place_after(words: &[Option<String>]) -> Place {
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let Some(word) = word.as_deref() else {
            return Place::Argument(words[at..].to_vec());
        };
        if assigns(word).is_some() {
            at += 1;
            continue;
        }
        let Some((_, valued)) = BEFORE_A_COMMAND.iter().find(|(w, _)| *w == word) else {
            return Place::Argument(words[at..].to_vec());
        };
        at += 1;
        while let Some(Some(option)) = words.get(at) {
            if !option.starts_with('-') {
                break;
            }
            at += 1;
            if option == "--" {
                break;
            }
            if valued.contains(&option.as_str()) {
                if at >= words.len() {
                    return Place::Other;
                }
                at += 1;
            }
        }
    }
    Place::Command
}

impl Frame {
    fn new(closer: Option<char>, folder: Option<PathBuf>) -> Self {
        Frame {
            closer,
            words: Vec::new(),
            redirect: None,
            word: Reading::default(),
            quote: Quote::None,
            folder,
            sums: false,
        }
    }

    fn place(&self) -> Place {
        if self.sums {
            Place::Other
        } else if let Some(place) = &self.redirect {
            place.clone()
        } else {
            place_after(&self.words)
        }
    }
}

impl Reader<'_> {
    fn top(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("the line's own frame stays")
    }

    fn peek(&self, at: usize) -> Option<char> {
        self.line[at..].chars().next()
    }

    fn is_over(&self) -> bool {
        self.stopped || self.done.is_some()
    }

    fn read(&mut self) {
        let mut at = 0;
        while !self.is_over() {
            if at == self.cursor && self.taken.is_none() {
                self.take(at);
            }
            // The cursor is inside something read as one: `\ `, `$HOME`.
            if at > self.cursor && self.taken.is_none() {
                return;
            }
            let Some(c) = self.peek(at) else { break };
            let next = at + c.len_utf8();
            at = match self.top().quote {
                Quote::None => self.plain(c, at, next),
                Quote::Single => self.single(c, next),
                Quote::Double => self.double(c, at, next),
                Quote::Dollar => self.dollar(c, at, next),
            };
            at = at.min(self.line.len());
        }
        while !self.is_over() && !self.frames.is_empty() {
            self.end_word(at);
            self.frames.pop();
        }
    }

    /// The cursor is here: the word as far as it goes.
    fn take(&mut self, at: usize) {
        let depth = self.frames.len();
        let frame = self.top();
        let mut word = frame.word.clone();
        if !word.active {
            word.name_raw = Some((at, Quote::None));
        }
        self.taken = Some(Snapshot {
            depth,
            word,
            quote: frame.quote,
            place: frame.place(),
            folder: frame.folder.clone(),
        });
    }

    /// The word being read ends before `at`.
    fn end_word(&mut self, at: usize) {
        let depth = self.frames.len();
        let word = std::mem::take(&mut self.top().word);
        if let Some(taken) = self.taken.take_if(|t| t.depth == depth) {
            self.finish(taken, &word, at);
            return;
        }
        if !word.active {
            return;
        }
        let frame = self.top();
        if frame.redirect.take().is_some() {
            return;
        }
        let value = word.value();
        if let Some(name) = value.as_deref().and_then(assigns)
            && matches!(place_after(&frame.words), Place::Command)
        {
            let name = name.to_string();
            self.assigned.push(name);
        }
        self.top().words.push(value);
    }

    fn finish(&mut self, taken: Snapshot, whole: &Reading, end: usize) {
        let before = taken.word;
        let text: Vec<u8> = before.text.iter().map(|(b, _)| *b).collect();
        if before.variable.is_none() && (before.unknown || taken.place == Place::Other) {
            self.stopped = true;
            return;
        }
        let rest =
            (!whole.unknown).then(|| whole.text.get(text.len()..).unwrap_or_default().to_vec());
        self.done = Some(Word {
            place: taken.place,
            cursor: self.cursor,
            end: end.max(self.cursor),
            rest,
            quote: taken.quote,
            path_at: 0,
            name_at: before.name_at,
            name_raw: before.name_raw,
            equals: before.equals,
            variable: before.variable,
            tilde: before.tilde,
            of_program: false,
            folder: taken.folder,
            text,
        });
    }

    /// The word goes on, or begins at `at`.
    fn begin(&mut self, at: usize) -> &mut Reading {
        let quote = self.top().quote;
        let word = &mut self.top().word;
        if !word.active {
            word.active = true;
            word.name_raw = Some((at, quote));
        }
        word.variable = None;
        word.tilde = false;
        word
    }

    /// `c`, written as the characters up to `next`, belongs to the word.
    fn push(&mut self, c: char, at: usize, next: usize) {
        let quote = self.top().quote;
        let word = self.begin(at);
        let mut buf = [0; 4];
        for b in c.encode_utf8(&mut buf).bytes() {
            word.text.push((b, next));
        }
        if c == '/' {
            word.name_at = word.text.len();
            word.name_raw = Some((next, quote));
        }
    }

    fn unknown(&mut self, at: usize) {
        self.begin(at).unknown = true;
    }

    /// A value that stands in the line as something else up to `next`.
    fn fill_in(&mut self, value: Option<String>, at: usize, next: usize) {
        let quote = self.top().quote;
        let unquoted = quote == Quote::None;
        // Unquoted, bash splits a value at spaces and reads patterns in it.
        let splits = unquoted && matches!(self.cx.shell, Shell::Bash | Shell::Sh);
        let word = self.begin(at);
        match value {
            Some(v) if !(splits && v.contains([' ', '\t', '\n', '*', '?', '['])) => {
                word.text.extend(v.bytes().map(|b| (b, next)));
                if let Some(slash) = v.rfind('/') {
                    word.name_at = word.text.len() - (v.len() - slash - 1);
                }
                let begins_after = v.ends_with('/');
                word.name_raw = begins_after.then_some((next, quote));
            }
            _ => word.unknown = true,
        }
    }

    /// The command ends: the next word is a command again.
    fn end_command(&mut self, at: usize, separator: &str) {
        self.end_word(at);
        if self.is_over() {
            return;
        }
        let home = self.home();
        let frame = self.top();
        let words = std::mem::take(&mut frame.words);
        frame.redirect = None;
        let Place::Argument(command) = place_after(&words) else {
            return;
        };
        if !matches!(command[0].as_deref(), Some("cd" | "pushd")) {
            return;
        }
        // Only what runs after it, in the same shell, is in the new folder.
        frame.folder = match (separator, command.get(1), command.len()) {
            ("|" | "&" | "|&", ..) => frame.folder.take(),
            ("||", ..) => None,
            (_, None, _) => home,
            (_, Some(Some(dir)), 2) if !dir.starts_with('-') => {
                frame.folder.take().map(|f| f.join(dir))
            }
            _ => None,
        };
    }

    fn home(&self) -> Option<PathBuf> {
        (self.cx.var)("HOME").map(PathBuf::from)
    }

    /// Into `$(…)` and its like: a line of its own.
    fn enter(&mut self, closer: char, sums: bool) {
        let folder = self.top().folder.clone();
        let mut frame = Frame::new(Some(closer), folder);
        frame.sums = sums || self.top().sums;
        self.frames.push(frame);
    }

    fn leave(&mut self, at: usize) {
        self.end_word(at);
        if !self.is_over() && self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    fn closes(&mut self, c: char) -> bool {
        self.top().closer == Some(c)
    }

    fn plain(&mut self, c: char, at: usize, next: usize) -> usize {
        let fish = self.cx.shell == Shell::Fish;
        match c {
            ' ' | '\t' => {
                self.end_word(at);
                next
            }
            '\n' | ';' => {
                self.end_command(at, ";");
                next
            }
            '|' | '&' => self.separator(c, at, next),
            '<' | '>' => self.redirect(c, at, next),
            '\'' => {
                self.begin(at);
                self.top().quote = Quote::Single;
                next
            }
            '"' => {
                self.begin(at);
                self.top().quote = Quote::Double;
                next
            }
            '\\' => match self.peek(next) {
                None => {
                    self.unknown(at);
                    next
                }
                Some(_) if fish => self.escape(at, next),
                Some(e) => {
                    self.push(e, at, next + e.len_utf8());
                    next + e.len_utf8()
                }
            },
            '$' => self.variable(at, next),
            '`' if !fish => {
                if self.closes('`') {
                    self.leave(at);
                } else {
                    self.unknown(at);
                    self.enter('`', false);
                }
                next
            }
            '(' => {
                if self.top().word.active || fish {
                    self.unknown(at);
                }
                let sums = self.peek(next) == Some('(') && !self.top().word.active;
                self.enter(')', sums);
                next
            }
            ')' => {
                if self.closes(')') {
                    self.leave(at);
                } else {
                    self.end_command(at, ")");
                }
                next
            }
            '#' if !self.top().word.active => {
                self.end_word(at);
                // The cursor is in a comment, or its word has ended here.
                self.stopped = true;
                next
            }
            '*' | '?' | '[' => {
                self.push(c, at, next);
                self.unknown(at);
                next
            }
            '{' | '}' => {
                let alone = !self.top().word.active
                    && self
                        .peek(next)
                        .is_none_or(|n| n.is_whitespace() || n == ';');
                self.push(c, at, next);
                if !alone {
                    self.unknown(at);
                }
                next
            }
            '~' if !self.top().word.active || self.after_assignment() => self.tilde(at, next),
            '=' => {
                if !self.top().word.active && self.cx.shell == Shell::Zsh {
                    self.unknown(at);
                }
                self.push(c, at, next);
                let word = &mut self.top().word;
                if word.equals.is_none() {
                    word.equals = Some((word.text.len() - 1, at));
                }
                next
            }
            c => {
                self.push(c, at, next);
                next
            }
        }
    }

    /// Whether the word so far is `NAME=` before a command.
    fn after_assignment(&mut self) -> bool {
        let frame = self.top();
        let ends = frame.word.text.last().is_some_and(|(b, _)| *b == b'=');
        ends && frame.word.value().is_some_and(|v| assigns(&v).is_some())
            && place_after(&frame.words) == Place::Command
    }

    fn separator(&mut self, c: char, at: usize, next: usize) -> usize {
        let after = self.peek(next);
        if c == '&' && after == Some('>') {
            self.end_word(at);
            return next;
        }
        let (what, end) = match (c, after) {
            ('&', Some('&')) => ("&&", next + 1),
            ('&', _) => ("&", next),
            (_, Some('|')) => ("||", next + 1),
            (_, Some('&')) => ("|&", next + 1),
            _ => ("|", next),
        };
        self.end_command(at, what);
        end
    }

    fn redirect(&mut self, c: char, at: usize, next: usize) -> usize {
        let word = &self.top().word;
        let number = word.active && word.text.iter().all(|(b, _)| b.is_ascii_digit());
        // The 2 of `2>` is no word. With the cursor at it there is nothing to complete.
        if number && self.taken.is_none() {
            self.top().word = Reading::default();
        }
        self.end_word(at);
        if self.is_over() {
            return next;
        }
        let after = self.peek(next);
        if after == Some('(') {
            self.unknown(at);
            self.enter(')', false);
            return next + 1;
        }
        let rest = &self.line[next..];
        let (length, place) = match (c, after) {
            ('<', Some('<')) if rest.starts_with("<<") => (2, Place::Other),
            ('<', Some('<')) => (1, Place::Other),
            (_, Some('&')) => (1, Place::Other),
            (_, Some('>' | '|')) => (1, Place::Redirect),
            _ => (0, Place::Redirect),
        };
        self.top().redirect = Some(place);
        next + length
    }

    fn tilde(&mut self, at: usize, next: usize) -> usize {
        let name: String = self.line[next..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
            .collect();
        let end = next + name.len();
        let value = if name.is_empty() {
            (self.cx.var)("HOME")
        } else if name.starts_with(['+', '-']) {
            None
        } else {
            (self.cx.home_of)(&name)
        };
        // `~` is never split nor read as a pattern.
        let known = value.is_some();
        let word = self.begin(at);
        if let Some(v) = value {
            word.text.extend(v.bytes().map(|b| (b, end)));
            word.name_at = word.text.len();
            word.name_raw = None;
        }
        word.unknown |= !known;
        word.tilde = known;
        end
    }

    /// `$` and what follows it, in or out of double quotes.
    fn variable(&mut self, at: usize, next: usize) -> usize {
        let plain = self.top().quote == Quote::None;
        let fish = self.cx.shell == Shell::Fish;
        match self.peek(next) {
            Some('\'') if plain && self.cx.shell.has_dollar_quotes() => {
                self.begin(at);
                self.top().quote = Quote::Dollar;
                next + 1
            }
            Some('"') if plain && self.cx.shell == Shell::Bash => next,
            Some('(') => {
                self.unknown(at);
                let sums = !fish && self.peek(next + 1) == Some('(');
                self.enter(')', sums);
                next + 1
            }
            Some('{') => {
                let inner = &self.line[next + 1..];
                let Some(length) = inner.find('}') else {
                    self.unknown(at);
                    return self.line.len();
                };
                let name = &inner[..length];
                let value = self.value_of(name);
                self.fill_in(value, at, next + length + 2);
                next + length + 2
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let length = self.line[next..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(self.line.len() - next);
                let end = next + length;
                let name = self.line[next..end].to_string();
                let value = self.value_of(&name);
                self.fill_in(value, at, end);
                self.top().word.variable = Some(name);
                end
            }
            Some(c) if c.is_ascii_digit() || "?$!#@*-".contains(c) => {
                self.unknown(at);
                next + 1
            }
            _ => {
                self.push('$', at, next);
                next
            }
        }
    }

    /// The value of a variable; None for one that is not set, or that the line sets.
    fn value_of(&self, name: &str) -> Option<String> {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if !name.chars().all(word) || self.assigned.iter().any(|a| a == name) {
            return None;
        }
        (self.cx.var)(name)
    }

    fn single(&mut self, c: char, next: usize) -> usize {
        let at = next - c.len_utf8();
        if c == '\'' {
            self.top().quote = Quote::None;
            return next;
        }
        if c == '\\'
            && self.cx.shell == Shell::Fish
            && let Some(e @ ('\'' | '\\')) = self.peek(next)
        {
            self.push(e, at, next + 1);
            return next + 1;
        }
        self.push(c, at, next);
        next
    }

    fn double(&mut self, c: char, at: usize, next: usize) -> usize {
        let fish = self.cx.shell == Shell::Fish;
        match c {
            '"' => {
                self.top().quote = Quote::None;
                next
            }
            '\\' => match self.peek(next) {
                Some(e @ ('"' | '\\' | '$')) => {
                    self.push(e, at, next + 1);
                    next + 1
                }
                Some('`') if !fish => {
                    self.push('`', at, next + 1);
                    next + 1
                }
                None => {
                    self.unknown(at);
                    next
                }
                _ => {
                    self.push('\\', at, next);
                    next
                }
            },
            '$' => self.variable(at, next),
            '`' if !fish => {
                self.unknown(at);
                self.enter('`', false);
                next
            }
            c => {
                self.push(c, at, next);
                next
            }
        }
    }

    fn dollar(&mut self, c: char, at: usize, next: usize) -> usize {
        match c {
            '\'' => {
                self.top().quote = Quote::None;
                next
            }
            '\\' => self.escape(at, next),
            c => {
                self.push(c, at, next);
                next
            }
        }
    }

    /// `\n`, `\x41` and their like: in `$'…'`, and anywhere in fish.
    fn escape(&mut self, at: usize, next: usize) -> usize {
        let Some(c) = self.peek(next) else {
            self.unknown(at);
            return next;
        };
        let after = next + c.len_utf8();
        let digits = |from: usize, most: usize, radix: u32| {
            let s: String = self.line[from..]
                .chars()
                .take(most)
                .take_while(|c| c.is_digit(radix))
                .collect();
            (u32::from_str_radix(&s, radix).ok(), from + s.len())
        };
        let simple = match c {
            'a' => Some('\x07'),
            'b' => Some('\x08'),
            'e' => Some('\x1b'),
            'f' => Some('\x0c'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\x0b'),
            _ => None,
        };
        if let Some(c) = simple {
            self.push(c, at, after);
            return after;
        }
        let (byte, end) = match c {
            '0'..='7' => digits(next, 3, 8),
            'x' | 'X' => digits(after, 2, 16),
            'u' | 'U' => {
                let (code, end) = digits(after, if c == 'u' { 4 } else { 8 }, 16);
                match code.and_then(char::from_u32) {
                    Some(c) => self.push(c, at, end),
                    None => self.unknown(at),
                }
                return end;
            }
            c if c.is_ascii_alphanumeric() => (None, after),
            c => {
                self.push(c, at, after);
                return after;
            }
        };
        match byte.and_then(|b| u8::try_from(b).ok()) {
            // Not through `push`: a byte of its own need not be a character.
            Some(b) if b != 0 && b != b'/' => self.begin(at).text.push((b, end)),
            Some(b'/') => self.push('/', at, end),
            _ => self.unknown(at),
        }
        end
    }
}
