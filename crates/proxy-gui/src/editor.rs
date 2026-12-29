//! Logic of the response editor (FR-007): turns a stored response into
//! editable text and the text back into a response to save.

use bytes::Bytes;
use proxy_core::headers::is_forbidden;
use proxy_core::inspector::Message;
use proxy_core::store::{ResponseData, StoredResponse};

use crate::body_edit::{body_edit_of, edited_response, BodyEdit, Preserved};
use crate::state::Detail;

/// Text fields of the editor plus the response they were loaded from.
#[derive(Debug, Default)]
pub struct EditorState {
    pub status: String,
    pub headers: String,
    /// The body as shown: decompressed and, for JSON, indented.
    pub body: String,
    pub body_edit: BodyEdit,
    /// Message shown under the editor when the text cannot be saved.
    pub error: Option<String>,
    base: Option<StoredResponse>,
    stamp: Option<(String, Option<String>, Option<String>)>,
    /// The key whose recording traffic is refreshing under the editor.
    refreshing: Option<String>,
    /// The texts as they were shown, to know whether they changed.
    initial: Initial,
    /// The stored bytes, compressed if they were; `None` if unreadable.
    original_body: Option<Bytes>,
}

#[derive(Debug, Default)]
struct Initial {
    status: String,
    headers: String,
    body: String,
}

/// Formats headers as one `name: value` line each.
pub fn format_headers(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parses `name: value` lines; blank lines are ignored. Headers with session
/// secrets are refused: a stored response must never hold them.
pub fn parse_headers(text: &str) -> Result<Vec<(String, String)>, String> {
    parse_lines(text, true)
}

/// Like [`parse_headers`], but any header is accepted: a request that is sent
/// again may carry credentials, which are sent and never kept.
pub fn parse_header_lines(text: &str) -> Result<Vec<(String, String)>, String> {
    parse_lines(text, false)
}

fn parse_lines(text: &str, refuse_secrets: bool) -> Result<Vec<(String, String)>, String> {
    let mut headers = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(format!("Línea {} sin «:» (usa «nombre: valor»)", index + 1));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(format!(
                "Línea {}: falta el nombre de la cabecera",
                index + 1
            ));
        }
        if refuse_secrets && is_forbidden(name) {
            return Err(format!(
                "La cabecera «{name}» no se puede guardar (contiene secretos de sesión)"
            ));
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }
    Ok(headers)
}

impl EditorState {
    /// The key being edited, if any.
    pub fn key(&self) -> Option<&str> {
        self.base.as_ref().map(|b| b.key.as_str())
    }

    /// Loads the fields from `detail` when it is a different response or a
    /// newer version; otherwise keeps what the user is typing.
    pub fn sync(&mut self, detail: Option<&Detail>) {
        let Some(detail) = detail else {
            *self = Self::default();
            return;
        };
        let shown = detail.edited.as_ref().or(detail.recorded.as_ref());
        let Some(entry) = shown else {
            *self = Self::default();
            return;
        };
        let stamp = (
            detail.key.clone(),
            detail.edited.as_ref().and_then(|e| e.edited_at.clone()),
            detail.recorded.as_ref().and_then(|r| r.recorded_at.clone()),
        );
        if self.stamp.as_ref() == Some(&stamp) {
            return;
        }
        // A recording refreshed by traffic must not wipe what is being typed.
        // The old stamp stays, so it is loaded once the user saves or reverts.
        let only_recorded_changed = self
            .stamp
            .as_ref()
            .is_some_and(|old| old.0 == stamp.0 && old.1 == stamp.1);
        if only_recorded_changed && self.refreshing.as_ref() == Some(&detail.key) && self.is_dirty()
        {
            return;
        }
        self.load(entry);
        self.stamp = Some(stamp);
        self.refreshing = None;
    }

    /// Says that a newer recording of `key` is on its way because of
    /// traffic, not because of something the user did.
    pub fn expect_refresh(&mut self, key: &str) {
        self.refreshing = Some(key.to_string());
    }

    fn load(&mut self, entry: &StoredResponse) {
        let (body_edit, body, original_body) = match Message::from_stored(&entry.response) {
            Ok(message) => {
                let (body_edit, body) = body_edit_of(&message, &message.view());
                (body_edit, body, Some(message.body))
            }
            Err(_) => {
                let why = Preserved::DecodeFailed("base64".to_string());
                (BodyEdit::Preserved(why), String::new(), None)
            }
        };
        self.initial = Initial {
            status: entry.response.status.to_string(),
            headers: format_headers(&entry.response.headers),
            body,
        };
        self.body_edit = body_edit;
        self.original_body = original_body;
        self.base = Some(entry.clone());
        self.revert();
    }

    /// Whether the body can be changed here.
    pub fn body_editable(&self) -> bool {
        self.body_edit == BodyEdit::Editable
    }

    fn body_changed(&self) -> bool {
        self.body_editable() && self.body != self.initial.body
    }

    /// Whether a field differs from what was shown when it was loaded.
    pub fn is_dirty(&self) -> bool {
        self.base.is_some()
            && (self.status != self.initial.status
                || self.headers != self.initial.headers
                || self.body_changed())
    }

    /// Restores the fields as they were shown when they were loaded.
    pub fn revert(&mut self) {
        self.status = self.initial.status.clone();
        self.headers = self.initial.headers.clone();
        self.body = self.initial.body.clone();
        self.error = None;
    }

    /// Builds the response to save from the current text.
    pub fn build(&self) -> Result<StoredResponse, String> {
        let base = self
            .base
            .as_ref()
            .ok_or("No hay ninguna respuesta seleccionada")?;
        let status: u16 = self
            .status
            .trim()
            .parse()
            .map_err(|_| "El estado debe ser un número entre 100 y 599".to_string())?;
        if !(100..=599).contains(&status) {
            return Err("El estado debe ser un número entre 100 y 599".to_string());
        }
        let headers = parse_headers(&self.headers)?;
        let response = match &self.original_body {
            Some(original) => edited_response(
                status,
                headers,
                &parse_header_lines(&self.initial.headers)?,
                &self.body_edit,
                &self.body,
                self.body_changed(),
                original,
            )?,
            None => ResponseData {
                status,
                headers,
                ..base.response.clone()
            },
        };
        Ok(StoredResponse {
            response,
            ..base.clone()
        })
    }
}
