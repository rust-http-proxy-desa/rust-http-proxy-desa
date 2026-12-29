//! Marking endpoints from the lists (specs/011-selective-cache-mode,
//! contracts/ui-behavior.md).

mod common;

use common::ListScreen;
use proxy_core::api::{Command, Event, ResponseSummary, SaveOutcome, Source, TrafficEntry};
use proxy_core::endpoints::Endpoint;
use proxy_core::Mode;
use proxy_gui::state::{AppState, Panel};

const BANNER: &str = "No hay end-points marcados: todo va al servidor.";
const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn entry(id: u64, url: &str) -> TrafficEntry {
    TrafficEntry {
        id,
        method: "GET".into(),
        url: url.into(),
        status: Some(200),
        source: Source::Network,
        mode: Mode::Passthrough,
        key: None,
        url_warning: false,
        at: "2026-12-29T10:00:00Z".into(),
        save: SaveOutcome::NotRecording,
        simulated: None,
    }
}

fn state(mode: Mode, urls: &[&str]) -> AppState {
    let mut state = AppState::new(mode);
    for (id, url) in urls.iter().enumerate() {
        state.apply(Event::Traffic(entry(id as u64 + 1, url)));
    }
    state
}

fn marks(state: &mut AppState, urls: &[&str]) {
    state.apply(Event::EndpointsListed {
        set: state.active_set.clone(),
        endpoints: urls
            .iter()
            .map(|url| Endpoint::of("GET", url).unwrap())
            .collect(),
    });
}

/// The only command, which must change a mark.
fn mark_command(commands: &[Command]) -> (String, bool) {
    match commands {
        [Command::SetEndpoint { endpoint, marked }] => {
            (format!("{}{}", endpoint.origin, endpoint.path), *marked)
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_traffic_row_marks_its_endpoint_without_opening_the_entry() {
    let mut screen = ListScreen::traffic(state(Mode::Selective, &["http://a.test/users?page=1"]));
    assert!(screen.click("marcar"));
    assert_eq!(
        mark_command(&screen.commands),
        ("http://a.test/users".to_string(), true)
    );
    assert_eq!(screen.state.inspected_id(), None);
}

#[test]
fn every_row_of_a_marked_endpoint_says_so_and_unmarks_it() {
    let urls = ["http://a.test/users?page=1", "http://a.test/users?page=2"];
    let mut state = state(Mode::Record, &urls);
    marks(&mut state, &["http://a.test/users"]);
    let mut screen = ListScreen::traffic(state);
    assert_eq!(screen.text().matches("marcado").count(), 2);
    assert!(screen.click("marcado"));
    assert_eq!(
        mark_command(&screen.commands),
        ("http://a.test/users".to_string(), false)
    );
}

#[test]
fn a_stored_response_can_be_marked_without_selecting_it() {
    let mut state = AppState::new(Mode::ReplayOnly);
    state.apply(Event::ResponsesListed(vec![ResponseSummary {
        key: KEY.into(),
        method: "GET".into(),
        url: "http://a.test/a/very/long/route/that/does/not/fit/in/a/narrow/column/at/all".into(),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }]));
    let mut screen = ListScreen::responses(state);
    let button = screen
        .visible_position_of("marcar")
        .expect("button in view");
    assert!(button.x < 400.0, "{button:?}");
    assert!(screen.click("marcar"));
    assert!(mark_command(&screen.commands).1);
    assert_eq!(screen.state.selected, None);
}

#[test]
fn a_row_without_a_web_address_has_no_button() {
    let screen = ListScreen::traffic(state(Mode::Record, &["host.test:443"]));
    assert!(!screen.text().contains("marcar"));
}

#[test]
fn the_left_column_says_that_nothing_is_marked_only_in_the_selective_mode() {
    let screen = ListScreen::left_column(state(Mode::Selective, &[]));
    assert!(screen.text().contains(BANNER), "{}", screen.text());

    let screen = ListScreen::left_column(state(Mode::Record, &[]));
    assert!(!screen.text().contains(BANNER));

    let mut state = state(Mode::Selective, &[]);
    marks(&mut state, &["http://a.test/x"]);
    let screen = ListScreen::left_column(state);
    assert!(!screen.text().contains(BANNER));
}

#[test]
fn the_marks_are_asked_again_for_another_set_and_old_answers_are_dropped() {
    let mut state = AppState::new(Mode::Selective);
    assert_eq!(state.panel, Panel::Traffic);
    marks(&mut state, &["http://a.test/x"]);
    let previous = state.active_set.clone();

    let commands = state.apply(Event::SetsListed {
        sets: vec!["other".into()],
        active: "other".into(),
    });
    assert!(commands.iter().any(|c| matches!(c, Command::ListEndpoints)));
    assert!(state.endpoints.is_empty());

    state.apply(Event::EndpointsListed {
        set: previous,
        endpoints: vec![Endpoint::of("GET", "http://a.test/x").unwrap()],
    });
    assert!(state.endpoints.is_empty());
}
