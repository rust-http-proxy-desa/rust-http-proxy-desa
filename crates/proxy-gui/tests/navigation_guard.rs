//! Leaving an entry, a set or a screen with unsaved changes asks first
//! (FR-014, SC-010).

use proxy_core::api::{
    Command, Event, ResponseSummary, SaveOutcome, Source, TrafficEntry, WarningKind,
};
use proxy_core::location::Plan;
use proxy_core::Mode;
use proxy_gui::state::{AppState, Inspected, Navigation, Screen};

fn dirty_state() -> AppState {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::SetsListed {
        sets: vec!["a".into(), "b".into()],
        active: "a".into(),
    });
    state
}

#[test]
fn without_changes_every_action_runs_at_once() {
    let mut state = dirty_state();
    assert!(!state.dirty);

    let commands = state.navigate(Navigation::Inspect(7));
    assert!(matches!(commands.as_slice(), [Command::GetExchange(7)]));
    assert_eq!(state.inspected, Inspected::Loading(7));

    let commands = state.navigate(Navigation::Select("k".into()));
    assert!(matches!(commands.as_slice(), [Command::GetResponse(k)] if k == "k"));
    assert_eq!(state.selected.as_deref(), Some("k"));

    let commands = state.navigate(Navigation::SelectSet("b".into()));
    assert!(matches!(commands.as_slice(), [Command::SelectSet(n)] if n == "b"));

    let commands = state.navigate(Navigation::DeleteSet("a".into()));
    assert!(matches!(commands.as_slice(), [Command::DeleteSet(n)] if n == "a"));

    let commands = state.navigate(Navigation::Screen(Screen::Settings));
    assert!(commands.is_empty());
    assert_eq!(state.screen, Screen::Settings);
    assert_eq!(state.pending, None);
}

#[test]
fn with_unsaved_changes_nothing_runs_and_the_action_waits() {
    let actions = [
        Navigation::Inspect(7),
        Navigation::Select("k".into()),
        Navigation::SelectSet("b".into()),
        Navigation::DeleteSet("a".into()),
        Navigation::Screen(Screen::Settings),
    ];
    for action in actions {
        let mut state = dirty_state();
        state.dirty = true;
        let commands = state.navigate(action.clone());
        assert!(commands.is_empty(), "{action:?} ran");
        assert_eq!(state.pending, Some(action.clone()));
        assert_eq!(state.inspected, Inspected::Nothing, "{action:?}");
        assert_eq!(state.selected, None, "{action:?}");
        assert_eq!(state.screen, Screen::Main, "{action:?}");
        assert!(state.dirty);
    }
}

#[test]
fn deleting_a_set_that_is_not_the_active_one_loses_nothing() {
    let mut state = dirty_state();
    state.dirty = true;
    let commands = state.navigate(Navigation::DeleteSet("b".into()));
    assert!(matches!(commands.as_slice(), [Command::DeleteSet(n)] if n == "b"));
    assert_eq!(state.pending, None);
}

#[test]
fn staying_where_you_are_loses_nothing() {
    let mut state = dirty_state();
    state.inspect(7);
    state.dirty = true;
    assert!(state.navigate(Navigation::Screen(Screen::Main)).is_empty());
    assert_eq!(state.pending, None);
    state.navigate(Navigation::SelectSet("a".into()));
    assert_eq!(
        state.pending, None,
        "the active set again is not leaving it"
    );
}

#[test]
fn confirming_applies_the_action_and_forgets_the_changes() {
    let mut state = dirty_state();
    state.dirty = true;
    state.navigate(Navigation::Inspect(7));
    let commands = state.confirm_pending();
    assert!(matches!(commands.as_slice(), [Command::GetExchange(7)]));
    assert_eq!(state.inspected, Inspected::Loading(7));
    assert_eq!(state.pending, None);
    assert!(!state.dirty);
}

#[test]
fn cancelling_keeps_the_changes_and_runs_nothing() {
    let mut state = dirty_state();
    state.dirty = true;
    state.navigate(Navigation::Screen(Screen::Settings));
    state.cancel_pending();
    assert_eq!(state.pending, None);
    assert!(state.dirty);
    assert_eq!(state.screen, Screen::Main);
}

#[test]
fn confirming_or_cancelling_with_nothing_waiting_does_nothing() {
    let mut state = dirty_state();
    state.dirty = true;
    assert!(state.confirm_pending().is_empty());
    assert!(state.dirty, "nothing was confirmed");
    state.cancel_pending();
    assert!(state.dirty);
}

#[test]
fn what_the_core_reports_does_not_touch_the_drafts() {
    let mut state = dirty_state();
    state.inspect(7);
    state.dirty = true;
    state.navigate(Navigation::Screen(Screen::Settings));
    let before = state.inspected.clone();

    state.apply(Event::Traffic(TrafficEntry {
        id: 8,
        method: "GET".into(),
        url: "http://h/".into(),
        status: Some(200),
        source: Source::Network,
        mode: Mode::Record,
        key: None,
        url_warning: false,
        at: "2026-12-21T10:00:00Z".into(),
        save: SaveOutcome::NotRecording,
        simulated: None,
    }));
    state.apply(Event::ModeChanged(Mode::ReplayOnly));
    state.apply(Event::ResponsesListed(vec![ResponseSummary {
        key: "k".into(),
        method: "GET".into(),
        url: "http://h/k".into(),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
        refresh_failure: None,
    }]));
    state.apply(Event::TargetsListed {
        set: "a".into(),
        targets: Vec::new(),
    });
    state.apply(Event::Warning {
        kind: WarningKind::CommandFailed,
        message: "x".into(),
    });

    assert!(state.dirty);
    assert_eq!(state.pending, Some(Navigation::Screen(Screen::Settings)));
    assert_eq!(state.inspected, before);
}

#[test]
fn changing_the_data_folder_with_unsaved_changes_asks_first() {
    let mut state = dirty_state();
    state.dirty = true;
    state.apply(Event::DataDirPlan {
        path: "/mnt/mine".into(),
        plan: Plan::Copy,
    });
    assert!(state.confirm_data_dir().is_empty(), "nothing is sent yet");
    assert!(state.pending.is_some());
    assert!(!state.data.changing);

    let commands = state.confirm_pending();
    assert!(matches!(
        commands.as_slice(),
        [Command::ChangeDataDir { .. }]
    ));
    assert!(state.data.changing);
}

#[test]
fn clearing_the_traffic_asks_only_when_the_open_entry_would_be_lost() {
    let mut state = dirty_state();
    state.dirty = true;
    let commands = state.navigate(Navigation::ClearTraffic);
    assert!(matches!(commands.as_slice(), [Command::ClearTraffic]));

    state.inspect(7);
    assert!(state.navigate(Navigation::ClearTraffic).is_empty());
    assert_eq!(state.pending, Some(Navigation::ClearTraffic));
    let commands = state.confirm_pending();
    assert!(matches!(commands.as_slice(), [Command::ClearTraffic]));
    state.apply(Event::TrafficCleared);
    assert_eq!(state.inspected, Inspected::Nothing);
    assert!(state.traffic.is_empty());
}

fn mock_endpoint(path: &str) -> proxy_core::mock::MockEndpoint {
    proxy_core::mock::MockEndpoint {
        method: proxy_core::mock::MockMethod::Get,
        path: path.into(),
        status: 200,
        body: String::new(),
    }
}

/// On the simulated back-end, with `/a` open and changed.
fn writing_an_endpoint() -> AppState {
    let mut state = dirty_state();
    state.screen = Screen::Mock;
    state
        .mock
        .listed(vec![mock_endpoint("/a"), mock_endpoint("/b")]);
    state.navigate(Navigation::OpenMock(mock_endpoint("/a").id()));
    state.mock.draft.as_mut().unwrap().body = "x".into();
    state.dirty = state.mock.is_dirty();
    assert!(state.dirty);
    state
}

#[test]
fn an_endpoint_with_changes_asks_before_being_left() {
    let new = Navigation::NewMock {
        method: proxy_core::mock::MockMethod::Get,
        path: "/".into(),
    };
    for action in [
        Navigation::OpenMock(mock_endpoint("/b").id()),
        new,
        Navigation::Screen(Screen::Main),
        Navigation::SelectSet("b".into()),
        Navigation::ChangeDataDir {
            path: "/tmp/x".into(),
            plan: Plan::Copy,
        },
    ] {
        let mut state = writing_an_endpoint();
        assert!(state.navigate(action.clone()).is_empty(), "{action:?}");
        assert_eq!(state.pending, Some(action));
        assert_eq!(state.mock.draft.as_ref().unwrap().body, "x");
    }
    let mut state = writing_an_endpoint();
    state.navigate(Navigation::OpenMock(mock_endpoint("/a").id()));
    assert_eq!(state.pending, None, "the open one is not left");
}

#[test]
fn an_endpoint_without_changes_is_left_at_once() {
    let mut state = writing_an_endpoint();
    state.mock.draft.as_mut().unwrap().revert();
    state.dirty = state.mock.is_dirty();
    state.navigate(Navigation::OpenMock(mock_endpoint("/b").id()));
    assert_eq!(state.pending, None);
    assert_eq!(state.mock.draft.as_ref().unwrap().path, "/b");
}
