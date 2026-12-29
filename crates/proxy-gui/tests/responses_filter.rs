//! The filter of the stored responses: the same rule as the traffic one, with
//! its own text.

mod common;

use std::time::{Duration, Instant};

use common::ListScreen;
use eframe::egui;
use proxy_core::api::{Event, ResponseSummary};
use proxy_core::Mode;
use proxy_gui::state::AppState;

const HINT: &str = "Filtrar por método, dirección o estado…";
const HIDDEN: &str = "La respuesta abierta está oculta por el filtro.";
const NO_MATCH: &str = "Ninguna respuesta coincide con el filtro.";
const EMPTY: &str = "No hay respuestas guardadas en este conjunto.";

fn summary(key: &str, method: &str, url: &str, status: u16) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: method.into(),
        url: url.into(),
        status,
        has_override: false,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }
}

fn all() -> Vec<ResponseSummary> {
    let mut edited = summary("k3", "POST", "http://a:9000/message", 201);
    edited.has_override = true;
    let mut secret = summary("k2", "GET", "http://b:9001/users?page=2", 200);
    secret.url_warning = true;
    vec![
        summary("k1", "GET", "http://a:9000/session", 200),
        secret,
        edited,
        summary("k4", "DELETE", "http://b:9001/users/7", 404),
        summary("k5", "GET", "http://c:9002/Health", 500),
    ]
}

fn state() -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::ResponsesListed(all()));
    state
}

fn filtered(filter: &str) -> AppState {
    let mut state = state();
    state.responses_filter = filter.into();
    state
}

fn keys(state: &AppState) -> Vec<&str> {
    state
        .visible_responses()
        .iter()
        .map(|r| r.key.as_str())
        .collect()
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

#[test]
fn method_address_and_status_are_searched() {
    for (filter, wanted) in [
        ("", &["k1", "k2", "k3", "k4", "k5"][..]),
        ("users", &["k2", "k4"]),
        ("USERS", &["k2", "k4"]),
        ("post", &["k3"]),
        ("404", &["k4"]),
        ("health", &["k5"]),
        ("  users  ", &["k2", "k4"]),
        ("   ", &["k1", "k2", "k3", "k4", "k5"]),
        ("zzz", &[]),
        ("b:9001/users", &["k2", "k4"]),
    ] {
        assert_eq!(keys(&filtered(filter)), wanted, "filter {filter:?}");
    }
}

#[test]
fn each_list_has_its_own_filter() {
    let mut state = state();
    state.filter = "zzz".into();
    assert_eq!(keys(&state).len(), 5);
    state.filter.clear();
    state.responses_filter = "zzz".into();
    assert_eq!(state.visible_traffic().len(), state.traffic.len());
}

#[test]
fn the_filter_survives_new_lists_sets_and_modes() {
    let mut state = filtered("users");
    let mut longer = all();
    longer.push(summary("k6", "GET", "http://b:9001/users/8", 200));
    state.apply(Event::ResponsesListed(longer));
    assert_eq!(state.responses_filter, "users");
    assert_eq!(keys(&state), ["k2", "k4", "k6"]);

    state.apply(Event::SetsListed {
        sets: vec!["otro".into()],
        active: "otro".into(),
    });
    assert_eq!(state.responses_filter, "users");
    state.apply(Event::ModeChanged(Mode::ReplayOnly));
    assert_eq!(state.responses_filter, "users");
}

#[test]
fn it_knows_when_the_open_response_is_hidden() {
    let mut state = filtered("users");
    assert!(!state.selected_hidden_by_filter());
    state.selected = Some("k2".into());
    assert!(!state.selected_hidden_by_filter());
    state.selected = Some("k1".into());
    assert!(state.selected_hidden_by_filter());
    state.responses_filter.clear();
    assert!(!state.selected_hidden_by_filter());
    state.responses_filter = "users".into();
    state.selected = Some("gone".into());
    assert!(!state.selected_hidden_by_filter());
}

#[test]
fn clearing_the_filter_asks_to_reveal_the_open_response() {
    let mut state = filtered("users");
    state.select("k1");
    let detail = state.detail.clone();
    state.clear_responses_filter();
    assert_eq!(state.responses_filter, "");
    assert_eq!(state.reveal.as_deref(), Some("k1"));
    assert_eq!(state.selected.as_deref(), Some("k1"));
    assert_eq!(state.detail, detail);
}

#[test]
fn filtering_many_responses_is_immediate() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::ResponsesListed(
        (0..500)
            .map(|i| {
                let url = format!("http://h{}:9000/r/{i}", i % 10);
                summary(&format!("k{i}"), "GET", &url, 200)
            })
            .collect(),
    ));
    state.responses_filter = "r/4".into();
    // 4, 40 to 49 and 400 to 499.
    assert_eq!(state.visible_responses().len(), 111);

    let start = Instant::now();
    for _ in 0..200 {
        assert_eq!(state.visible_responses().len(), 111);
    }
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn the_list_has_a_filter_box_that_writes_the_filter() {
    let mut screen = ListScreen::responses(state());
    assert!(screen.click(HINT), "{}", screen.text());
    screen.frame(vec![egui::Event::Text("users".into())]);
    assert_eq!(screen.state.responses_filter, "users");
}

#[test]
fn only_the_destinations_with_a_match_are_drawn() {
    let text = ListScreen::responses(filtered("users")).text();
    assert!(has_line(&text, "http://b:9001 (2)"), "{text}");
    assert!(has_line(&text, "GET    /users?page=2 200"), "{text}");
    assert!(has_line(&text, "DELETE /users/7 404"), "{text}");
    assert!(!text.contains("http://a:9000"), "{text}");
    assert!(!text.contains("http://c:9002"), "{text}");
    // What a row says about its response stays.
    assert!(has_line(&text, "⚠"), "{text}");

    let text = ListScreen::responses(filtered("message")).text();
    assert!(has_line(&text, "POST   /message 201  [editada]"), "{text}");
}

#[test]
fn no_match_and_no_responses_say_different_things() {
    let text = ListScreen::responses(filtered("zzz")).text();
    assert!(text.contains(NO_MATCH), "{text}");
    assert!(!text.contains(EMPTY), "{text}");

    let mut empty = AppState::new(Mode::Record);
    empty.responses_filter = "zzz".into();
    let text = ListScreen::responses(empty).text();
    assert!(text.contains(EMPTY), "{text}");
    assert!(!text.contains(NO_MATCH), "{text}");
}

#[test]
fn a_hidden_open_response_is_announced_and_can_be_shown() {
    let mut state = filtered("users");
    state.selected = Some("k1".into());
    let mut screen = ListScreen::responses(state);
    assert!(screen.text().contains(HIDDEN), "{}", screen.text());

    assert!(screen.click("Quitar filtro"));
    assert_eq!(screen.state.responses_filter, "");
    assert_eq!(screen.state.selected.as_deref(), Some("k1"));
    let text = screen.text();
    assert!(!text.contains(HIDDEN), "{text}");
    assert!(has_line(&text, "GET    /session 200"), "{text}");
}
