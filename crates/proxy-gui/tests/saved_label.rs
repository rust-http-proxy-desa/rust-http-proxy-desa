//! The saved-state label is drawn in the traffic list and in the detail of an
//! entry, and only for Record mode (specs/004-auto-save-recording, FR-007).

mod common;

use proxy_core::api::{Event, NotStoredReason, SaveOutcome, Source, TrafficEntry};
use proxy_core::Mode;
use proxy_gui::state::AppState;

/// What each outcome of Record mode must say, with the origin it comes with.
const ROWS: [(SaveOutcome, Source, &str); 6] = [
    (SaveOutcome::Stored, Source::Network, "guardada"),
    (
        SaveOutcome::AlreadyStored,
        Source::Cache,
        "servida de lo guardado",
    ),
    (
        SaveOutcome::AlreadyStored,
        Source::Override,
        "servida de lo guardado",
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::TooLarge),
        Source::Network,
        "no guardada: demasiado grande",
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::WriteFailed),
        Source::Network,
        "no guardada: error al guardar",
    ),
    (
        SaveOutcome::NotStored(NotStoredReason::NoResponse),
        Source::Error,
        "no guardada: sin respuesta del servidor",
    ),
];

/// Every text a label of this feature can show.
const ALL_TEXTS: [&str; 5] = [
    "guardada",
    "servida de lo guardado",
    "no guardada: demasiado grande",
    "no guardada: error al guardar",
    "no guardada: sin respuesta del servidor",
];

fn entry(mode: Mode, source: Source, save: SaveOutcome) -> TrafficEntry {
    TrafficEntry {
        id: 7,
        method: "GET".into(),
        url: "http://h/items".into(),
        status: Some(200),
        source,
        mode,
        key: None,
        url_warning: false,
        at: "2026-12-22T10:00:00Z".into(),
        save,
        simulated: None,
    }
}

/// The text of the traffic row of an entry.
fn row_text(mode: Mode, source: Source, save: SaveOutcome) -> String {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Traffic(entry(mode, source, save)));
    common::traffic_text(&mut state)
}

/// The text of the detail panel of an entry.
fn detail_text(mode: Mode, source: Source, save: SaveOutcome) -> String {
    let mut exchange = common::exchange_of(Some(common::KEY), &[], b"{}");
    exchange.mode = mode;
    exchange.source = source;
    exchange.save = save;
    common::Screen::new(exchange).text()
}

/// Whether some text of the screen is exactly `label` (a label is painted on
/// its own, so a longer text that merely contains it does not count).
fn shows(text: &str, label: &str) -> bool {
    text.lines().any(|line| line.trim() == label)
}

#[test]
fn the_traffic_row_says_what_happened_to_the_stored_copy() {
    for (save, source, label) in ROWS {
        let text = row_text(Mode::Record, source, save);
        assert!(
            shows(&text, label),
            "{save:?} should show {label:?}:\n{text}"
        );
    }
}

#[test]
fn the_detail_of_an_entry_says_it_too() {
    for (save, source, label) in ROWS {
        let text = detail_text(Mode::Record, source, save);
        assert!(
            shows(&text, label),
            "{save:?} should show {label:?}:\n{text}"
        );
    }
}

#[test]
fn no_label_is_drawn_outside_record_mode() {
    for mode in [Mode::ReplayOnly, Mode::CacheFallback, Mode::Passthrough] {
        for (save, source, _) in ROWS {
            let row = row_text(mode, source, save);
            let detail = detail_text(mode, source, save);
            for label in ALL_TEXTS {
                assert!(!shows(&row, label), "{mode:?} row shows {label:?}:\n{row}");
                assert!(
                    !shows(&detail, label),
                    "{mode:?} detail shows {label:?}:\n{detail}"
                );
            }
        }
    }
}

#[test]
fn no_label_is_drawn_for_an_entry_that_did_not_record() {
    for source in [Source::Network, Source::Cache, Source::Error] {
        let row = row_text(Mode::Record, source, SaveOutcome::NotRecording);
        let detail = detail_text(Mode::Record, source, SaveOutcome::NotRecording);
        for label in ALL_TEXTS {
            assert!(!shows(&row, label), "row shows {label:?}:\n{row}");
            assert!(!shows(&detail, label), "detail shows {label:?}:\n{detail}");
        }
    }
}

#[test]
fn the_row_and_the_detail_say_what_the_refresh_mode_did() {
    for (save, source, label) in [
        (SaveOutcome::Updated, Source::Network, "actualizada"),
        (
            SaveOutcome::KeptAfterError,
            Source::Network,
            "no actualizada: error del servidor",
        ),
        (SaveOutcome::NotModified, Source::Network, "sin cambios"),
        (
            SaveOutcome::ServedAfterFailure,
            Source::Cache,
            "servida de lo guardado: falló la red",
        ),
        (
            SaveOutcome::NotStored(NotStoredReason::Partial),
            Source::Network,
            "no guardada: respuesta parcial",
        ),
        (
            SaveOutcome::NotStored(NotStoredReason::NotModified),
            Source::Network,
            "no guardada: el servidor no envió los datos",
        ),
    ] {
        let row = row_text(Mode::Refresh, source, save);
        assert!(shows(&row, label), "{save:?}:\n{row}");
        let detail = detail_text(Mode::Refresh, source, save);
        assert!(shows(&detail, label), "{save:?}:\n{detail}");
    }
}

#[test]
fn the_row_and_the_detail_say_that_an_endpoint_was_not_marked() {
    let (mode, save) = (Mode::Selective, SaveOutcome::NotMarked);
    assert!(row_text(mode, Source::Network, save).contains("sin marcar: al servidor"));
    assert!(detail_text(mode, Source::Network, save).contains("sin marcar: al servidor"));
}
