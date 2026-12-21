//! Tolerant JSON analysis shared by the inspector and the interface: tokens
//! for colouring, re-indenting, compacting and checking.
//!
//! [`tokens`] never fails: it splits any text, valid JSON or not, into
//! consecutive pieces that cover it exactly, so a half-typed document can be
//! coloured while it is edited. [`pretty`] and [`compact`] only run on valid
//! JSON and copy every piece literally, so they change whitespace and nothing
//! else: the order of the keys and the text of each number and string are the
//! ones of the original.

use std::fmt;

/// What a piece of text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// A string followed (after blanks) by `:`.
    Key,
    /// Any other string.
    String,
    /// A number, taken as a single piece.
    Number,
    /// `true` or `false`.
    Bool,
    /// `null`.
    Null,
    /// One of `{ } [ ] , :`.
    Punct,
    /// A run of blanks and line breaks.
    Space,
    /// Anything that is not JSON.
    Invalid,
}

/// A piece of the text: a byte range that starts and ends on character
/// boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

/// Why a text is not valid JSON. Positions count from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at line {} column {}",
            self.message, self.line, self.column
        )
    }
}

impl std::error::Error for JsonError {}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn is_number_char(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E')
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// End of the string that starts at `start` (which holds the opening quote),
/// and whether it was closed. An unclosed string stops before the line break:
/// a raw line break cannot be part of a JSON string.
fn scan_string(text: &str, start: usize) -> (usize, bool) {
    let mut chars = text[start + 1..].char_indices();
    while let Some((offset, c)) = chars.next() {
        let at = start + 1 + offset;
        match c {
            '"' => return (at + 1, true),
            '\n' | '\r' => return (at, false),
            '\\' => {
                // An escape takes the next character, unless it ends the line.
                if text[at + 1..]
                    .chars()
                    .next()
                    .is_some_and(|n| !matches!(n, '\n' | '\r'))
                {
                    chars.next();
                }
            }
            _ => {}
        }
    }
    (text.len(), false)
}

/// Whether, after the blanks that follow `from`, comes a `:`.
fn colon_follows(text: &str, from: usize) -> bool {
    text[from..]
        .chars()
        .find(|c| !is_blank(*c))
        .is_some_and(|c| c == ':')
}

/// Splits `text` into consecutive pieces that cover it exactly, never failing
/// and never panicking, whatever the text is.
pub fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let c = text[at..].chars().next().expect("inside the text");
        let (kind, end) = match c {
            c if is_blank(c) => (TokenKind::Space, run(text, at, is_blank)),
            '{' | '}' | '[' | ']' | ',' | ':' => (TokenKind::Punct, at + 1),
            '"' => match scan_string(text, at) {
                (end, true) if colon_follows(text, end) => (TokenKind::Key, end),
                (end, true) => (TokenKind::String, end),
                (end, false) => (TokenKind::Invalid, end),
            },
            c if c == '-' || c.is_ascii_digit() => {
                (TokenKind::Number, run(text, at, is_number_char))
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let end = run(text, at, is_word_char);
                let kind = match &text[at..end] {
                    "true" | "false" => TokenKind::Bool,
                    "null" => TokenKind::Null,
                    _ => TokenKind::Invalid,
                };
                (kind, end)
            }
            c => (TokenKind::Invalid, at + c.len_utf8()),
        };
        out.push(Token {
            kind,
            start: at,
            end,
        });
        at = end;
    }
    out
}

/// End of the run of characters that satisfy `pred`, starting at `from`.
fn run(text: &str, from: usize, pred: fn(char) -> bool) -> usize {
    text[from..]
        .char_indices()
        .find(|(_, c)| !pred(*c))
        .map_or(text.len(), |(offset, _)| from + offset)
}

/// Checks that `text` is one valid JSON value.
pub fn check(text: &str) -> Result<(), JsonError> {
    serde_json::from_str::<serde::de::IgnoredAny>(text)
        .map(|_| ())
        .map_err(|e| {
            let full = e.to_string();
            let message = full
                .rsplit_once(" at line ")
                .map_or(full.as_str(), |(head, _)| head)
                .to_string();
            JsonError {
                line: e.line().max(1),
                column: e.column().max(1),
                message,
            }
        })
}

/// The pieces of `text` that are not blanks, once it is known to be valid.
fn significant(text: &str) -> Vec<(TokenKind, &str)> {
    tokens(text)
        .into_iter()
        .filter(|t| t.kind != TokenKind::Space)
        .map(|t| (t.kind, &text[t.start..t.end]))
        .collect()
}

fn indent(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// The most [`pretty`] will write. Indenting costs two spaces per level on
/// every line, so a deeply nested document grows with the square of its depth
/// (16 KB nested 8 000 levels would become 128 MB); past this size the text is
/// left as it is instead of eating the memory of the app.
pub const MAX_PRETTY_BYTES: usize = 32 * 1024 * 1024;

/// Re-indents valid JSON with two spaces per level, `": "` after each key and
/// empty `{}` and `[]` on one line. `None` when `text` is not valid JSON or the
/// result would be larger than [`MAX_PRETTY_BYTES`].
pub fn pretty(text: &str) -> Option<String> {
    check(text).ok()?;
    let pieces = significant(text);
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0usize;
    let mut i = 0;
    while i < pieces.len() {
        if out.len() > MAX_PRETTY_BYTES {
            return None;
        }
        let (kind, piece) = pieces[i];
        if kind != TokenKind::Punct {
            out.push_str(piece);
            i += 1;
            continue;
        }
        match piece {
            "{" | "[" => {
                let closes = pieces
                    .get(i + 1)
                    .is_some_and(|(k, p)| *k == TokenKind::Punct && matches!(*p, "}" | "]"));
                if closes {
                    out.push_str(piece);
                    out.push_str(pieces[i + 1].1);
                    i += 2;
                    continue;
                }
                out.push_str(piece);
                depth += 1;
                indent(&mut out, depth);
            }
            "}" | "]" => {
                depth = depth.saturating_sub(1);
                indent(&mut out, depth);
                out.push_str(piece);
            }
            "," => {
                out.push(',');
                indent(&mut out, depth);
            }
            ":" => out.push_str(": "),
            other => out.push_str(other),
        }
        i += 1;
    }
    Some(out)
}

/// Removes every blank outside the strings of valid JSON. `None` when `text`
/// is not valid JSON.
pub fn compact(text: &str) -> Option<String> {
    check(text).ok()?;
    let mut out = String::with_capacity(text.len());
    for (_, piece) in significant(text) {
        out.push_str(piece);
    }
    Some(out)
}
