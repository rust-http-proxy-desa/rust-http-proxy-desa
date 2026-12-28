//! What the two response editors share: which text is shown for a body and
//! whether it can be changed. Pure logic, no egui.

use proxy_core::headers;
use proxy_core::inspector::{BodyNote, BodyView, Message};
use proxy_core::jsontext;
use proxy_core::store::ResponseData;

use crate::body_text::{size_text, RICH_BODY_BYTES};

/// Why a body cannot be edited here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preserved {
    /// A compression that cannot be read (the encoding).
    UnsupportedEncoding(String),
    /// The compressed data is damaged or cut (the encoding).
    DecodeFailed(String),
    /// The decompressed body is too big to be kept whole (the encoding).
    DecodedTooLarge(String),
    Binary,
    NotUtf8,
    /// A text above the limit for colours and editing, of this many bytes.
    TooLarge(usize),
}

impl Preserved {
    /// Why the body is not edited, in Spanish, for the user.
    pub fn describe(&self) -> String {
        match self {
            Preserved::UnsupportedEncoding(encoding) => format!(
                "El cuerpo viene comprimido con «{encoding}», que no se sabe leer: se conserva tal cual y no se puede editar aquí."
            ),
            Preserved::DecodeFailed(encoding) => format!(
                "El cuerpo dice venir comprimido con «{encoding}», pero no se pudo leer entero: se conserva tal cual y no se puede editar aquí."
            ),
            Preserved::DecodedTooLarge(encoding) => format!(
                "El cuerpo, comprimido con «{encoding}», ocupa demasiado al descomprimirlo: se conserva tal cual y no se puede editar aquí."
            ),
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum BodyEdit {
    #[default]
    Editable,
    /// The body is kept as it is; status and headers can still be edited.
    Preserved(Preserved),
}

/// The encodings of a message, for a message about its body.
pub(crate) fn encoding_label(message: &Message) -> String {
    message
        .header("content-encoding")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("?")
        .to_string()
}

/// How the body of `message` is edited, and the text to show for it. A body
/// that could not be decompressed shows nothing, never a part of it.
pub fn body_edit_of(message: &Message, view: &BodyView) -> (BodyEdit, String) {
    let unreadable = view.notes.iter().find_map(|note| match note {
        BodyNote::UnsupportedEncoding(encoding) => {
            Some(Preserved::UnsupportedEncoding(encoding.clone()))
        }
        BodyNote::DecodeFailed(encoding) => Some(Preserved::DecodeFailed(encoding.clone())),
        BodyNote::DecodedTooLarge => Some(Preserved::DecodedTooLarge(encoding_label(message))),
        _ => None,
    });
    if let Some(why) = unreadable {
        return (BodyEdit::Preserved(why), String::new());
    }

    let mut text = view.text.clone().unwrap_or_default();
    // The indentation is only for reading: a JSON that fits without it must
    // not stop being editable because of it.
    if view.json && text.len() > RICH_BODY_BYTES {
        if let Some(compact) = jsontext::compact(&text).filter(|c| c.len() <= RICH_BODY_BYTES) {
            text = compact;
        }
    }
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

/// The compressions the headers declare, in order, written one way only.
fn encodings(headers: &[(String, String)]) -> Vec<String> {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-encoding"))
        .flat_map(|(_, value)| value.split(','))
        .map(|token| token.trim().to_ascii_lowercase())
        .filter(|token| !token.is_empty() && token != "identity")
        .collect()
}

/// The response to store. An untouched body keeps its bytes, so it must keep
/// its declared compression too; a changed one is the text of the editor,
/// which is not compressed.
pub fn edited_response(
    status: u16,
    headers: Vec<(String, String)>,
    initial_headers: &[(String, String)],
    body_edit: &BodyEdit,
    text: &str,
    changed: bool,
    original: &[u8],
) -> Result<ResponseData, String> {
    if changed {
        let headers = headers::without_encoding(headers);
        return Ok(ResponseData::from_parts(status, headers, text.as_bytes()));
    }
    if encodings(&headers) != encodings(initial_headers) {
        let or_modify = if *body_edit == BodyEdit::Editable {
            " o modifica el cuerpo"
        } else {
            ""
        };
        return Err(format!(
            "La cabecera «content-encoding» indica cómo está comprimido el cuerpo guardado: déjala como estaba{or_modify}."
        ));
    }
    Ok(ResponseData::from_parts(status, headers, original))
}
