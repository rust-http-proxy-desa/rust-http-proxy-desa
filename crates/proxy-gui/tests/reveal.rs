//! Bringing a stored response into view: its fold opens and the list scrolls.

mod common;

use common::ListScreen;
use proxy_core::api::{Event, ResponseSummary};
use proxy_core::Mode;
use proxy_gui::state::AppState;

const HIDDEN: &str = "La respuesta abierta está oculta por el filtro.";
const FOLD: &str = "http://c:9002 (20)";
/// The last row of the last destination: far below a 600 px window.
const KEY: &str = "c19";
const ROW: &str = "/r/c19";

fn all() -> Vec<ResponseSummary> {
    [("a", 9000), ("b", 9001), ("c", 9002)]
        .into_iter()
        .flat_map(|(host, port)| {
            (0..20).map(move |i| ResponseSummary {
                key: format!("{host}{i}"),
                method: "GET".into(),
                url: format!("http://{host}:{port}/r/{host}{i}"),
                status: 200,
                has_override: false,
                url_warning: false,
                recorded_at: None,
                refresh_failure: None,
            })
        })
        .collect()
}

fn state() -> AppState {
    let mut state = AppState::new(Mode::ReplayOnly);
    state.apply(Event::ResponsesListed(all()));
    state
}

fn ask(state: &mut AppState) {
    state.selected = Some(KEY.into());
    state.reveal = Some(KEY.into());
}

fn assert_in_view(screen: &ListScreen) {
    let pos = screen.visible_position_of(ROW);
    assert!(
        pos.is_some_and(|p| (0.0..=600.0).contains(&p.y)),
        "the row is at {pos:?}"
    );
}

/// A list with the last fold closed.
fn folded() -> ListScreen {
    let mut screen = ListScreen::responses(state());
    // The last header is below the window until the others are closed.
    assert!(screen.click("http://a:9000 (20)"));
    assert!(screen.click(FOLD), "{}", screen.text());
    assert!(screen.visible_position_of(ROW).is_none());
    screen
}

#[test]
fn the_list_scrolls_to_the_revealed_row() {
    assert!(ListScreen::responses(state())
        .visible_position_of(ROW)
        .is_none());

    let mut state = state();
    ask(&mut state);
    let mut screen = ListScreen::responses(state);
    screen.frames(60);
    assert_in_view(&screen);
    assert_eq!(screen.state.reveal, None);
}

#[test]
fn a_closed_fold_opens_within_a_few_frames() {
    let mut screen = folded();
    ask(&mut screen.state);
    let mut taken = None;
    for frame in 1..=20 {
        screen.frame(Vec::new());
        if screen.state.reveal.is_none() {
            taken = Some(frame);
            break;
        }
    }
    assert!(taken.is_some_and(|f| f <= 4), "revealed at frame {taken:?}");
    screen.frames(60);
    assert_in_view(&screen);
}

#[test]
fn a_hidden_row_is_not_waited_for_and_shows_once_the_filter_goes() {
    let mut state = state();
    state.responses_filter = "a:9000".into();
    ask(&mut state);
    let mut screen = ListScreen::responses(state);
    assert_eq!(screen.state.reveal, None);
    assert!(screen.text().contains(HIDDEN), "{}", screen.text());

    assert!(screen.click("Quitar filtro"));
    screen.frames(60);
    assert_in_view(&screen);
    assert_eq!(screen.state.reveal, None);
}

#[test]
fn a_deleted_response_is_not_waited_for() {
    let mut screen = folded();
    ask(&mut screen.state);
    let left = all().into_iter().filter(|r| r.key != KEY).collect();
    screen.state.apply(Event::ResponsesListed(left));
    screen.state.reveal = Some(KEY.into());
    screen.frames(2);
    assert_eq!(screen.state.reveal, None);
    assert!(!screen.text().contains(HIDDEN), "{}", screen.text());
}
