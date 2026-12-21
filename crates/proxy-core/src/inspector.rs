//! In-memory inspector: the last requests the proxy handled, with their
//! headers and bodies, so a client can show what went through.
//!
//! Everything here lives in RAM only: nothing is ever written to disk, so the
//! cache keeps its guarantees (constitution, principle II) whatever the mode
//! is. Credentials are still hidden: the value of `Authorization`, `Cookie`,
//! `Set-Cookie` and the like never enters the inspector.

use std::collections::VecDeque;
use std::io::Read;
use std::sync::Mutex;

use bytes::Bytes;
use hyper::header::HeaderMap;

use crate::api::Source;
use crate::headers;
use crate::mode::Mode;

/// Most exchanges kept; the oldest is dropped first.
pub const RETAINED_EXCHANGES: usize = 1000;
/// Most body bytes kept in total; the oldest exchanges are dropped first.
pub const RETAINED_BYTES: usize = 64 * 1024 * 1024;
/// Largest body kept for one message; a longer one is cut.
pub const RETAINED_BODY_BYTES: usize = 8 * 1024 * 1024;
/// Largest size a compressed body may reach once decompressed for display.
pub const DECODED_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Most text of a body handed to the screen; a longer one is cut.
pub const PREVIEW_BYTES: usize = 1024 * 1024;

/// Value that replaces the one of a header that carries a secret.
pub const REDACTED: &str = "[redacted]";

/// One side of an exchange: the request or the response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    /// Headers in the order they arrived; secret values are [`REDACTED`].
    pub headers: Vec<(String, String)>,
    /// The body as it travelled (still compressed if it was), cut at
    /// [`RETAINED_BODY_BYTES`].
    pub body: Bytes,
    /// Size of the whole body, before any cut.
    pub body_len: usize,
}

/// One request and the response the proxy gave for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// Same number as the traffic entry of this request.
    pub id: u64,
    pub method: String,
    pub url: String,
    pub mode: Mode,
    pub source: Source,
    /// Key of the request in the cache, when it has one.
    pub key: Option<String>,
    pub at: String,
    pub status: u16,
    pub request: Message,
    /// The response as the proxy produced it, before the CORS headers it adds
    /// for local apps.
    pub response: Message,
}

/// Why a body is not shown exactly as it travelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyNote {
    /// It was compressed with these encodings and is shown decompressed.
    Decompressed(String),
    /// The compression is not supported, so the body cannot be shown.
    UnsupportedEncoding(String),
    /// The compressed data is damaged or cut; this is what could be read.
    DecodeFailed(String),
    /// The decompressed body hit [`DECODED_BODY_BYTES`] and was cut.
    DecodedTooLarge,
    /// The body is binary and has no text to show.
    Binary,
    /// The body is not valid UTF-8; invalid bytes are shown as `�`.
    NotUtf8,
    /// Only `kept` of `total` bytes were retained.
    CutAtCapture { kept: usize, total: usize },
    /// Only `shown` of `total` bytes of text are shown.
    CutForDisplay { shown: usize, total: usize },
}

/// A body ready to be read on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BodyView {
    /// The text, indented when it is JSON; `None` when it has none to show.
    pub text: Option<String>,
    /// Size in bytes once decompressed.
    pub size: usize,
    pub notes: Vec<BodyNote>,
}

/// Whether the header carries a secret and its value must not be kept.
fn redact(name: &str, value: String) -> String {
    if headers::is_forbidden(name) {
        REDACTED.to_string()
    } else {
        value
    }
}

fn retain(body: &Bytes, limit: usize) -> Bytes {
    if body.len() > limit {
        // A copy, so the rest of a huge body is not kept alive by this slice.
        Bytes::copy_from_slice(&body[..limit])
    } else {
        body.clone()
    }
}

impl Message {
    /// What the app sent.
    pub fn from_request(headers: &HeaderMap, body: &Bytes) -> Self {
        Self::build(
            headers.iter().map(|(name, value)| {
                (
                    name.as_str().to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            }),
            body,
            RETAINED_BODY_BYTES,
        )
    }

    /// What the proxy answered.
    pub fn from_response(headers: &[(String, String)], body: &Bytes) -> Self {
        Self::build(headers.iter().cloned(), body, RETAINED_BODY_BYTES)
    }

    fn build(headers: impl Iterator<Item = (String, String)>, body: &Bytes, limit: usize) -> Self {
        Self {
            headers: headers
                .map(|(name, value)| {
                    let value = redact(&name, value);
                    (name, value)
                })
                .collect(),
            body: retain(body, limit),
            body_len: body.len(),
        }
    }

    /// Value of the first header called `name`, ignoring the case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Whether the retained body is shorter than the original.
    pub fn is_cut(&self) -> bool {
        self.body.len() < self.body_len
    }

    /// The body as text for the screen: decompressed and, for JSON, indented.
    /// It does work proportional to the body, so call it once per message.
    pub fn view(&self) -> BodyView {
        let mut notes = Vec::new();
        if self.is_cut() {
            notes.push(BodyNote::CutAtCapture {
                kept: self.body.len(),
                total: self.body_len,
            });
        }
        let mut data = self.body.to_vec();
        let encodings = self.encodings();
        let mut applied = Vec::new();
        for encoding in encodings.iter().rev() {
            let Some(step) = decode_step(encoding, &data) else {
                notes.push(BodyNote::UnsupportedEncoding(encoding.clone()));
                return BodyView {
                    text: None,
                    size: data.len(),
                    notes,
                };
            };
            data = step.bytes;
            applied.push(encoding.as_str());
            match step.outcome {
                Outcome::Complete => {}
                Outcome::Failed => {
                    notes.push(BodyNote::DecodeFailed(encoding.clone()));
                    break;
                }
                Outcome::TooLarge => {
                    notes.push(BodyNote::DecodedTooLarge);
                    break;
                }
            }
        }
        if !applied.is_empty() {
            applied.reverse();
            notes.insert(0, BodyNote::Decompressed(applied.join(", ")));
        }
        let size = data.len();
        let text = match String::from_utf8(data) {
            Ok(text) => Some(text),
            Err(error) => {
                let bytes = error.into_bytes();
                if bytes.contains(&0) {
                    notes.push(BodyNote::Binary);
                    None
                } else {
                    notes.push(BodyNote::NotUtf8);
                    Some(String::from_utf8_lossy(&bytes).into_owned())
                }
            }
        };
        let text = text.map(|text| {
            if self.looks_like_json(&text) {
                pretty_json(&text).unwrap_or(text)
            } else {
                text
            }
        });
        BodyView {
            text: text.map(|text| cut_for_display(text, &mut notes)),
            size,
            notes,
        }
    }

    /// The `Content-Encoding` list, in the order it was applied; `identity`
    /// and empty entries mean nothing and are dropped.
    fn encodings(&self) -> Vec<String> {
        self.header("content-encoding")
            .unwrap_or_default()
            .split(',')
            .map(|token| token.trim().to_ascii_lowercase())
            .filter(|token| !token.is_empty() && token != "identity")
            .collect()
    }

    fn looks_like_json(&self, text: &str) -> bool {
        self.header("content-type")
            .is_some_and(|value| value.to_ascii_lowercase().contains("json"))
            || text.trim_start().starts_with(['{', '['])
    }
}

/// How a decoding step ended.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Complete,
    /// The data is damaged or cut; `bytes` holds what could be read.
    Failed,
    TooLarge,
}

struct Step {
    bytes: Vec<u8>,
    outcome: Outcome,
}

fn inflate(reader: impl Read) -> Step {
    let mut bytes = Vec::new();
    let mut limited = reader.take(DECODED_BODY_BYTES as u64 + 1);
    let outcome = match limited.read_to_end(&mut bytes) {
        Ok(_) if bytes.len() > DECODED_BODY_BYTES => {
            bytes.truncate(DECODED_BODY_BYTES);
            Outcome::TooLarge
        }
        Ok(_) => Outcome::Complete,
        Err(_) => Outcome::Failed,
    };
    Step { bytes, outcome }
}

/// Undoes one `Content-Encoding`; `None` when it is not supported.
fn decode_step(encoding: &str, input: &[u8]) -> Option<Step> {
    match encoding {
        "gzip" | "x-gzip" => Some(inflate(flate2::read::MultiGzDecoder::new(input))),
        "deflate" => {
            // The standard says zlib-wrapped data, but many servers send raw deflate.
            let zlib = inflate(flate2::read::ZlibDecoder::new(input));
            if zlib.outcome == Outcome::Failed && zlib.bytes.is_empty() {
                Some(inflate(flate2::read::DeflateDecoder::new(input)))
            } else {
                Some(zlib)
            }
        }
        "br" => Some(inflate(brotli_decompressor::Decompressor::new(input, 4096))),
        _ => None,
    }
}

/// Appends a newline and the indentation of `depth`.
fn newline(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// Re-indents valid JSON without changing its content or the order of its
/// keys; `None` if the text is not JSON.
fn pretty_json(text: &str) -> Option<String> {
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|next| next.is_whitespace()).is_some() {}
                let closer = if c == '{' { '}' } else { ']' };
                if chars.next_if_eq(&closer).is_some() {
                    out.push(closer);
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// Cuts `text` at [`PREVIEW_BYTES`], on a character boundary.
fn cut_for_display(mut text: String, notes: &mut Vec<BodyNote>) -> String {
    if text.len() > PREVIEW_BYTES {
        let total = text.len();
        let mut end = PREVIEW_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        notes.push(BodyNote::CutForDisplay { shown: end, total });
    }
    text
}

struct Inner {
    exchanges: VecDeque<Exchange>,
    bytes: usize,
}

/// The most recent exchanges, bounded by count and by size.
pub struct Inspector {
    inner: Mutex<Inner>,
    max_exchanges: usize,
    max_bytes: usize,
}

fn weight(exchange: &Exchange) -> usize {
    exchange.request.body.len() + exchange.response.body.len()
}

impl Default for Inspector {
    fn default() -> Self {
        Self::with_limits(RETAINED_EXCHANGES, RETAINED_BYTES)
    }
}

impl Inspector {
    /// An inspector that keeps at most `max_exchanges` exchanges and
    /// `max_bytes` of bodies.
    pub fn with_limits(max_exchanges: usize, max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                exchanges: VecDeque::new(),
                bytes: 0,
            }),
            max_exchanges,
            max_bytes,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keeps an exchange, dropping the oldest ones that no longer fit. The
    /// newest one is always kept.
    pub fn record(&self, exchange: Exchange) {
        let mut inner = self.lock();
        inner.bytes += weight(&exchange);
        inner.exchanges.push_back(exchange);
        while inner.exchanges.len() > 1
            && (inner.exchanges.len() > self.max_exchanges || inner.bytes > self.max_bytes)
        {
            if let Some(old) = inner.exchanges.pop_front() {
                inner.bytes -= weight(&old);
            }
        }
    }

    /// The exchange with this id, if it is still kept.
    pub fn get(&self, id: u64) -> Option<Exchange> {
        self.lock()
            .exchanges
            .iter()
            .rev()
            .find(|exchange| exchange.id == id)
            .cloned()
    }

    /// Number of exchanges kept.
    pub fn len(&self) -> usize {
        self.lock().exchanges.len()
    }

    /// Whether no exchange is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
