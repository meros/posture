//! Writing a name so that the shell reads the same name back, and showing one
//! that holds characters a line cannot show.

/// The shells whose quoting differs in what is written here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// Any other POSIX shell: it has no way to write a control character.
    Sh,
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// By the program's name: `/run/current-system/sw/bin/zsh`.
    pub fn of(program: &str) -> Self {
        match program.rsplit('/').next().unwrap_or(program) {
            "bash" | "ksh" | "mksh" => Shell::Bash,
            "zsh" => Shell::Zsh,
            "fish" => Shell::Fish,
            _ => Shell::Sh,
        }
    }

    /// Whether `$'\n'` is a way to write a newline.
    pub(super) fn has_dollar_quotes(self) -> bool {
        matches!(self, Shell::Bash | Shell::Zsh)
    }
}

/// What quotes a place in the line is inside of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quote {
    None,
    Single,
    Double,
    /// `$'…'`.
    Dollar,
}

impl Quote {
    pub(super) fn closer(self) -> &'static str {
        match self {
            Quote::None => "",
            Quote::Single | Quote::Dollar => "'",
            Quote::Double => "\"",
        }
    }
}

/// A character that would move, hide or reorder what is around it in a line
/// of text. It is never written into the field, nor shown, as itself.
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// A piece of a name: text that can stand in the field, or bytes that cannot.
enum Piece<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
}

fn pieces(name: &[u8]) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    for chunk in name.utf8_chunks() {
        let text = chunk.valid();
        let mut from = 0;
        for (at, c) in text.char_indices().filter(|(_, c)| is_unsafe(*c)) {
            if at > from {
                out.push(Piece::Text(&text[from..at]));
            }
            from = at + c.len_utf8();
            out.push(Piece::Bytes(&text.as_bytes()[at..from]));
        }
        if from < text.len() {
            out.push(Piece::Text(&text[from..]));
        }
        if !chunk.invalid().is_empty() {
            out.push(Piece::Bytes(chunk.invalid()));
        }
    }
    out
}

/// `name` for a label: on one line, and nothing in it acts on the text around.
pub fn shown(name: &[u8]) -> String {
    let mut out = String::new();
    for piece in pieces(name) {
        match piece {
            Piece::Text(t) => out.push_str(t),
            Piece::Bytes(b) => match std::str::from_utf8(b) {
                Ok(s) => out.extend(s.chars().flat_map(char::escape_default)),
                Err(_) => out.push('\u{fffd}'),
            },
        }
    }
    out
}

/// `name` as it is written in the line where the quotes are `quote`, which it
/// leaves as they were. `at_start` says that a word begins with it. None when
/// `shell` has no way to write it.
pub fn write(name: &[u8], shell: Shell, quote: Quote, at_start: bool) -> Option<String> {
    let mut out = String::with_capacity(name.len() + 8);
    let mut first = at_start;
    for piece in pieces(name) {
        match piece {
            Piece::Text(text) => {
                for c in text.chars() {
                    write_char(&mut out, c, shell, quote, std::mem::take(&mut first));
                }
            }
            Piece::Bytes(bytes) => {
                first = false;
                write_bytes(&mut out, bytes, shell, quote)?;
            }
        }
    }
    Some(out)
}

fn write_char(out: &mut String, c: char, shell: Shell, quote: Quote, first: bool) {
    let escape = match quote {
        Quote::None => {
            let plain = c.is_ascii_alphanumeric()
                || !c.is_ascii()
                || matches!(c, '_' | '-' | '.' | '/' | ',' | '+' | ':' | '@')
                // `=ls` is a path in zsh, `%1` a job.
                || (matches!(c, '=' | '%') && !first);
            !plain
        }
        Quote::Single if shell == Shell::Fish => matches!(c, '\'' | '\\'),
        Quote::Single => {
            if c == '\'' {
                out.push_str(r"'\''");
                return;
            }
            false
        }
        Quote::Double if shell == Shell::Fish => matches!(c, '"' | '\\' | '$'),
        Quote::Double => matches!(c, '"' | '\\' | '$' | '`'),
        Quote::Dollar => matches!(c, '\'' | '\\'),
    };
    if escape {
        out.push('\\');
    }
    out.push(c);
}

fn write_bytes(out: &mut String, bytes: &[u8], shell: Shell, quote: Quote) -> Option<()> {
    use std::fmt::Write as _;
    if shell == Shell::Fish {
        // Fish reads these only outside quotes.
        out.push_str(quote.closer());
        for b in bytes {
            let _ = write!(out, "\\X{b:02x}");
        }
        out.push_str(quote.closer());
        return Some(());
    }
    if !shell.has_dollar_quotes() {
        return None;
    }
    if quote != Quote::Dollar {
        out.push_str(quote.closer());
        out.push_str("$'");
    }
    for b in bytes {
        match b {
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            // Three digits always, so a digit after it is not read with it.
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    if quote != Quote::Dollar {
        out.push('\'');
        out.push_str(quote.closer());
    }
    Some(())
}
