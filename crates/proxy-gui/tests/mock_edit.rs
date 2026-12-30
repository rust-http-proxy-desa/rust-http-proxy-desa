//! The endpoint being written and the simulated back-end state (spec 012).

use proxy_core::api::{Command, Event, MockRequest};
use proxy_core::mock::{MockEndpoint, MockError, MockMethod, MockPortError, PathProblem};
use proxy_core::Mode;
use proxy_gui::mock_edit::{describe_mock_error, Draft, MockUi, MAX_REQUESTS};
use proxy_gui::state::AppState;

fn endpoint(path: &str, body: &str) -> MockEndpoint {
    MockEndpoint {
        method: MockMethod::Get,
        path: path.into(),
        status: 200,
        body: body.into(),
    }
}

fn state() -> AppState {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::SetsListed {
        sets: vec!["a".into(), "b".into()],
        active: "a".into(),
    });
    state
}

fn list(state: &mut AppState, set: &str, endpoints: Vec<MockEndpoint>) {
    state.apply(Event::MockEndpointsListed {
        set: set.into(),
        endpoints,
    });
}

#[test]
fn a_new_one_is_unsaved_from_the_start() {
    assert!(Draft::new(MockMethod::Get, "/").is_dirty());
    assert!(!Draft::edit(&endpoint("/a", "")).is_dirty());
}

#[test]
fn a_status_that_is_not_a_number_is_not_sent() {
    let mut draft = Draft::new(MockMethod::Get, "/a");
    draft.status = "ok".into();
    assert!(draft.save().is_none());
    assert_eq!(
        draft.error.as_deref(),
        Some(describe_mock_error(MockError::StatusInvalid))
    );
}

#[test]
fn saving_sends_the_body_as_written_and_ends_the_changes() {
    let mut draft = Draft::edit(&endpoint("/a", ""));
    draft.body = "  {\n \"a\":1 }\n".into();
    let Some(Command::SaveMockEndpoint {
        original,
        endpoint: sent,
    }) = draft.save()
    else {
        panic!("no command");
    };
    assert_eq!(original, Some(endpoint("/a", "").id()));
    assert_eq!(sent.body, "  {\n \"a\":1 }\n");
    assert!(draft.is_dirty());
    draft.saved(&sent);
    assert!(!draft.is_dirty() && draft.just_saved());
}

#[test]
fn a_refusal_keeps_what_is_written_and_says_why() {
    for error in [
        MockError::PathInvalid(PathProblem::NoLeadingSlash),
        MockError::PathInvalid(PathProblem::BadCharacter),
        MockError::PathInvalid(PathProblem::EmptySegment),
        MockError::PathInvalid(PathProblem::UnnamedParameter),
        MockError::StatusInvalid,
        MockError::Duplicated,
        MockError::NotFound,
    ] {
        let mut draft = Draft::new(MockMethod::Get, "a");
        draft.save().unwrap();
        assert!(draft.rejected(error));
        assert_eq!(draft.path, "a");
        assert_eq!(draft.error.as_deref(), Some(describe_mock_error(error)));
        assert!(draft.is_dirty());
    }
}

#[test]
fn a_new_list_never_overwrites_changes() {
    let mut state = state();
    list(&mut state, "a", vec![endpoint("/a", "1")]);
    state.mock.open(&endpoint("/a", "").id());
    state.mock.draft.as_mut().unwrap().body = "mine".into();
    list(&mut state, "a", vec![endpoint("/a", "2")]);
    assert_eq!(state.mock.draft.as_ref().unwrap().body, "mine");

    state.mock.draft.as_mut().unwrap().revert();
    list(&mut state, "a", vec![endpoint("/a", "2")]);
    assert_eq!(state.mock.draft.as_ref().unwrap().body, "2");
    list(&mut state, "a", Vec::new());
    assert!(state.mock.draft.is_none(), "it no longer exists");
}

#[test]
fn another_set_or_folder_empties_the_list_and_closes_the_editor() {
    let other_set = |state: &mut AppState| {
        state.apply(Event::SetsListed {
            sets: vec!["a".into(), "b".into()],
            active: "b".into(),
        });
    };
    let other_folder = |state: &mut AppState| {
        state.apply(Event::DataDirChanged);
    };
    let changes: [&dyn Fn(&mut AppState); 2] = [&other_set, &other_folder];
    for change in changes {
        let mut state = state();
        list(&mut state, "a", vec![endpoint("/a", "")]);
        state.mock.open(&endpoint("/a", "").id());
        change(&mut state);
        assert!(state.mock.endpoints.is_empty());
        assert!(state.mock.draft.is_none());
    }
    let mut state = state();
    list(&mut state, "b", vec![endpoint("/a", "")]);
    assert!(state.mock.endpoints.is_empty(), "not the active set");
}

fn request(method: &str, path: &str, matched: bool) -> MockRequest {
    MockRequest {
        at: "2026-12-30T10:11:12Z".into(),
        method: method.into(),
        path: path.into(),
        status: if matched { 200 } else { 404 },
        matched,
    }
}

#[test]
fn the_newest_requests_come_first_and_old_ones_are_dropped() {
    let mut state = state();
    for n in 0..MAX_REQUESTS + 1 {
        state.apply(Event::MockRequest(request("GET", &format!("/{n}"), true)));
    }
    assert_eq!(state.mock.requests.len(), MAX_REQUESTS);
    assert_eq!(state.mock.requests[0].path, format!("/{MAX_REQUESTS}"));
    state.apply(Event::SetsListed {
        sets: vec!["b".into()],
        active: "b".into(),
    });
    assert_eq!(state.mock.requests.len(), MAX_REQUESTS, "they stay");
}

#[test]
fn an_endpoint_is_offered_only_for_what_is_missing() {
    let mut mock = MockUi::default();
    mock.listed(vec![endpoint("/u/:id", "")]);
    let offered = |r: MockRequest| mock.creatable(&r);
    assert_eq!(
        offered(request("GET", "/a%C3%B1os?x=1", false)),
        Some((MockMethod::Get, "/años".to_string()))
    );
    assert_eq!(offered(request("GET", "/años", true)), None);
    assert_eq!(offered(request("HEAD", "/b", false)), None);
    // The same identity exists already: it was not defined when it arrived.
    assert_eq!(offered(request("GET", "/u/:x", false)), None);
}

#[test]
fn a_port_refusal_names_the_port_that_was_asked() {
    let mut state = state();
    state.mock.port_text = "8080".into();
    assert!(matches!(
        state.mock.start(),
        Some(Command::StartMock { port: 8080 })
    ));
    state.apply(Event::MockServer {
        port: 3001,
        running: false,
        error: Some(MockPortError::UsedByProxy),
    });
    assert_eq!(
        state.mock.port_error.as_deref(),
        Some("El puerto 8080 ya lo usa el proxy.")
    );
    assert_eq!(state.mock.port_text, "8080", "what was typed stays");
    state.apply(Event::MockServer {
        port: 3001,
        running: false,
        error: None,
    });
    assert_eq!(state.mock.port_error, None);
    assert_eq!(state.mock.port_text, "3001");
}
