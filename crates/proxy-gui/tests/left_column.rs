//! The left column: a selector with both counts, and under it only one list,
//! as tall as the column.

mod common;

use common::ListScreen;
use proxy_core::api::{Command, Event, ResponseSummary, SaveOutcome, Source, TrafficEntry};
use proxy_core::Mode;
use proxy_gui::state::{AppState, Panel};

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
        at: "2026-12-28T10:00:00Z".into(),
        save: SaveOutcome::NotRecording,
        simulated: None,
    }
}

fn summary(key: &str, url: &str) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: "GET".into(),
        url: url.into(),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }
}

fn state(mode: Mode) -> AppState {
    let mut state = AppState::new(mode);
    for id in 1..=3 {
        state.apply(Event::Traffic(entry(
            id,
            &format!("http://a:9000/live{id}"),
        )));
    }
    state.apply(Event::ResponsesListed(vec![
        summary("k1", "http://a:9000/kept1"),
        summary("k2", "http://a:9000/kept2"),
    ]));
    state
}

#[test]
fn only_the_panel_of_the_mode_is_drawn() {
    let text = ListScreen::left_column(state(Mode::Passthrough)).text();
    assert!(text.contains("Tráfico (3)"), "{text}");
    assert!(text.contains("Respuestas guardadas (2)"), "{text}");
    assert!(text.contains("/live1"), "{text}");
    assert!(!text.contains("/kept"), "{text}");

    let text = ListScreen::left_column(state(Mode::ReplayOnly)).text();
    assert!(text.contains("/kept1"), "{text}");
    assert!(!text.contains("/live"), "{text}");
}

#[test]
fn a_click_on_the_selector_changes_the_list_and_asks_nothing() {
    let mut screen = ListScreen::left_column(state(Mode::Passthrough));
    assert!(screen.click("Respuestas guardadas (2)"));
    assert_eq!(screen.state.panel, Panel::Responses);
    let text = screen.text();
    assert!(text.contains("/kept1"), "{text}");
    assert!(!text.contains("/live"), "{text}");
    assert!(screen.commands.is_empty());
}

#[test]
fn the_counts_are_not_filtered_and_follow_the_lists() {
    let mut state = state(Mode::Passthrough);
    state.filter = "zzz".into();
    let mut screen = ListScreen::left_column(state);
    assert!(screen.text().contains("Tráfico (3)"), "{}", screen.text());

    screen
        .state
        .apply(Event::Traffic(entry(4, "http://a:9000/live4")));
    screen.frames(2);
    assert!(screen.text().contains("Tráfico (4)"), "{}", screen.text());
    assert_eq!(screen.state.panel, Panel::Traffic);
}

#[test]
fn the_list_takes_the_whole_height() {
    let mut stored = AppState::new(Mode::ReplayOnly);
    stored.apply(Event::ResponsesListed(
        (0..60)
            .map(|i| summary(&format!("k{i}"), &format!("http://a:9000/r/{i}")))
            .collect(),
    ));
    let mut live = AppState::new(Mode::Passthrough);
    for id in 0..60 {
        live.apply(Event::Traffic(entry(id, &format!("http://a:9000/r/{id}"))));
    }
    for state in [stored, live] {
        let screen = ListScreen::left_column(state);
        let lowest = (0..60)
            .filter_map(|i| screen.visible_position_of(&format!("/r/{i}")))
            .map(|pos| pos.y)
            .fold(0.0, f32::max);
        assert!(lowest > 540.0, "the last visible row is at {lowest}");
    }
}

#[test]
fn the_traffic_tab_clears_what_was_recorded() {
    let mut state = AppState::new(Mode::Passthrough);
    let mut screen = ListScreen::traffic(state);
    screen.click_exact("Borrar tráfico");
    assert!(screen.commands.is_empty(), "nothing to clear yet");

    state = AppState::new(Mode::Passthrough);
    state.apply(Event::Traffic(entry(1, "http://h/a")));
    let mut screen = ListScreen::traffic(state);
    assert!(screen.click_exact("Borrar tráfico"));
    assert!(matches!(
        screen.commands.as_slice(),
        [Command::ClearTraffic]
    ));
    screen.state.apply(Event::TrafficCleared);
    screen.frames(2);
    assert!(screen.text().contains("Aún no hay peticiones."));
}

#[test]
fn a_stale_copy_is_marked_at_the_end_of_its_row() {
    let row = |edited: bool, failed: bool| {
        let mut state = AppState::new(Mode::ReplayOnly);
        let mut response = summary("k1", "http://a:9000/kept1");
        response.has_override = edited;
        response.refresh_failure = failed.then(|| proxy_core::store::RefreshFailure {
            status: 500,
            at: "2026-12-29T10:15:00Z".into(),
        });
        state.apply(Event::ResponsesListed(vec![response]));
        ListScreen::left_column(state).text()
    };
    assert!(row(false, true).contains("200  [falló: 500]"));
    assert!(row(true, true).contains("[editada]  [falló: 500]"));
    assert!(!row(true, false).contains("falló"));
}
