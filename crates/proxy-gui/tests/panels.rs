//! Which list the left column shows: it follows the mode, the user can pick
//! the other one, and changing it never touches what is open in the centre.

use proxy_core::api::{Command, Event, ResponseSummary, SaveOutcome, Source, TrafficEntry};
use proxy_core::store::{RequestInfo, ResponseData, StoredResponse};
use proxy_core::Mode;
use proxy_gui::state::{AppState, Inspected, Navigation, Panel, Screen};

fn traffic(save: SaveOutcome) -> TrafficEntry {
    TrafficEntry {
        id: 1,
        method: "GET".into(),
        url: "http://a:9000/x".into(),
        status: Some(200),
        source: Source::Network,
        mode: Mode::Record,
        key: None,
        url_warning: false,
        at: "2026-12-28T10:00:00Z".into(),
        save,
        simulated: None,
    }
}

fn summary(key: &str) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: "GET".into(),
        url: "http://a:9000/x".into(),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }
}

fn stored(key: &str) -> StoredResponse {
    StoredResponse {
        schema_version: 1,
        key: key.into(),
        request: RequestInfo {
            method: "GET".into(),
            url: "http://a:9000/x".into(),
            body_sha256: "0".repeat(64),
        },
        response: ResponseData::from_parts(200, vec![], b"ok"),
        recorded_at: None,
        edited_at: None,
        url_warning: false,
        refresh_failure: None,
    }
}

#[test]
fn the_panel_of_each_mode() {
    for (mode, panel) in [
        (Mode::Record, Panel::Traffic),
        (Mode::Passthrough, Panel::Traffic),
        (Mode::CacheFallback, Panel::Traffic),
        (Mode::Refresh, Panel::Traffic),
        (Mode::Selective, Panel::Traffic),
        (Mode::ReplayOnly, Panel::Responses),
    ] {
        assert_eq!(Panel::for_mode(mode), panel, "{mode:?}");
    }
    for mode in Mode::ALL {
        assert_eq!(AppState::new(mode).panel, Panel::for_mode(mode), "{mode:?}");
    }
}

#[test]
fn a_new_mode_brings_its_panel() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::ModeChanged(Mode::ReplayOnly));
    assert_eq!(state.panel, Panel::Responses);
    state.apply(Event::ModeChanged(Mode::CacheFallback));
    assert_eq!(state.panel, Panel::Traffic);
}

#[test]
fn the_panel_the_user_picked_stays_until_the_mode_changes() {
    let mut state = AppState::new(Mode::Record);
    state.panel = Panel::Responses;
    for event in [
        Event::Traffic(traffic(SaveOutcome::Stored)),
        Event::ResponsesListed(vec![summary("k")]),
        Event::SetsListed {
            sets: vec!["otro".into()],
            active: "otro".into(),
        },
        Event::ModeChanged(Mode::Record),
    ] {
        state.apply(event.clone());
        assert_eq!(state.panel, Panel::Responses, "{event:?}");
    }
    state.apply(Event::ModeChanged(Mode::Passthrough));
    assert_eq!(state.panel, Panel::Traffic);
}

#[test]
fn visiting_the_settings_keeps_the_panel() {
    let mut state = AppState::new(Mode::Record);
    state.panel = Panel::Responses;
    state.navigate(Navigation::Screen(Screen::Settings));
    state.navigate(Navigation::Screen(Screen::Main));
    assert_eq!(state.panel, Panel::Responses);

    state.navigate(Navigation::Screen(Screen::Settings));
    state.apply(Event::ModeChanged(Mode::Passthrough));
    assert_eq!(state.panel, Panel::Traffic);
}

#[test]
fn changing_the_panel_leaves_the_centre_alone() {
    let mut state = AppState::new(Mode::Record);
    state.select("k");
    state.apply(Event::ResponseDetail {
        key: "k".into(),
        recorded: Some(Box::new(stored("k"))),
        edited: None,
    });
    state.dirty = true;
    let detail = state.detail.clone();
    assert!(detail.is_some());

    state.panel = Panel::Responses;
    state.apply(Event::ModeChanged(Mode::Passthrough));

    assert_eq!(state.selected.as_deref(), Some("k"));
    assert_eq!(state.detail, detail);
    assert_eq!(state.inspected, Inspected::Nothing);
    assert!(state.dirty);
    assert_eq!(state.pending, None);
}

#[test]
fn opening_a_stored_response_from_the_inspector_reveals_it() {
    let mut state = AppState::new(Mode::Record);
    state.inspect(5);
    let commands = state.navigate(Navigation::Select("k".into()));
    assert!(matches!(&commands[..], [Command::GetResponse(key)] if key == "k"));
    assert_eq!(state.panel, Panel::Responses);
    assert_eq!(state.reveal.as_deref(), Some("k"));
    assert_eq!(state.selected.as_deref(), Some("k"));
    assert_eq!(state.inspected, Inspected::Nothing);
}

#[test]
fn a_click_in_the_list_itself_does_not_move_it() {
    let mut state = AppState::new(Mode::ReplayOnly);
    state.select("a");
    state.navigate(Navigation::Select("b".into()));
    assert_eq!(state.panel, Panel::Responses);
    assert_eq!(state.reveal, None);
}

#[test]
fn unsaved_changes_hold_the_panel_until_the_user_decides() {
    let mut state = AppState::new(Mode::Record);
    state.inspect(5);
    state.dirty = true;
    let open = Navigation::Select("k".into());

    assert!(state.navigate(open.clone()).is_empty());
    assert_eq!(state.pending, Some(open.clone()));
    assert_eq!(state.panel, Panel::Traffic);
    assert_eq!(state.reveal, None);

    state.cancel_pending();
    assert_eq!(state.panel, Panel::Traffic);
    assert_eq!(state.reveal, None);
    assert_eq!(state.inspected_id(), Some(5));

    state.navigate(open);
    state.confirm_pending();
    assert_eq!(state.panel, Panel::Responses);
    assert_eq!(state.reveal.as_deref(), Some("k"));
}
