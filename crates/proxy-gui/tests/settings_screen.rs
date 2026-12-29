//! The settings page, drawn at several window widths: it must use the width
//! it has, in as many columns as fit, and keep working in every one of them.

mod common;

use common::SettingsScreen;
use proxy_core::api::{Command, Event};
use proxy_core::endpoints::Endpoint;
use proxy_core::Mode;
use proxy_gui::state::AppState;

fn state() -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Started { port: 8080 });
    state.apply(Event::SetsListed {
        sets: vec!["ECV4".into(), "dev".into()],
        active: "ECV4".into(),
    });
    state
}

#[test]
fn every_card_is_there_at_any_width() {
    for width in [400.0, 700.0, 1000.0, 1500.0, 2200.0] {
        let screen = SettingsScreen::new(state(), width);
        let text = screen.text();
        for title in [
            "Configuración",
            "Destinos",
            "Conjuntos",
            "Certificado HTTPS",
        ] {
            assert!(text.contains(title), "{title} missing at {width}:\n{text}");
        }
    }
}

#[test]
fn a_narrow_window_stacks_the_cards_in_one_column() {
    let screen = SettingsScreen::new(state(), 700.0);
    let (targets, sets, certificate) = (
        screen.at("Destinos"),
        screen.at("Conjuntos"),
        screen.at("Certificado HTTPS"),
    );

    assert!(targets.y < sets.y && sets.y < certificate.y);
    // Titles of different widths are centred differently, but all start in
    // the same column: none is far to the right of another.
    assert!((targets.x - sets.x).abs() < 80.0);
    assert!((sets.x - certificate.x).abs() < 80.0);
}

#[test]
fn a_wide_window_puts_the_destinations_beside_the_other_cards() {
    let screen = SettingsScreen::new(state(), 1100.0);
    let (targets, sets, certificate) = (
        screen.at("Destinos"),
        screen.at("Conjuntos"),
        screen.at("Certificado HTTPS"),
    );

    assert!(sets.x > targets.x + 250.0, "{targets:?} {sets:?}");
    assert!(
        (targets.y - sets.y).abs() < 4.0,
        "same height: {targets:?} {sets:?}"
    );
    // The other two share the second column, one under the other.
    assert!(certificate.y > sets.y);
    assert!((certificate.x - sets.x).abs() < 80.0);
}

#[test]
fn a_very_wide_window_gives_each_card_its_own_column() {
    let screen = SettingsScreen::new(state(), 1800.0);
    let (targets, sets, certificate) = (
        screen.at("Destinos"),
        screen.at("Conjuntos"),
        screen.at("Certificado HTTPS"),
    );

    assert!(targets.x < sets.x && sets.x < certificate.x);
    assert!((targets.y - sets.y).abs() < 4.0);
    assert!((sets.y - certificate.y).abs() < 4.0);
}

#[test]
fn the_page_uses_the_width_of_the_window() {
    // It used to stop at 720 whatever the window; now only the margins are left.
    for width in [900.0, 1200.0, 1800.0, 2400.0] {
        let screen = SettingsScreen::new(state(), width);
        assert!(
            screen.right_edge() > width - 60.0,
            "at {width} it reaches only {}",
            screen.right_edge()
        );
    }
}

#[test]
fn the_cards_still_work_in_a_column_of_their_own() {
    let mut screen = SettingsScreen::new(state(), 1800.0);

    assert!(screen.click("Usar"), "the other set has its button");
    assert!(
        matches!(screen.commands.as_slice(), [Command::SelectSet(name)] if name == "dev"),
        "{:?}",
        screen.commands
    );
}

#[test]
fn the_wider_the_window_the_shorter_the_page() {
    let one = SettingsScreen::new(state(), 700.0).bottom_edge();
    let two = SettingsScreen::new(state(), 1200.0).bottom_edge();
    let three = SettingsScreen::new(state(), 1800.0).bottom_edge();

    assert!(two < one * 0.8, "two columns: {two} vs one: {one}");
    assert!(three < two, "three columns: {three} vs two: {two}");
}

fn with_marks(width: f32) -> SettingsScreen {
    let mut state = state();
    state.apply(Event::EndpointsListed {
        set: "ECV4".into(),
        endpoints: vec![Endpoint::of("GET", "http://a.test/users").unwrap()],
    });
    SettingsScreen::with_height(state, width, 2000.0)
}

#[test]
fn the_card_of_marked_endpoints_lists_and_removes_them() {
    for width in [700.0, 1100.0, 1800.0] {
        let mut screen = with_marks(width);
        assert!(screen.text().contains("End-points marcados"), "{width}");
        assert!(screen.text().contains("http://a.test/users"), "{width}");
        assert!(screen.click_exact("Quitar"));
        assert!(matches!(
            screen.take_commands().as_slice(),
            [Command::SetEndpoint { marked: false, .. }]
        ));
    }
}

#[test]
fn unmarking_everything_asks_first() {
    let mut screen = with_marks(1100.0);
    assert!(screen.click("Quitar todos…"));
    screen.frames(2);
    assert!(screen.take_commands().is_empty());
    assert!(screen.click("Sí, quitar"));
    assert!(matches!(
        screen.take_commands().as_slice(),
        [Command::ClearEndpoints]
    ));
}

#[test]
fn the_card_says_when_nothing_is_marked() {
    let screen = SettingsScreen::with_height(state(), 1100.0, 2000.0);
    assert!(screen.text().contains("No hay end-points marcados."));
}
