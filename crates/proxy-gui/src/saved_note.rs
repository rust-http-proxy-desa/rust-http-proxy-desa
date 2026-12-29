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

/// The note of an entry, if it has one: only the entries of the modes that
/// record (the selective one does, for what is marked) have something to say. The other modes never claim to have stored.
pub fn saved_note(mode: Mode, source: Source, save: SaveOutcome) -> Option<SavedNote> {
    if !matches!(mode, Mode::Record | Mode::Refresh | Mode::Selective) {
        return None;
    }
    let refresh = mode == Mode::Refresh;
    let note = |text, tone, hover| SavedNote { text, tone, hover };
    Some(match save {
        SaveOutcome::NotRecording => return None,
        SaveOutcome::NotMarked => note(
            "sin marcar: al servidor",
            Tone::Neutral,
            "Este end-point no está marcado: se pidió al servidor y no se guardó nada.",
        ),
        SaveOutcome::Stored => note(
            "guardada",
            Tone::Good,
            "La respuesta se guardó en Respuestas guardadas.",
        ),
        SaveOutcome::Updated => note(
            "actualizada",
            Tone::Good,
            "La respuesta nueva sustituyó a la guardada.",
        ),
        SaveOutcome::KeptAfterError => note(
            "no actualizada: error del servidor",
            Tone::Warning,
            "La app recibió el error. Se conserva la copia correcta anterior, marcada en \
             Respuestas guardadas.",
        ),
        SaveOutcome::NotModified => note(
            "sin cambios",
            Tone::Neutral,
            "El servidor contestó que no hay cambios: la copia guardada sigue valiendo.",
        ),
        SaveOutcome::ServedAfterFailure if source == Source::Override => note(
            "servida de lo guardado: falló la red",
            Tone::Warning,
            "No se pudo llegar al servidor y se devolvió tu edición.",
        ),
        SaveOutcome::ServedAfterFailure => note(
            "servida de lo guardado: falló la red",
            Tone::Warning,
            "No se pudo llegar al servidor y se devolvió la última respuesta guardada.",
        ),
        SaveOutcome::AlreadyStored if source == Source::Override => note(
            "servida de lo guardado",
            Tone::Neutral,
            "Se devolvió tu edición: no se contactó con el servidor. \
             Descártala o bórrala para volver a pedirla.",
        ),
        SaveOutcome::AlreadyStored => note(
            "servida de lo guardado",
            Tone::Neutral,
            "Esta petición ya estaba guardada: no se contactó con el servidor. \
             Para refrescarla, bórrala de Respuestas guardadas.",
        ),
        SaveOutcome::NotStored(NotStoredReason::Partial) => note(
            "no guardada: respuesta parcial",
            Tone::Warning,
            "El servidor envió solo un trozo de la respuesta, que no se guarda.",
        ),
        SaveOutcome::NotStored(NotStoredReason::NotModified) => note(
            "no guardada: el servidor no envió los datos",
            Tone::Warning,
            "La app ya tenía los datos y el proxy no los ha recibido: sin red no podrá darlos.",
        ),
        SaveOutcome::NotStored(NotStoredReason::TooLarge) => note(
            "no guardada: demasiado grande",
            Tone::Warning,
            if refresh {
                "La respuesta supera el tamaño máximo que se guarda. Si había una copia \
                 anterior, se conserva."
            } else {
                "La respuesta supera el tamaño máximo que se guarda. \
                 La app la recibió, pero sin red no se podrá repetir."
            },
        ),
        SaveOutcome::NotStored(NotStoredReason::WriteFailed) => note(
            "no guardada: error al guardar",
            Tone::Warning,
            if refresh {
                "No se pudo escribir en la carpeta de datos (disco lleno, permisos…). \
                 Si había una copia anterior, se conserva."
            } else {
                "No se pudo escribir en la carpeta de datos (disco lleno, permisos…). \
                 La app recibió la respuesta real."
            },
        ),
        SaveOutcome::NotStored(NotStoredReason::NoResponse) => note(
            "no guardada: sin respuesta del servidor",
            Tone::Warning,
            "El servidor no respondió, así que no hay nada que guardar.",
        ),
    })
}
