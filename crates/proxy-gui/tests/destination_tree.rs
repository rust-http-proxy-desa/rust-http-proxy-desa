//! The traffic list and the stored responses are drawn as a tree: one fold
//! per destination, and under it the routes asked of that server.

mod common;

use common::ListScreen;
use proxy_core::api::{Command, Event, ResponseSummary, SaveOutcome, Source, TrafficEntry};
use proxy_core::Mode;
use proxy_gui::state::{AppState, Inspected};

fn entry(id: u64, method: &str, url: &str) -> TrafficEntry {
    TrafficEntry {
        id,
        method: method.into(),
        url: url.into(),
        status: Some(200),
        source: Source::Network,
        mode: Mode::Passthrough,
        key: None,
        url_warning: false,
        at: "2026-12-22T10:00:00Z".into(),
        save: SaveOutcome::NotRecording,
        simulated: None,
    }
}

fn summary(key: &str, method: &str, url: &str, status: u16, edited: bool) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: method.into(),
        url: url.into(),
        status,
        has_override: edited,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }
}

/// Whether the screen paints exactly this text on a line of its own.
fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

fn traffic_state() -> AppState {
    let mut state = AppState::new(Mode::Passthrough);
    for traffic in [
        entry(1, "GET", "http://a:9000/session"),
        entry(2, "GET", "http://b:9001/users?page=2"),
        entry(3, "POST", "http://a:9000/message"),
    ] {
        state.apply(Event::Traffic(traffic));
    }
    state
}

fn responses_state() -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::ResponsesListed(vec![
        summary("k1", "GET", "http://a:9000/session", 200, false),
        summary("k2", "GET", "http://b:9001/users?page=2", 200, false),
        summary("k3", "POST", "http://a:9000/message", 201, true),
    ]));
    state
}

#[test]
fn the_traffic_is_grouped_under_each_destination() {
    let screen = ListScreen::traffic(traffic_state());
    let text = screen.text();

    // One header per destination, with how many requests it holds.
    assert!(has_line(&text, "http://a:9000 (2)"), "{text}");
    assert!(has_line(&text, "http://b:9001 (1)"), "{text}");
    // And only the route under it, not the whole address again.
    for route in ["/session", "/message", "/users?page=2"] {
        assert!(has_line(&text, route), "{route} missing:\n{text}");
    }
    assert!(!text.contains("http://a:9000/session"), "{text}");
    // Destinations keep the order in which they first appeared.
    assert!(text.find("http://a:9000").unwrap() < text.find("http://b:9001").unwrap());
}

#[test]
fn a_route_still_opens_the_exchange_when_it_is_clicked() {
    let mut screen = ListScreen::traffic(traffic_state());

    assert!(screen.click("/users?page=2"));
    assert!(
        matches!(screen.commands.as_slice(), [Command::GetExchange(2)]),
        "{:?}",
        screen.commands
    );
    assert_eq!(screen.state.inspected, Inspected::Loading(2));
}

#[test]
fn a_destination_folds_away_with_its_routes() {
    let mut screen = ListScreen::traffic(traffic_state());

    assert!(screen.click("http://a:9000 (2)"));
    let text = screen.text();
    assert!(
        has_line(&text, "http://a:9000 (2)"),
        "the header stays:\n{text}"
    );
    assert!(!has_line(&text, "/session"), "{text}");
    assert!(!has_line(&text, "/message"), "{text}");
    assert!(
        has_line(&text, "/users?page=2"),
        "the other one is untouched:\n{text}"
    );
    assert!(
        screen.commands.is_empty(),
        "folding asks the core for nothing"
    );
}

#[test]
fn the_filter_leaves_only_the_destinations_with_a_match() {
    let mut state = traffic_state();
    state.filter = "users".into();
    let screen = ListScreen::traffic(state);
    let text = screen.text();

    assert!(has_line(&text, "http://b:9001 (1)"), "{text}");
    assert!(!text.contains("http://a:9000"), "{text}");
}

#[test]
fn the_stored_responses_are_grouped_the_same_way() {
    let screen = ListScreen::responses(responses_state());
    let text = screen.text();

    assert!(has_line(&text, "http://a:9000 (2)"), "{text}");
    assert!(has_line(&text, "http://b:9001 (1)"), "{text}");
    // The method is padded, so the routes line up in a column.
    assert!(has_line(&text, "GET    /session 200"), "{text}");
    assert!(has_line(&text, "GET    /users?page=2 200"), "{text}");
    assert!(
        has_line(&text, "POST   /message 201  [editada]"),
        "an edited one keeps its mark:\n{text}"
    );
    assert!(!text.contains("http://a:9000/session"), "{text}");
}

#[test]
fn a_stored_response_still_selects_when_it_is_clicked() {
    let mut screen = ListScreen::responses(responses_state());

    assert!(screen.click("GET    /users?page=2 200"));
    assert_eq!(screen.state.selected.as_deref(), Some("k2"));
}

#[test]
fn the_empty_lists_say_so_and_draw_no_destination() {
    let traffic = ListScreen::traffic(AppState::new(Mode::Passthrough)).text();
    assert!(traffic.contains("Aún no hay peticiones."), "{traffic}");

    let responses = ListScreen::responses(AppState::new(Mode::Record)).text();
    assert!(
        responses.contains("No hay respuestas guardadas en este conjunto."),
        "{responses}"
    );
}

#[test]
fn what_the_proxy_answered_by_itself_goes_under_no_destination() {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::Traffic(entry(1, "GET", "/nowhere")));
    let text = ListScreen::traffic(state).text();

    assert!(has_line(&text, "sin destino (1)"), "{text}");
    assert!(has_line(&text, "/nowhere"), "{text}");
}

#[test]
fn a_traffic_row_has_its_method_route_and_status_apart() {
    let text = ListScreen::traffic(traffic_state()).text();

    // Each one is a text of its own, so each can have its own colour.
    assert!(has_line(&text, "GET"), "{text}");
    assert!(has_line(&text, "POST"), "{text}");
    assert!(has_line(&text, "/session"), "{text}");
    assert!(has_line(&text, "200"), "{text}");
}

#[test]
fn a_traffic_filter_with_no_match_says_so() {
    let mut state = traffic_state();
    state.filter = "zzz".into();
    let text = ListScreen::traffic(state).text();
    assert!(
        text.contains("Ninguna petición coincide con el filtro."),
        "{text}"
    );
    assert!(!text.contains("Aún no hay peticiones."), "{text}");

    let mut empty = AppState::new(Mode::Passthrough);
    empty.filter = "zzz".into();
    let text = ListScreen::traffic(empty).text();
    assert!(text.contains("Aún no hay peticiones."), "{text}");
    assert!(!text.contains("Ninguna petición"), "{text}");
}
