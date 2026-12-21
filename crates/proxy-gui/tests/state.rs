use proxy_core::api::{Command, Event, ResponseSummary, Source, TrafficEntry, WarningKind};
use proxy_core::{Mode, StartError};
use proxy_gui::state::{describe_start_error, AppState, Severity, MAX_TRAFFIC};

fn traffic(url: &str, source: Source, status: u16, mode: Mode) -> TrafficEntry {
    TrafficEntry {
        id: 1,
        method: "GET".into(),
        url: url.into(),
        status: Some(status),
        source,
        mode,
        key: None,
        url_warning: false,
        at: "2026-12-18T10:00:00Z".into(),
    }
}

fn summary(key: &str) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: "GET".into(),
        url: format!("http://h/{key}"),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
    }
}

#[test]
fn starting_requests_sets_and_responses() {
    let mut state = AppState::new(Mode::Passthrough);
    let commands = state.apply(Event::Started { port: 8080 });
    assert_eq!(state.port, Some(8080));
    assert!(matches!(
        commands.as_slice(),
        [
            Command::ListSets,
            Command::ListResponses,
            Command::ListTargets
        ]
    ));
}

#[test]
fn the_active_mode_follows_the_core() {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::ModeChanged(Mode::ReplayOnly));
    assert_eq!(state.mode, Mode::ReplayOnly);
}

#[test]
fn traffic_is_listed_filtered_and_bounded() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Traffic(traffic(
        "http://a/users",
        Source::Network,
        200,
        Mode::ReplayOnly,
    )));
    state.apply(Event::Traffic(traffic(
        "http://a/orders",
        Source::Cache,
        200,
        Mode::ReplayOnly,
    )));
    assert_eq!(state.visible_traffic().len(), 2);
    assert_eq!(state.hits(), 1);
    state.filter = "ORDERS".into();
    assert_eq!(state.visible_traffic().len(), 1);

    state.filter.clear();
    for _ in 0..MAX_TRAFFIC + 10 {
        state.apply(Event::Traffic(traffic(
            "http://a/x",
            Source::Cache,
            200,
            Mode::ReplayOnly,
        )));
    }
    assert_eq!(state.traffic.len(), MAX_TRAFFIC);
}

#[test]
fn recording_refreshes_the_responses_list() {
    let mut state = AppState::new(Mode::Record);
    let commands = state.apply(Event::Traffic(traffic(
        "http://a/x",
        Source::Network,
        200,
        Mode::Record,
    )));
    assert!(matches!(commands.as_slice(), [Command::ListResponses]));
    let commands = state.apply(Event::Traffic(traffic(
        "http://a/x",
        Source::Cache,
        200,
        Mode::ReplayOnly,
    )));
    assert!(commands.is_empty());
}

#[test]
fn a_missing_cache_entry_shows_a_clear_error() {
    let mut state = AppState::new(Mode::ReplayOnly);
    state.apply(Event::Traffic(traffic(
        "http://a/x",
        Source::Error,
        504,
        Mode::ReplayOnly,
    )));
    let message = state.messages.last().unwrap();
    assert_eq!(message.severity, Severity::Error);
    assert!(
        message.text.contains("Sin respuesta en caché"),
        "{}",
        message.text
    );

    state.apply(Event::Traffic(traffic(
        "http://a/y",
        Source::Error,
        502,
        Mode::CacheFallback,
    )));
    assert!(state.messages.last().unwrap().text.contains("Fallo de red"));
}

#[test]
fn selecting_loads_the_detail_and_a_stale_detail_is_ignored() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::ResponsesListed(vec![summary("a"), summary("b")]));
    let command = state.select("a");
    assert!(matches!(command, Command::GetResponse(ref k) if k == "a"));
    state.apply(Event::ResponseDetail {
        key: "b".into(),
        recorded: None,
        edited: None,
    });
    assert!(state.detail.is_none(), "detail of another key is ignored");
    state.apply(Event::ResponseDetail {
        key: "a".into(),
        recorded: None,
        edited: None,
    });
    assert_eq!(state.detail.as_ref().unwrap().key, "a");
}

#[test]
fn the_selection_is_cleared_when_the_response_disappears_or_the_set_changes() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::SetsListed {
        sets: vec!["default".into()],
        active: "default".into(),
    });
    state.apply(Event::ResponsesListed(vec![summary("a")]));
    state.select("a");
    state.apply(Event::ResponsesListed(vec![]));
    assert!(state.selected.is_none());

    state.apply(Event::ResponsesListed(vec![summary("a")]));
    state.select("a");
    state.apply(Event::SetsListed {
        sets: vec!["default".into(), "otro".into()],
        active: "otro".into(),
    });
    assert!(state.selected.is_none());
    assert_eq!(state.active_set, "otro");
}

#[test]
fn warnings_and_rejections_become_messages() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Warning {
        kind: WarningKind::UrlLooksSecret,
        message: "api_key".into(),
    });
    assert_eq!(state.messages.last().unwrap().severity, Severity::Warning);
    state.apply(Event::Warning {
        kind: WarningKind::CommandFailed,
        message: "boom".into(),
    });
    assert_eq!(state.messages.last().unwrap().severity, Severity::Error);
    state.apply(Event::OverrideRejected {
        key: "a".into(),
        reason: "status 99".into(),
    });
    let last = state.messages.last().unwrap();
    assert_eq!(last.severity, Severity::Error);
    assert!(last.text.contains("status 99"));
}

#[test]
fn start_errors_are_described_for_the_user() {
    let text = describe_start_error(&StartError::PortInUse(8080));
    assert!(text.contains("8080") && text.contains("en uso"), "{text}");
}
