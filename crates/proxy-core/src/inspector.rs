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
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::StreamingDecoder;

use crate::api::{SaveOutcome, Source};
use crate::error::Result;
use crate::headers;
use crate::mode::Mode;
use crate::secrets;
use crate::simulation::{Simulated, TargetRef};
use crate::store::{RequestInfo, ResponseData, StoredResponse, SCHEMA_VERSION};

/// Most exchanges kept; the oldest is dropped first.
pub const RETAINED_EXCHANGES: usize = 1000;
/// Most body bytes kept in total; the oldest exchanges are dropped first.
pub const RETAINED_BYTES: usize = 64 * 1024 * 1024;
/// Largest body kept for one message; a longer one is cut.
pub const RETAINED_BODY_BYTES: usize = 8 * 1024 * 1024;
/// Largest size a compressed body may reach once decompressed for display.
pub const DECODED_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Longest text that is indented for reading; a longer one is shown as it is.
/// Indenting runs on the thread that draws, and a stored response can be much
/// bigger than what the inspector keeps.
const PRETTY_INPUT_BYTES: usize = RETAINED_BODY_BYTES;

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
    /// `None` when the app got no answer at all.
    pub status: Option<u16>,
    pub request: Message,
    /// The response as the proxy produced it, before the CORS headers it adds
    /// for local apps.
    pub response: Message,
    /// Hex SHA-256 of the whole request body, before it was cut for the
    /// inspector. It lets an edition be tied to this request.
    pub request_sha256: String,
    /// `false` only when the request came through a target marked "do not
    /// verify the certificate"; `true` otherwise.
    pub verify_tls: bool,
    /// Whether the request was completed by a target.
    pub via_target: bool,
    /// Copy of the `save` of its traffic entry.
    pub save: SaveOutcome,
    /// Copy of the `simulated` of its traffic entry.
    pub simulated: Option<Simulated>,
    /// The target that completed the request, for a resend of it.
    pub target: Option<TargetRef>,
}

/// The headers of a message split for editing: the ones a person can write
/// and the names of those that cannot be part of an edition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditableHeaders {
    /// Headers that can be edited, in their original order.
    pub kept: Vec<(String, String)>,
    /// Names (as they arrived) of the headers left out: the ones whose value
    /// is a secret and the ones the proxy adds itself.
    pub omitted: Vec<String>,
}

impl Exchange {
    /// The edition of this request's response that has `response` in it, ready
    /// to be saved. `None` when the exchange has no key (an answer the proxy
    /// gave without processing the request). `recorded_at` and `edited_at`
    /// stay empty: the core sets `edited_at` when it saves the edition.
    pub fn to_stored(&self, response: ResponseData) -> Option<StoredResponse> {
        Some(StoredResponse {
            schema_version: SCHEMA_VERSION,
            key: self.key.clone()?,
            request: RequestInfo {
                method: self.method.clone(),
                url: self.url.clone(),
                body_sha256: self.request_sha256.clone(),
            },
            response,
            recorded_at: None,
            edited_at: None,
            url_warning: secrets::url_looks_secret(&self.url),
            refresh_failure: None,
        })
    }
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
}

/// A body ready to be read on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BodyView {
    /// The text, indented when it is JSON; `None` when it has none to show.
    pub text: Option<String>,
    /// Size in bytes once decompressed.
    pub size: usize,
    pub notes: Vec<BodyNote>,
    /// `true` when the text is valid JSON treated as such: declared as JSON,
    /// or an object or a list (FR-003).
    pub json: bool,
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

    /// A stored response, whole: unlike what the inspector keeps, it is never
    /// cut, so editing it cannot lose part of its body.
    pub fn from_stored(response: &ResponseData) -> Result<Self> {
        let body = Bytes::from(response.body_bytes()?);
        Ok(Self {
            headers: response
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), redact(name, value.clone())))
                .collect(),
            body_len: body.len(),
            body,
        })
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

    /// The headers a person can edit, and the names of the ones left out:
    /// those with a secret value (their value was never kept) and those the
    /// proxy adds when it serves a response.
    pub fn editable_headers(&self) -> EditableHeaders {
        let mut editable = EditableHeaders::default();
        for (name, value) in &self.headers {
            if headers::is_forbidden(name) || headers::is_internal(name) {
                editable.omitted.push(name.clone());
            } else {
                editable.kept.push((name.clone(), value.clone()));
            }
        }
        editable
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
        // A 204 or a 304 may declare the encoding of a body it does not have.
        if self.body.is_empty() && !self.is_cut() {
            return BodyView {
                text: Some(String::new()),
                size: 0,
                notes,
                json: false,
            };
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
                    json: false,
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
        let mut json = false;
        let text = text.map(|text| {
            if text.len() > PRETTY_INPUT_BYTES || !self.looks_like_json(&text) {
                return text;
            }
            match crate::jsontext::pretty(&text) {
                Some(pretty) => {
                    json = true;
                    pretty
                }
                None => text,
            }
        });
        BodyView {
            text,
            size,
            notes,
            json,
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

/// Decompresses every Zstandard frame of `input`. The decoder reads one frame
/// at a time and does not check the checksum, so both are done here.
fn unzstd(mut input: &[u8]) -> Step {
    let mut bytes = Vec::new();
    let failed = |bytes| Step {
        bytes,
        outcome: Outcome::Failed,
    };
    while !input.is_empty() {
        let mut decoder = match StreamingDecoder::new(&mut input) {
            Ok(decoder) => decoder,
            Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                length,
                ..
            })) => {
                let Some(rest) = input.get(length as usize..) else {
                    return failed(bytes);
                };
                input = rest;
                continue;
            }
            Err(_) => return failed(bytes),
        };
        // One byte more than the limit tells that the limit was passed.
        let room = (DECODED_BODY_BYTES + 1 - bytes.len()) as u64;
        if (&mut decoder).take(room).read_to_end(&mut bytes).is_err() {
            return failed(bytes);
        }
        if bytes.len() > DECODED_BODY_BYTES {
            bytes.truncate(DECODED_BODY_BYTES);
            return Step {
                bytes,
                outcome: Outcome::TooLarge,
            };
        }
        let frame = decoder.into_frame_decoder();
        let expected = frame.get_checksum_from_data();
        if expected.is_some() && expected != frame.get_calculated_checksum() {
            return failed(bytes);
        }
    }
    Step {
        bytes,
        outcome: Outcome::Complete,
    }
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
        "zstd" => Some(unzstd(input)),
        "br" => Some(inflate(brotli_decompressor::Decompressor::new(input, 4096))),
        _ => None,
    }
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

    /// Forgets every exchange.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.exchanges.clear();
        inner.bytes = 0;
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
