//! Emptying the cache from the window: the counts, the messages and what stays
//! open (spec 007).

mod common;

use common::{exchange_of, ListScreen, KEY};
use eframe::egui;
use proxy_core::api::{Command, Event, ResponseSummary};
use proxy_core::store::ClearReport;
use proxy_core::Mode;
use proxy_gui::state::{AppState, Inspected, Panel, Severity, StoreCount};

fn summary(key: &str) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: "GET".into(),
        url: "http://h/items".into(),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }
}

fn counted(set: &str, total: usize, edited: usize, unreadable: usize) -> Event {
    Event::StoreCounted {
        set: set.into(),
        total,
        edited,
        unreadable,
    }
}

fn state() -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::SetsListed {
        sets: vec!["default".into(), "other".into()],
        active: "default".into(),
    });
    state.apply(Event::ResponsesListed(vec![summary(KEY)]));
    state.apply(counted("default", 3, 1, 1));
    state
}

fn cleared(removed: usize, remaining: usize, reason: Option<&str>) -> Event {
    Event::ResponsesCleared {
        set: "default".into(),
        report: ClearReport {
            removed,
            remaining,
            reason: reason.map(str::to_string),
        },
    }
}

#[test]
fn the_counts_follow_the_active_set() {
    let mut state = state();
    let expected = StoreCount {
        total: 3,
        edited: 1,
        unreadable: 1,
    };
    assert_eq!(state.stored, expected);
    state.apply(counted("other", 9, 9, 9));
    assert_eq!(state.stored, expected);
    state.apply(Event::SetsListed {
        sets: vec!["default".into(), "other".into()],
        active: "other".into(),
    });
    assert_eq!(state.stored, StoreCount::default());
}

#[test]
fn the_result_is_told() {
    let mut state = state();
    state.apply(cleared(3, 0, None));
    let message = state.messages.last().unwrap();
    assert_eq!(message.severity, Severity::Info);
    assert_eq!(
        message.text,
        "Se eliminaron 3 respuestas del conjunto «default»"
    );
    state.apply(cleared(2, 1, Some("denied")));
    let message = state.messages.last().unwrap();
    assert_eq!(message.severity, Severity::Error);
    assert_eq!(message.text, "Se eliminaron 2; quedaron 1: denied");
}

#[test]
fn the_open_response_closes_and_the_panel_and_filter_stay() {
    let mut state = state();
    state.panel = Panel::Responses;
    state.responses_filter = "items".into();
    state.select(KEY);
    let follow_up = state.apply(cleared(3, 0, None));
    assert!(follow_up.is_empty());
    assert_eq!(state.selected, None);
    assert_eq!(state.panel, Panel::Responses);
    assert_eq!(state.responses_filter, "items");
}

#[test]
fn a_traffic_entry_stays_open_without_its_stored_detail() {
    let mut state = state();
    state.inspect(7);
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(exchange_of(Some(KEY), &[], b""))),
    });
    state.apply(Event::ResponseDetail {
        key: KEY.into(),
        recorded: None,
        edited: None,
    });
    assert!(state.inspected_detail.is_some());
    state.apply(cleared(3, 0, None));
    assert!(matches!(state.inspected, Inspected::Ready(_)));
    assert_eq!(state.inspected_detail, None);
}

#[test]
fn a_partial_clear_asks_for_the_open_detail_again() {
    let mut state = state();
    state.select(KEY);
    let follow_up = state.apply(cleared(2, 1, Some("denied")));
    assert!(matches!(follow_up.as_slice(), [Command::GetResponse(k)] if k == KEY));

    let mut state = self::state();
    state.inspect(7);
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(exchange_of(Some(KEY), &[], b""))),
    });
    let follow_up = state.apply(cleared(2, 1, Some("denied")));
    assert!(matches!(follow_up.as_slice(), [Command::GetResponse(k)] if k == KEY));
}

#[test]
fn opening_the_dialog_sends_nothing_and_confirming_names_the_set_shown() {
    let mut state = state();
    state.open_clear_dialog();
    assert_eq!(state.clear_dialog.as_deref(), Some("default"));
    state.cancel_clear();
    assert!(state.confirm_clear().is_none());
    state.open_clear_dialog();
    assert!(
        matches!(state.confirm_clear(), Some(Command::ClearResponses { set }) if set == "default")
    );
    assert_eq!(state.clear_dialog, None);
}

const OPEN: &str = "Vaciar caché…";
const TITLE: &str = "Vaciar la caché";
const WHY_DISABLED: &str = "No hay respuestas guardadas en este conjunto";
const EDITED: &str = "tiene una edición hecha a mano";
const DAMAGED: &str = "está dañada y no aparece en la lista";
const FILTERED: &str = "no solo las que muestra el filtro";
const UNSAVED: &str = "Los cambios sin guardar de la respuesta abierta se perderán.";

fn dialog(mut state: AppState) -> ListScreen {
    state.open_clear_dialog();
    ListScreen::clear_dialog(state)
}

fn with_counts(total: usize, edited: usize, unreadable: usize) -> AppState {
    let mut state = state();
    state.apply(counted("default", total, edited, unreadable));
    state
}

#[test]
fn the_dialog_says_what_is_lost() {
    let text = dialog(with_counts(3, 0, 0)).text();
    assert!(
        text.contains("Se eliminarán las 3 respuestas guardadas del conjunto «default»."),
        "{text}"
    );
    assert!(text.contains("No se puede deshacer."), "{text}");
    for absent in ["edición", "dañada", FILTERED, UNSAVED] {
        assert!(!text.contains(absent), "{absent}:\n{text}");
    }

    let text = dialog(with_counts(3, 1, 1)).text();
    assert!(text.contains(EDITED) && text.contains(DAMAGED), "{text}");
    let text = dialog(with_counts(5, 2, 3)).text();
    assert!(text.contains("2 tienen una edición hecha a mano, que también se perderá."));
    assert!(text.contains("3 están dañadas y no aparecen en la lista."));

    let mut state = with_counts(3, 0, 0);
    state.responses_filter = "items".into();
    let text = dialog(state).text();
    assert!(text.contains("Se eliminan todas, no solo las que muestra el filtro."));
}

#[test]
fn unsaved_changes_are_only_those_of_a_stored_response() {
    let mut state = with_counts(3, 0, 0);
    state.select(KEY);
    state.dirty = true;
    assert!(dialog(state).text().contains(UNSAVED));

    let mut state = with_counts(3, 0, 0);
    state.inspect(7);
    state.dirty = true;
    assert!(!dialog(state).text().contains(UNSAVED));
}

#[test]
fn only_the_main_button_empties_and_without_a_second_window() {
    let mut screen = dialog(state());
    assert!(screen.click_exact("Cancelar"));
    assert!(screen.commands.is_empty());
    assert!(!screen.text().contains(TITLE));

    let mut screen = dialog(state());
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    screen.frame(vec![key(true)]);
    screen.frame(vec![key(false)]);
    screen.frames(10);
    assert!(screen.commands.is_empty());
    assert_eq!(screen.state.clear_dialog, None);

    let mut screen = dialog(state());
    screen.click_at(egui::pos2(3.0, 3.0));
    assert!(screen.commands.is_empty());
    assert_eq!(screen.state.clear_dialog, None);

    let mut state = state();
    state.select(KEY);
    state.dirty = true;
    let mut screen = dialog(state);
    assert!(screen.click_exact("Vaciar"));
    assert!(matches!(
        screen.commands.as_slice(),
        [Command::ClearResponses { set }] if set == "default"
    ));
    assert_eq!(screen.state.pending, None);
    assert!(!screen.text().contains(TITLE));
}

#[test]
fn the_numbers_change_while_the_window_is_open() {
    let mut screen = dialog(state());
    screen.state.apply(counted("default", 8, 0, 0));
    screen.frames(2);
    assert!(screen.text().contains("las 8 respuestas"));
}

#[test]
fn the_button_is_there_and_opens_the_window_in_every_mode() {
    for mode in Mode::ALL {
        let mut state = state();
        state.mode = mode;
        let mut screen = ListScreen::responses(state);
        assert!(screen.click(OPEN), "{mode:?}:\n{}", screen.text());
        assert_eq!(screen.state.clear_dialog.as_deref(), Some("default"));
        assert!(screen.commands.is_empty());
    }
}

#[test]
fn with_nothing_to_remove_the_button_is_off_and_says_why() {
    let mut screen = ListScreen::responses(with_counts(0, 0, 0));
    assert!(screen.click(OPEN));
    assert_eq!(screen.state.clear_dialog, None);
    let pos = screen.position_of(OPEN).unwrap();
    screen.frame(vec![egui::Event::PointerMoved(pos)]);
    screen.frames(90);
    assert!(screen.text().contains(WHY_DISABLED), "{}", screen.text());

    // Only damaged files still count as something to remove.
    let mut screen = ListScreen::responses(with_counts(1, 0, 1));
    assert!(screen.click(OPEN));
    assert!(screen.state.clear_dialog.is_some());
}
