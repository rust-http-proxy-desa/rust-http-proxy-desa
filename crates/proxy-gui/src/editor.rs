//! Logic of the response editor (FR-007): turns a stored response into
//! editable text and the text back into a response to save.

use proxy_core::headers::is_forbidden;
use proxy_core::store::{BodyEncoding, ResponseData, StoredResponse};

use crate::body_text::RICH_BODY_BYTES;
use crate::state::Detail;

/// Text fields of the editor plus the response they were loaded from.
#[derive(Debug, Default)]
pub struct EditorState {
    pub status: String,
    pub headers: String,
    pub body: String,
    /// The body is not valid UTF-8 and is shown but not editable.
    pub body_is_binary: bool,
    /// The body is a text above `RICH_BODY_BYTES`: it is loaded whole to be
    /// shown, but it is kept as it is.
    pub body_too_large: bool,
    /// Message shown under the editor when the text cannot be saved.
    pub error: Option<String>,
    base: Option<StoredResponse>,
    stamp: Option<(String, Option<String>, Option<String>)>,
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
        self.load(entry);
        self.stamp = Some(stamp);
    }

    fn load(&mut self, entry: &StoredResponse) {
        self.status = entry.response.status.to_string();
        self.headers = format_headers(&entry.response.headers);
        self.body_is_binary = entry.response.body_encoding == BodyEncoding::Base64;
        self.body = if self.body_is_binary {
            String::new()
        } else {
            entry.response.body.clone()
        };
        self.body_too_large = !self.body_is_binary && self.body.len() > RICH_BODY_BYTES;
        self.error = None;
        self.base = Some(entry.clone());
    }

    /// Whether the body can be changed here: it is neither binary nor too big.
    pub fn body_editable(&self) -> bool {
        !self.body_is_binary && !self.body_too_large
    }

    /// Whether a field differs from the response it was loaded from.
    pub fn is_dirty(&self) -> bool {
        let Some(base) = &self.base else {
            return false;
        };
        self.status != base.response.status.to_string()
            || self.headers != format_headers(&base.response.headers)
            || (self.body_editable() && self.body != base.response.body)
    }

    /// Restores the fields from the response they were loaded from.
    pub fn revert(&mut self) {
        if let Some(base) = self.base.clone() {
            self.load(&base);
        }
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
        let response = if !self.body_editable() {
            ResponseData {
                status,
                headers,
                ..base.response.clone()
            }
        } else {
            ResponseData::from_parts(status, headers, self.body.as_bytes())
        };
        Ok(StoredResponse {
            response,
            ..base.clone()
        })
    }
}
