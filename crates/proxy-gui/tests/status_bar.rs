//! The status bar: where the proxy listens, which set is active (and a way
//! to change it), the version and the counters.

mod common;

use common::ListScreen;
use proxy_core::api::{Command, Event};
use proxy_core::Mode;
use proxy_gui::state::AppState;
use proxy_gui::VERSION;

fn state_with_sets() -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Started { port: 8080 });
    state.apply(Event::SetsListed {
        sets: vec!["ECV4".into(), "default".into(), "dev".into()],
        active: "ECV4".into(),
    });
    state
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line.trim() == wanted)
}

#[test]
fn the_bar_shows_the_version_of_the_app() {
    assert!(!VERSION.is_empty());
    assert_eq!(VERSION, proxy_core::VERSION);

    let text = ListScreen::status_bar(state_with_sets()).text();
    assert!(has_line(&text, &format!("v{VERSION}")), "{text}");
}

#[test]
fn the_bar_shows_the_active_set_in_a_selector() {
    let text = ListScreen::status_bar(state_with_sets()).text();

    assert!(has_line(&text, "Conjunto:"), "{text}");
    assert!(has_line(&text, "ECV4"), "{text}");
    // Closed, the selector shows only the active one.
    assert!(!has_line(&text, "dev"), "{text}");
}

#[test]
fn opening_the_selector_lists_every_set() {
    let mut screen = ListScreen::status_bar(state_with_sets());

    assert!(screen.click("ECV4"));
    let text = screen.text();
    for name in ["default", "dev"] {
        assert!(has_line(&text, name), "{name} missing:\n{text}");
    }
    assert!(screen.commands.is_empty(), "opening it changes nothing");
}

#[test]
fn picking_another_set_from_the_bar_selects_it() {
    let mut screen = ListScreen::status_bar(state_with_sets());

    assert!(screen.click("ECV4"), "the selector is on the bar");
    assert!(screen.click("dev"), "the set is on the list");
    assert!(
        matches!(screen.commands.as_slice(), [Command::SelectSet(name)] if name == "dev"),
        "{:?}",
        screen.commands
    );
}

#[test]
fn the_bar_still_shows_the_address_and_the_counters() {
    let text = ListScreen::status_bar(state_with_sets()).text();

    assert!(text.contains("Escuchando en 127.0.0.1:8080"), "{text}");
    assert!(text.contains("0 peticiones · 0 desde caché"), "{text}");
}
