//! What the traffic list says about the stored copy of a response
//! (specs/004-auto-save-recording, contracts/ui-behavior.md).

use proxy_core::api::{NotStoredReason, SaveOutcome, Source};
use proxy_core::Mode;
use proxy_gui::saved_note::{saved_note, Tone};

/// Every outcome a Record-mode entry can carry, with the origin it comes with.
const RECORD_ROWS: [(SaveOutcome, Source); 6] = [
    (SaveOutcome::Stored, Source::Network),
    (SaveOutcome::AlreadyStored, Source::Cache),
    (SaveOutcome::AlreadyStored, Source::Override),
    (
        SaveOutcome::NotStored(NotStoredReason::TooLarge),
        Source::Network,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::WriteFailed),
        Source::Network,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::NoResponse),
        Source::Error,
    ),
];

#[test]
fn a_response_stored_now_is_good_news() {
    let note = saved_note(Mode::Record, Source::Network, SaveOutcome::Stored).unwrap();
    assert_eq!(note.text, "guardada");
    assert_eq!(note.tone, Tone::Good);
}

#[test]
fn a_response_served_from_what_was_stored_is_neutral() {
    let note = saved_note(Mode::Record, Source::Cache, SaveOutcome::AlreadyStored).unwrap();
    assert_eq!(note.text, "servida de lo guardado");
    assert_eq!(note.tone, Tone::Neutral);
}

#[test]
fn an_edition_says_the_same_but_explains_it_is_the_edition() {
    let cache = saved_note(Mode::Record, Source::Cache, SaveOutcome::AlreadyStored).unwrap();
    let edition = saved_note(Mode::Record, Source::Override, SaveOutcome::AlreadyStored).unwrap();
    assert_eq!(edition.text, "servida de lo guardado");
    assert_eq!(edition.tone, Tone::Neutral);
    assert!(edition.hover.contains("edición"), "{}", edition.hover);
    assert_ne!(edition.hover, cache.hover);
}

#[test]
fn a_response_that_could_not_be_stored_is_a_warning_with_its_reason() {
    let too_large = saved_note(
        Mode::Record,
        Source::Network,
        SaveOutcome::NotStored(NotStoredReason::TooLarge),
    )
    .unwrap();
    assert_eq!(too_large.text, "no guardada: demasiado grande");
    assert_eq!(too_large.tone, Tone::Warning);

    let write_failed = saved_note(
        Mode::Record,
        Source::Network,
        SaveOutcome::NotStored(NotStoredReason::WriteFailed),
    )
    .unwrap();
    assert_eq!(write_failed.text, "no guardada: error al guardar");
    assert_eq!(write_failed.tone, Tone::Warning);

    let no_response = saved_note(
        Mode::Record,
        Source::Error,
        SaveOutcome::NotStored(NotStoredReason::NoResponse),
    )
    .unwrap();
    assert_eq!(no_response.text, "no guardada: sin respuesta del servidor");
    assert_eq!(no_response.tone, Tone::Warning);
}

#[test]
fn nothing_is_said_when_the_entry_did_not_record() {
    for source in [
        Source::Network,
        Source::Cache,
        Source::Override,
        Source::Error,
        Source::Tunnel,
    ] {
        assert_eq!(
            saved_note(Mode::Record, source, SaveOutcome::NotRecording),
            None,
            "{source:?}"
        );
    }
}

#[test]
fn nothing_is_said_outside_record_mode_even_if_the_entry_claims_a_save() {
    for mode in [Mode::ReplayOnly, Mode::CacheFallback, Mode::Passthrough] {
        for (save, source) in RECORD_ROWS
            .into_iter()
            .chain(REFRESH_ROWS.map(|r| (r.0, r.1)))
        {
            assert_eq!(saved_note(mode, source, save), None, "{mode:?} {save:?}");
        }
    }
}

#[test]
fn every_note_has_a_hover_and_no_two_states_share_their_text() {
    let mut texts = Vec::new();
    for (save, source) in RECORD_ROWS {
        let note = saved_note(Mode::Record, source, save).unwrap();
        assert!(!note.hover.is_empty(), "{save:?}");
        if !texts.contains(&note.text) {
            texts.push(note.text);
        }
    }
    // Five distinct states: the colour is never the only thing that tells them
    // apart (the two "already stored" rows share a text on purpose).
    assert_eq!(texts.len(), 5, "{texts:?}");
}

const REFRESH_ROWS: [(SaveOutcome, Source, &str, Tone); 10] = [
    (SaveOutcome::Stored, Source::Network, "guardada", Tone::Good),
    (
        SaveOutcome::Updated,
        Source::Network,
        "actualizada",
        Tone::Good,
    ),
    (
        SaveOutcome::KeptAfterError,
        Source::Network,
        "no actualizada: error del servidor",
        Tone::Warning,
    ),
    (
        SaveOutcome::NotModified,
        Source::Network,
        "sin cambios",
        Tone::Neutral,
    ),
    (
        SaveOutcome::ServedAfterFailure,
        Source::Cache,
        "servida de lo guardado: falló la red",
        Tone::Warning,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::Partial),
        Source::Network,
        "no guardada: respuesta parcial",
        Tone::Warning,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::NotModified),
        Source::Network,
        "no guardada: el servidor no envió los datos",
        Tone::Warning,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::TooLarge),
        Source::Network,
        "no guardada: demasiado grande",
        Tone::Warning,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::WriteFailed),
        Source::Network,
        "no guardada: error al guardar",
        Tone::Warning,
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::NoResponse),
        Source::Error,
        "no guardada: sin respuesta del servidor",
        Tone::Warning,
    ),
];

#[test]
fn the_refresh_mode_says_what_happened_to_the_copy() {
    for (save, source, text, tone) in REFRESH_ROWS {
        let note = saved_note(Mode::Refresh, source, save).expect(text);
        assert_eq!((note.text, note.tone), (text, tone), "{save:?}");
        assert!(!note.hover.is_empty(), "{save:?}");
    }
    assert_eq!(
        saved_note(Mode::Refresh, Source::Network, SaveOutcome::NotRecording),
        None
    );
}

#[test]
fn the_hovers_of_the_refresh_mode_explain_the_state_of_the_copy() {
    let hover = |mode, source, save| saved_note(mode, source, save).unwrap().hover;
    let refresh = |source, save| hover(Mode::Refresh, source, save);
    assert!(refresh(Source::Network, SaveOutcome::KeptAfterError).contains("copia correcta"));
    assert!(refresh(Source::Override, SaveOutcome::ServedAfterFailure).contains("edición"));
    assert!(!refresh(Source::Cache, SaveOutcome::ServedAfterFailure).contains("edición"));
    let not_sent = SaveOutcome::NotStored(NotStoredReason::NotModified);
    assert!(refresh(Source::Network, not_sent).contains("sin red"));
    for reason in [NotStoredReason::TooLarge, NotStoredReason::WriteFailed] {
        let save = SaveOutcome::NotStored(reason);
        assert!(refresh(Source::Network, save).contains("copia anterior"));
        assert!(!hover(Mode::Record, Source::Network, save).contains("copia anterior"));
    }
}

#[test]
fn the_selective_mode_says_what_was_not_marked_and_records_like_record() {
    let note = saved_note(Mode::Selective, Source::Network, SaveOutcome::NotMarked).unwrap();
    assert_eq!(
        (note.text, note.tone),
        ("sin marcar: al servidor", Tone::Neutral)
    );
    for save in [
        SaveOutcome::Stored,
        SaveOutcome::AlreadyStored,
        SaveOutcome::NotStored(NotStoredReason::TooLarge),
    ] {
        assert_eq!(
            saved_note(Mode::Selective, Source::Cache, save),
            saved_note(Mode::Record, Source::Cache, save)
        );
    }
    assert_eq!(
        saved_note(Mode::Selective, Source::Error, SaveOutcome::NotRecording),
        None
    );
}
