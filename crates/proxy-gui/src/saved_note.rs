//! What the traffic list says about the stored copy of a response, as plain
//! data: it has no window, so it can be tested without a display
//! (specs/004-auto-save-recording, contracts/ui-behavior.md).

use proxy_core::api::{NotStoredReason, SaveOutcome, Source};
use proxy_core::Mode;

/// How a note is meant to look. The colour is only a hint: the text always
/// says the whole thing, so the state is never told by the colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Something that went well: the response was stored.
    Good,
    /// Something to know, not to worry about: the stored copy answered.
    Neutral,
    /// Something that did not happen and might matter.
    Warning,
}

/// A short label for an entry of the traffic list, with its explanation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedNote {
    /// The label, in Spanish, as it is drawn.
    pub text: &'static str,
    pub tone: Tone,
    /// Longer explanation, shown when the pointer rests on the label.
    pub hover: &'static str,
}

/// The note of an entry, if it has one: only the entries of Record mode that
/// recorded something to say. The other modes never claim to have stored.
pub fn saved_note(mode: Mode, source: Source, save: SaveOutcome) -> Option<SavedNote> {
    if mode != Mode::Record {
        return None;
    }
    let note = match save {
        SaveOutcome::NotRecording => return None,
        SaveOutcome::Stored => SavedNote {
            text: "guardada",
            tone: Tone::Good,
            hover: "La respuesta se guardó en Respuestas guardadas.",
        },
        SaveOutcome::AlreadyStored if source == Source::Override => SavedNote {
            text: "servida de lo guardado",
            tone: Tone::Neutral,
            hover: "Se devolvió tu edición: no se contactó con el servidor. \
                    Descártala o bórrala para volver a pedirla.",
        },
        SaveOutcome::AlreadyStored => SavedNote {
            text: "servida de lo guardado",
            tone: Tone::Neutral,
            hover: "Esta petición ya estaba guardada: no se contactó con el servidor. \
                    Para refrescarla, bórrala de Respuestas guardadas.",
        },
        SaveOutcome::NotStored(NotStoredReason::TooLarge) => SavedNote {
            text: "no guardada: demasiado grande",
            tone: Tone::Warning,
            hover: "La respuesta supera el tamaño máximo que se guarda. \
                    La app la recibió, pero sin red no se podrá repetir.",
        },
        SaveOutcome::NotStored(NotStoredReason::WriteFailed) => SavedNote {
            text: "no guardada: error al guardar",
            tone: Tone::Warning,
            hover: "No se pudo escribir en la carpeta de datos (disco lleno, permisos…). \
                    La app recibió la respuesta real.",
        },
        SaveOutcome::NotStored(NotStoredReason::NoResponse) => SavedNote {
            text: "no guardada: sin respuesta del servidor",
            tone: Tone::Warning,
            hover: "El servidor no respondió, así que no hay nada que guardar.",
        },
    };
    Some(note)
}
