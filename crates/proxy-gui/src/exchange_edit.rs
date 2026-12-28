//! Drafts of the edits made from a traffic entry (pure logic, no egui).
//!
//! A draft holds the text the user is typing and decides which bytes are
//! saved: the original ones when the body was not touched (FR-013), the text
//! of the editor, without compression, when it was (FR-011).

use bytes::Bytes;
use proxy_core::api::Command;
use proxy_core::headers;
use proxy_core::inspector::{BodyNote, BodyView, Exchange, Message};
use proxy_core::resend::{ResendBody, ResendRequest};
use proxy_core::store::{ResponseData, StoredResponse};

use crate::body_text::{size_text, RICH_BODY_BYTES};
use crate::editor::{format_headers, parse_header_lines, parse_headers};
use crate::state::{AppState, DraftEvent, ExchangeView, Navigation};

/// Where the text of a draft came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The response of the traffic entry.
    Exchange,
    /// The edition already saved for that request (FR-008).
    Edition,
}

/// Why a body is shown but cannot be edited here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preserved {
    Binary,
    NotUtf8,
    /// A text above the limit for colours and editing, of this many bytes.
    TooLarge(usize),
}

impl Preserved {
    /// Why the body is not edited, in Spanish, for the user.
    pub fn describe(&self) -> String {
        match self {
            Preserved::Binary => {
                "El cuerpo es binario: se conserva tal cual y no se puede editar aquí.".to_string()
            }
            Preserved::NotUtf8 => {
                "El texto no es UTF-8 válido: se conserva tal cual y no se puede editar aquí."
                    .to_string()
            }
            Preserved::TooLarge(bytes) => format!(
                "El cuerpo ocupa {}: se muestra completo pero no se edita; se conserva tal cual.",
                size_text(*bytes)
            ),
        }
    }
}

/// Whether the body of a draft can be edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyEdit {
    Editable,
    /// The body is kept as it is; status and headers can still be edited.
    Preserved(Preserved),
}

/// Why no edition is offered (FR-012).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    /// The proxy answered without processing the request: no key.
    NoKey,
    /// Only part of the body was kept.
    CutAtCapture { kept: usize, total: usize },
    /// The compression is not supported (the encoding).
    UnsupportedEncoding(String),
    /// The compressed data is damaged or cut (the encoding).
    DecodeFailed(String),
    /// The decompressed body is too big to be kept whole (the encoding).
    DecodedTooLarge(String),
    /// The app got no answer, so there is nothing to start an edit from.
    NoResponse,
}

impl Blocked {
    /// The reason, in Spanish, for the user.
    pub fn describe(&self) -> String {
        match self {
            Blocked::NoKey => "Esta respuesta la dio el proxy sin procesar la petición (por ejemplo, no había destino); no hay una petición a la que asociar una edición.".to_string(),
            Blocked::NoResponse => {
                "La app no recibió ninguna respuesta, así que no hay nada que editar.".to_string()
            }
            Blocked::CutAtCapture { kept, total } => format!(
                "El cuerpo está incompleto (solo se conservan {} de {}); editarlo guardaría datos incompletos.",
                size_text(*kept),
                size_text(*total)
            ),
            Blocked::UnsupportedEncoding(encoding)
            | Blocked::DecodeFailed(encoding)
            | Blocked::DecodedTooLarge(encoding) => format!(
                "El cuerpo viene comprimido con «{encoding}» y no se pudo leer entero; editarlo guardaría datos incompletos."
            ),
        }
    }
}

/// The encodings of a message, for a message about its body.
fn encoding_label(message: &Message) -> String {
    message
        .header("content-encoding")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("?")
        .to_string()
}

/// Whether the body of `message` is incomplete or unreadable, from what the
/// inspector noted when it turned it into text.
fn body_blocked(message: &Message, view: &BodyView) -> Option<Blocked> {
    view.notes.iter().find_map(|note| match note {
        BodyNote::CutAtCapture { kept, total } => Some(Blocked::CutAtCapture {
            kept: *kept,
            total: *total,
        }),
        BodyNote::UnsupportedEncoding(encoding) => {
            Some(Blocked::UnsupportedEncoding(encoding.clone()))
        }
        BodyNote::DecodeFailed(encoding) => Some(Blocked::DecodeFailed(encoding.clone())),
        BodyNote::DecodedTooLarge => Some(Blocked::DecodedTooLarge(encoding_label(message))),
        _ => None,
    })
}

/// Why the response of this entry cannot be edited, if it cannot. It is cheap:
/// the entry is already turned into text.
pub fn response_blocked(view: &ExchangeView) -> Option<Blocked> {
    if view.exchange.key.is_none() {
        return Some(Blocked::NoKey);
    }
    if view.exchange.status.is_none() {
        return Some(Blocked::NoResponse);
    }
    body_blocked(&view.exchange.response, &view.response_body)
}

/// How the body of a message is edited, and the text to show for it.
fn body_edit_of(view: &BodyView) -> (BodyEdit, String) {
    let text = view.text.clone().unwrap_or_default();
    let edit = if view.notes.contains(&BodyNote::Binary) {
        BodyEdit::Preserved(Preserved::Binary)
    } else if view.notes.contains(&BodyNote::NotUtf8) {
        BodyEdit::Preserved(Preserved::NotUtf8)
    } else if text.len() > RICH_BODY_BYTES {
        BodyEdit::Preserved(Preserved::TooLarge(text.len()))
    } else {
        BodyEdit::Editable
    };
    (edit, text)
}

/// `Se omite 1 cabecera…` / `Se omiten 2 cabeceras…`, with `rest` after the count.
fn omitted_text(names: &[String], one: &str, many: &str) -> Option<String> {
    let list = names.join(", ");
    match names.len() {
        0 => None,
        1 => Some(format!("Se omite 1 cabecera {one}: {list}.")),
        n => Some(format!("Se omiten {n} cabeceras {many}: {list}.")),
    }
}

/// The text a draft started with, to know whether it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Initial {
    status: String,
    headers: String,
    body: String,
}

/// The edition of a response, being typed.
#[derive(Debug, Clone)]
pub struct ResponseDraft {
    pub status: String,
    /// One `name: value` line per header.
    pub headers: String,
    pub body: String,
    pub body_edit: BodyEdit,
    /// Names of the headers left out of the text (secret or added by the proxy).
    pub omitted: Vec<String>,
    /// Why the last attempt to save failed.
    pub error: Option<String>,
    pub origin: Origin,
    /// Said when the draft starts from an edition that already exists.
    pub edition_notice: Option<String>,
    /// The user asked to cancel with changes and has not answered yet.
    pub confirm_cancel: bool,
    exchange: Exchange,
    /// The body as it travelled or was stored, compressed if it was.
    original_body: Bytes,
    initial: Initial,
}

const EDITION_NOTICE: &str = "Esta petición ya tiene una edición guardada; partes de ella";

impl ResponseDraft {
    /// Starts a draft for the response of `view`: from `edition` when the
    /// request already has one, from the response of the entry otherwise.
    pub fn from_exchange(
        view: &ExchangeView,
        edition: Option<&StoredResponse>,
    ) -> Result<Self, Blocked> {
        match edition {
            Some(edition) => {
                let bytes = edition
                    .response
                    .body_bytes()
                    .map_err(|_| Blocked::DecodeFailed("base64".to_string()))?;
                let message =
                    Message::from_response(&edition.response.headers, &Bytes::from(bytes));
                let body_view = message.view();
                Self::start(
                    &view.exchange,
                    &message,
                    &body_view,
                    edition.response.status,
                    Origin::Edition,
                )
            }
            None => {
                if view.exchange.key.is_none() {
                    return Err(Blocked::NoKey);
                }
                let Some(status) = view.exchange.status else {
                    return Err(Blocked::NoResponse);
                };
                Self::start(
                    &view.exchange,
                    &view.exchange.response,
                    &view.response_body,
                    status,
                    Origin::Exchange,
                )
            }
        }
    }

    fn start(
        exchange: &Exchange,
        message: &Message,
        body_view: &BodyView,
        status: u16,
        origin: Origin,
    ) -> Result<Self, Blocked> {
        if let Some(blocked) = body_blocked(message, body_view) {
            return Err(blocked);
        }
        let editable = message.editable_headers();
        let (body_edit, body) = body_edit_of(body_view);
        let initial = Initial {
            status: status.to_string(),
            headers: format_headers(&editable.kept),
            body,
        };
        Ok(Self {
            status: initial.status.clone(),
            headers: initial.headers.clone(),
            body: initial.body.clone(),
            body_edit,
            omitted: editable.omitted,
            error: None,
            origin,
            edition_notice: (origin == Origin::Edition).then(|| EDITION_NOTICE.to_string()),
            confirm_cancel: false,
            exchange: exchange.clone(),
            original_body: message.body.clone(),
            initial,
        })
    }

    /// Restarts from `edition` if it arrived after the draft was opened and
    /// the user has not typed anything yet. Returns whether it did.
    pub fn adopt_edition(&mut self, view: &ExchangeView, edition: &StoredResponse) -> bool {
        if self.origin != Origin::Exchange || self.is_dirty() {
            return false;
        }
        match Self::from_exchange(view, Some(edition)) {
            Ok(draft) => {
                *self = draft;
                true
            }
            Err(_) => false,
        }
    }

    /// Whether the user changed anything.
    pub fn is_dirty(&self) -> bool {
        self.status != self.initial.status
            || self.headers != self.initial.headers
            || self.body != self.initial.body
    }

    /// Asks to close the draft. Returns `true` when it can be closed now; with
    /// unsaved changes it asks for confirmation first.
    pub fn request_cancel(&mut self) -> bool {
        if self.is_dirty() {
            self.confirm_cancel = true;
            false
        } else {
            true
        }
    }

    /// A line saying which headers were left out, if any.
    pub fn omitted_notice(&self) -> Option<String> {
        omitted_text(
            &self.omitted,
            "que no se puede editar",
            "que no se pueden editar",
        )
    }

    /// Validates the text and builds the edition to save (FR-009).
    pub fn build(&self) -> Result<StoredResponse, String> {
        let status: u16 = self
            .status
            .trim()
            .parse()
            .ok()
            .filter(|status| (100..=599).contains(status))
            .ok_or("El estado debe ser un número entre 100 y 599")?;
        let parsed = parse_headers(&self.headers)?;
        // `Content-Length` and the like are set again whenever it is served.
        let headers = headers::filter_response_headers(parsed);
        let changed = self.body_edit == BodyEdit::Editable && self.body != self.initial.body;
        let (headers, bytes) = if changed {
            // The text is not compressed, so it must not say it is.
            (
                headers::without_encoding(headers),
                self.body.clone().into_bytes(),
            )
        } else {
            (headers, self.original_body.to_vec())
        };
        self.exchange
            .to_stored(ResponseData::from_parts(status, headers, &bytes))
            .ok_or_else(|| {
                "Esta respuesta no tiene una petición a la que asociar una edición".to_string()
            })
    }
}

/// Why the request of this entry cannot be sent again, if it cannot. An entry
/// without a key can: a resend does not need one.
pub fn request_blocked(view: &ExchangeView) -> Option<Blocked> {
    body_blocked(&view.exchange.request, &view.request_body)
}

/// The text a request draft started with, to know whether it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RequestInitial {
    method: String,
    url: String,
    headers: String,
    body: String,
}

/// The edition of a request that is going to be sent again, being typed.
#[derive(Debug, Clone)]
pub struct RequestDraft {
    pub method: String,
    pub url: String,
    /// One `name: value` line per header.
    pub headers: String,
    pub body: String,
    pub body_edit: BodyEdit,
    /// Names of the headers whose value was hidden because it is a secret.
    pub omitted: Vec<String>,
    /// Why the last attempt to send failed.
    pub error: Option<String>,
    /// The user asked to cancel with changes and has not answered yet.
    pub confirm_cancel: bool,
    /// The body as the app sent it, compressed if it was.
    original_body: Bytes,
    initial: RequestInitial,
}

impl RequestDraft {
    /// Starts a draft from the request of `view`.
    pub fn from_exchange(view: &ExchangeView) -> Result<Self, Blocked> {
        if let Some(blocked) = request_blocked(view) {
            return Err(blocked);
        }
        let exchange = &view.exchange;
        let editable = exchange.request.editable_headers();
        let (body_edit, body) = body_edit_of(&view.request_body);
        let initial = RequestInitial {
            method: exchange.method.clone(),
            url: exchange.url.clone(),
            headers: format_headers(&editable.kept),
            body,
        };
        Ok(Self {
            method: initial.method.clone(),
            url: initial.url.clone(),
            headers: initial.headers.clone(),
            body: initial.body.clone(),
            body_edit,
            omitted: editable.omitted,
            error: None,
            confirm_cancel: false,
            original_body: exchange.request.body.clone(),
            initial,
        })
    }

    /// Whether the user changed anything.
    pub fn is_dirty(&self) -> bool {
        self.method != self.initial.method
            || self.url != self.initial.url
            || self.headers != self.initial.headers
            || self.body != self.initial.body
    }

    /// Asks to close the draft. Returns `true` when it can be closed now; with
    /// unsaved changes it asks for confirmation first.
    pub fn request_cancel(&mut self) -> bool {
        if self.is_dirty() {
            self.confirm_cancel = true;
            false
        } else {
            true
        }
    }

    /// A line saying which headers were left out, if any.
    pub fn omitted_notice(&self) -> Option<String> {
        let list = self.omitted.join(", ");
        match self.omitted.len() {
            0 => None,
            1 => Some(format!(
                "Se omite 1 cabecera con valor oculto por ser secreta: {list}. Si la necesitas, escríbela."
            )),
            n => Some(format!(
                "Se omiten {n} cabeceras con valor oculto por ser secretas: {list}. Si las necesitas, escríbelas."
            )),
        }
    }

    /// The request to send, made from what is typed. Secret headers are
    /// accepted: they are sent and never kept. The body goes as the app sent
    /// it unless the user changed it (FR-022).
    pub fn build(&self, from: u64) -> Result<ResendRequest, String> {
        let headers = parse_header_lines(&self.headers)?;
        let changed = self.body_edit == BodyEdit::Editable && self.body != self.initial.body;
        let body = if changed {
            ResendBody::Edited(self.body.clone())
        } else {
            ResendBody::Original(self.original_body.clone())
        };
        Ok(ResendRequest {
            from,
            method: self.method.trim().to_string(),
            url: self.url.trim().to_string(),
            headers,
            body,
        })
    }
}

/// Finishes a resend: closes the draft of the request and opens its result.
/// If the draft of the response has unsaved changes the warning comes first,
/// and the result opens only if the user chooses to discard them (FR-014).
pub fn finish_resend(state: &mut AppState, drafts: &mut Drafts, id: u64) -> Vec<Command> {
    drafts.request = None;
    state.dirty = drafts.is_dirty();
    state.navigate(Navigation::Inspect(id))
}

/// Every draft of the traffic entry that is open.
#[derive(Debug, Default)]
pub struct Drafts {
    /// The entry the drafts belong to.
    pub exchange: Option<u64>,
    pub response: Option<ResponseDraft>,
    pub request: Option<RequestDraft>,
}

impl Drafts {
    /// Whether any draft has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.response.as_ref().is_some_and(ResponseDraft::is_dirty)
            || self.request.as_ref().is_some_and(RequestDraft::is_dirty)
    }

    /// Drops every draft.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Keeps the drafts only while the entry they belong to is the open one.
    pub fn sync_with(&mut self, open: Option<u64>) {
        if self.exchange != open {
            self.clear();
        }
    }

    /// Applies what happened to the editions and resends that were sent: a
    /// saved edition closes its draft, a refused one is shown in it. `open_key`
    /// is the key of the request of the open entry. Returns the entries that
    /// are the result of a resend that finished: opening them is up to
    /// [`finish_resend`], which needs the state.
    pub fn apply_events(&mut self, events: Vec<DraftEvent>, open_key: Option<&str>) -> Vec<u64> {
        let mut finished = Vec::new();
        for event in events {
            match event {
                DraftEvent::EditSaved { key } => {
                    if open_key == Some(key.as_str()) {
                        self.response = None;
                    }
                }
                DraftEvent::EditRejected { key, reason } => {
                    if open_key == Some(key.as_str()) {
                        if let Some(draft) = self.response.as_mut() {
                            draft.error = Some(format!("Edición rechazada: {reason}"));
                        }
                    }
                }
                DraftEvent::ResendRejected { message } => {
                    if let Some(draft) = self.request.as_mut() {
                        draft.error = Some(message);
                    }
                }
                DraftEvent::ResendDone { id } => finished.push(id),
            }
        }
        finished
    }

    /// Opens the draft of the request of `view`.
    pub fn open_request(&mut self, view: &ExchangeView) -> Result<(), Blocked> {
        let draft = RequestDraft::from_exchange(view)?;
        self.exchange = Some(view.exchange.id);
        self.request = Some(draft);
        Ok(())
    }

    /// Opens the draft of the response of `view`.
    pub fn open_response(
        &mut self,
        view: &ExchangeView,
        edition: Option<&StoredResponse>,
    ) -> Result<(), Blocked> {
        let draft = ResponseDraft::from_exchange(view, edition)?;
        self.exchange = Some(view.exchange.id);
        self.response = Some(draft);
        Ok(())
    }
}
