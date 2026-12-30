use bytes::Bytes;
use proxy_core::api::{
    Command, Event, NotStoredReason, ResponseSummary, SaveOutcome, Source, TrafficEntry,
    WarningKind,
};
use proxy_core::inspector::{Exchange, Message};
use proxy_core::resend::{ResendBody, ResendError, ResendRequest};
use proxy_core::store::{ResponseData, StoredResponse};
use proxy_core::trust::{Platform, TrustAction, TrustFailure, TrustOutcome, TrustState};
use proxy_core::{Mode, StartError};
use proxy_gui::state::{
    describe_resend_error, describe_start_error, AppState, DraftEvent, Inspected, Navigation,
    Screen, Severity, MAX_TRAFFIC,
};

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
        save: SaveOutcome::NotRecording,
        simulated: None,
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
        refresh_failure: None,
    }
}

#[test]
fn a_new_state_does_not_know_the_certificate_path() {
    assert_eq!(AppState::new(Mode::Passthrough).ca_cert_path, None);
}

#[test]
fn starting_requests_sets_responses_targets_and_the_trust_state() {
    let mut state = AppState::new(Mode::Passthrough);
    let commands = state.apply(Event::Started { port: 8080 });
    assert_eq!(state.port, Some(8080));
    assert!(matches!(
        commands.as_slice(),
        [
            Command::ListSets,
            Command::ListResponses,
            Command::ListTargets,
            Command::ListEndpoints,
            Command::CaTrustStatus,
            Command::GetMockServer,
            Command::ListMockEndpoints
        ]
    ));
}

#[test]
fn a_trust_state_event_is_kept() {
    let mut state = AppState::new(Mode::Passthrough);
    assert!(state.trust.state.is_none());
    let commands = state.apply(Event::CaTrust(TrustState::NotInstalled));
    assert_eq!(state.trust.state, Some(TrustState::NotInstalled));
    assert!(commands.is_empty());
}

fn waiting_for_an_install() -> AppState {
    let mut state = AppState::new(Mode::Passthrough);
    state.trust.platform = Platform::MacOs;
    state.trust.pending = Some(TrustAction::Install);
    state
}

fn last_message(state: &AppState) -> &proxy_gui::state::UiMessage {
    state.messages.last().expect("a message was left")
}

#[test]
fn an_install_outcome_clears_the_wait_and_leaves_a_message() {
    let mut state = waiting_for_an_install();
    let commands = state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Done,
    });
    assert!(commands.is_empty());
    assert_eq!(state.trust.pending, None);
    assert_eq!(last_message(&state).severity, Severity::Info);
}

#[test]
fn a_cancelled_outcome_is_not_an_error_message() {
    let mut state = waiting_for_an_install();
    state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Cancelled,
    });
    assert_eq!(state.trust.pending, None);
    assert_eq!(last_message(&state).severity, Severity::Info);
    assert!(state.messages.iter().all(|m| m.severity != Severity::Error));
}

#[test]
fn a_failed_outcome_leaves_an_error_message() {
    let mut state = waiting_for_an_install();
    state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Failed(TrustFailure::Refused("denied".into())),
    });
    assert_eq!(state.trust.pending, None);
    let message = last_message(&state);
    assert_eq!(message.severity, Severity::Error);
    assert!(message.text.contains("denied"), "{}", message.text);
}

#[test]
fn a_busy_outcome_is_a_warning() {
    let mut state = waiting_for_an_install();
    state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Failed(TrustFailure::Busy),
    });
    assert_eq!(last_message(&state).severity, Severity::Warning);
}

#[test]
fn the_active_mode_follows_the_core() {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::ModeChanged(Mode::ReplayOnly));
    assert_eq!(state.mode, Mode::ReplayOnly);
}

#[test]
fn the_traffic_filter_ignores_surrounding_spaces() {
    let mut state = AppState::new(Mode::Record);
    for url in ["http://a/users", "http://a/orders"] {
        state.apply(Event::Traffic(traffic(
            url,
            Source::Network,
            200,
            Mode::ReplayOnly,
        )));
    }
    state.filter = "  orders  ".into();
    assert_eq!(state.visible_traffic().len(), 1);
    state.filter = "   ".into();
    assert_eq!(state.visible_traffic().len(), 2);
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
fn the_responses_list_is_refreshed_only_when_something_was_stored() {
    let mut state = AppState::new(Mode::Record);
    let with = |save| TrafficEntry {
        save,
        ..traffic("http://a/x", Source::Network, 200, Mode::Record)
    };

    let commands = state.apply(Event::Traffic(with(SaveOutcome::Stored)));
    assert!(matches!(commands.as_slice(), [Command::ListResponses]));

    // Nothing changed on disk in any of these (spec 004, FR-002).
    for save in [
        SaveOutcome::AlreadyStored,
        SaveOutcome::NotStored(NotStoredReason::TooLarge),
        SaveOutcome::NotStored(NotStoredReason::WriteFailed),
        SaveOutcome::NotStored(NotStoredReason::NoResponse),
        SaveOutcome::NotRecording,
    ] {
        let commands = state.apply(Event::Traffic(with(save)));
        assert!(
            commands.is_empty(),
            "{save:?} must not refresh: {commands:?}"
        );
    }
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

const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn exchange(id: u64, key: Option<&str>) -> Exchange {
    Exchange {
        id,
        method: "GET".into(),
        url: format!("http://h/{id}"),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: key.map(str::to_string),
        at: "2026-12-21T10:00:00Z".into(),
        status: Some(200),
        request: Message::default(),
        response: Message::from_response(&[], &Bytes::from_static(b"x")),
        request_sha256: "0".repeat(64),
        verify_tls: true,
        via_target: false,
        save: SaveOutcome::NotRecording,
        simulated: None,
        target: None,
    }
}

/// A state with the entry `id` open and loaded.
fn open(id: u64, key: Option<&str>) -> AppState {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::SetsListed {
        sets: vec!["a".into(), "b".into()],
        active: "a".into(),
    });
    state.inspect(id);
    state.apply(Event::ExchangeDetail {
        id,
        exchange: Some(Box::new(exchange(id, key))),
    });
    state
}

fn edition(key: &str, body: &str) -> StoredResponse {
    exchange(1, Some(key))
        .to_stored(ResponseData::from_parts(200, vec![], body.as_bytes()))
        .unwrap()
}

fn detail_event(key: &str, edited: Option<StoredResponse>) -> Event {
    Event::ResponseDetail {
        key: key.into(),
        recorded: None,
        edited: edited.map(Box::new),
    }
}

#[test]
fn the_open_entry_can_ask_for_its_edition() {
    let mut state = AppState::new(Mode::Passthrough);
    assert_eq!(state.inspected_key(), None);
    assert!(state.request_edition().is_none());
    state.inspect(7);
    assert!(state.request_edition().is_none(), "still loading");

    let state = open(7, Some(KEY));
    assert_eq!(state.inspected_key(), Some(KEY));
    assert!(matches!(state.request_edition(), Some(Command::GetResponse(k)) if k == KEY));

    let state = open(8, None);
    assert_eq!(state.inspected_key(), None);
    assert!(state.request_edition().is_none(), "no key, no edition");
}

#[test]
fn the_detail_of_the_open_entry_is_kept_and_any_other_is_ignored() {
    let mut state = open(7, Some(KEY));
    assert!(state.inspected_detail.is_none());

    let other = "b".repeat(64);
    state.apply(detail_event(&other, None));
    assert!(state.inspected_detail.is_none(), "another key");

    state.apply(detail_event(KEY, Some(edition(KEY, "x"))));
    let detail = state.inspected_detail.clone().expect("kept");
    assert_eq!(detail.key, KEY);
    assert!(detail.edited.is_some());
    assert!(
        state.detail.is_none(),
        "it is not the stored-response detail"
    );
}

#[test]
fn the_detail_is_forgotten_when_the_entry_set_or_selection_changes() {
    let fill = |state: &mut AppState| {
        state.apply(detail_event(KEY, Some(edition(KEY, "x"))));
        assert!(state.inspected_detail.is_some());
    };
    let mut state = open(7, Some(KEY));
    fill(&mut state);
    state.inspect(8);
    assert!(state.inspected_detail.is_none());

    let mut state = open(7, Some(KEY));
    fill(&mut state);
    state.select("k");
    assert!(state.inspected_detail.is_none());

    let mut state = open(7, Some(KEY));
    fill(&mut state);
    state.apply(Event::SetsListed {
        sets: vec!["a".into(), "b".into()],
        active: "b".into(),
    });
    assert!(state.inspected_detail.is_none());
}

#[test]
fn saving_an_edition_waits_for_the_core_to_confirm_it() {
    let mut state = open(7, Some(KEY));
    let sent = edition(KEY, "new");
    let command = state.save_override(sent.clone());
    let Command::SaveOverride { key, response } = command else {
        panic!("expected SaveOverride");
    };
    assert_eq!(key, KEY);
    assert_eq!(*response, sent);
    assert!(state.take_draft_events().is_empty(), "not saved yet");

    // The core confirms with the edition it stored (it only adds `edited_at`).
    let mut stored = sent;
    stored.edited_at = Some("2026-12-21T10:01:00Z".into());
    state.apply(detail_event(KEY, Some(stored)));
    assert_eq!(
        state.take_draft_events(),
        vec![DraftEvent::EditSaved { key: KEY.into() }]
    );
    assert!(state.take_draft_events().is_empty(), "taken once");
    let message = state.messages.last().expect("a message");
    assert_eq!(message.severity, Severity::Info);
    assert_eq!(message.text, "Edición guardada en el conjunto «a»");
}

#[test]
fn an_old_detail_does_not_confirm_a_save_that_is_still_waiting() {
    let mut state = open(7, Some(KEY));
    state.save_override(edition(KEY, "new"));
    let mut older = edition(KEY, "older");
    older.edited_at = Some("2026-12-21T09:00:00Z".into());
    state.apply(detail_event(KEY, Some(older)));
    assert!(state.take_draft_events().is_empty());
    assert!(state.messages.is_empty());
}

#[test]
fn a_rejected_edition_says_why_and_keeps_the_draft_open() {
    let mut state = open(7, Some(KEY));
    state.save_override(edition(KEY, "new"));
    state.apply(Event::OverrideRejected {
        key: KEY.into(),
        reason: "disk full".into(),
    });
    assert_eq!(
        state.take_draft_events(),
        vec![DraftEvent::EditRejected {
            key: KEY.into(),
            reason: "disk full".into()
        }]
    );
    let message = state.messages.last().unwrap();
    assert_eq!(message.severity, Severity::Error);
    assert!(message.text.contains("disk full"));
}

#[test]
fn a_rejection_nobody_waited_for_is_only_a_message() {
    let mut state = open(7, Some(KEY));
    state.apply(Event::OverrideRejected {
        key: KEY.into(),
        reason: "x".into(),
    });
    assert!(state.take_draft_events().is_empty());
    assert_eq!(state.messages.len(), 1);
    assert!(matches!(state.inspected, Inspected::Ready(_)));
}

fn resend_request(from: u64) -> ResendRequest {
    ResendRequest {
        from,
        method: "POST".into(),
        url: "http://h/items".into(),
        headers: Vec::new(),
        body: ResendBody::Edited("{}".into()),
    }
}

#[test]
fn resending_sends_the_command_and_remembers_which_one_is_in_flight() {
    let mut state = open(7, Some(KEY));
    assert_eq!(state.pending_resend, None);
    let command = state.resend(resend_request(7));
    assert!(matches!(&command, Command::Resend(request) if request.from == 7));
    assert_eq!(state.pending_resend, Some(7));
}

#[test]
fn the_result_of_the_pending_resend_is_marked_and_announced() {
    let mut state = open(7, Some(KEY));
    state.resend(resend_request(7));
    let commands = state.apply(Event::Resent { from: 7, id: 9 });
    assert!(commands.is_empty(), "opening it is up to finish_resend");
    assert_eq!(state.resent.get(&9), Some(&7));
    assert_eq!(
        state.take_draft_events(),
        vec![DraftEvent::ResendDone { id: 9 }]
    );
    assert_eq!(state.pending_resend, None);
    assert!(
        matches!(state.inspected, Inspected::Ready(_)),
        "nothing opened yet"
    );
}

#[test]
fn a_result_nobody_waits_for_only_leaves_its_mark() {
    // No resend in flight.
    let mut state = open(7, Some(KEY));
    state.apply(Event::Resent { from: 7, id: 9 });
    assert_eq!(state.resent.get(&9), Some(&7));
    assert!(state.take_draft_events().is_empty());
    assert!(matches!(state.inspected, Inspected::Ready(_)));

    // The user went elsewhere in the meantime.
    let mut state = open(7, Some(KEY));
    state.resend(resend_request(7));
    state.navigate(Navigation::Screen(Screen::Settings));
    assert_eq!(state.pending_resend, None, "any navigation forgets it");
    state.apply(Event::Resent { from: 7, id: 9 });
    assert_eq!(state.resent.get(&9), Some(&7));
    assert!(state.take_draft_events().is_empty());

    // The result of another entry's resend is not the one that is awaited.
    let mut state = open(7, Some(KEY));
    state.resend(resend_request(7));
    state.apply(Event::Resent { from: 3, id: 9 });
    assert!(state.take_draft_events().is_empty());
    assert_eq!(state.pending_resend, Some(7));
}

#[test]
fn a_refused_resend_says_why_and_keeps_the_draft_open() {
    let mut state = open(7, Some(KEY));
    state.resend(resend_request(7));
    state.apply(Event::ResendRejected {
        error: ResendError::UrlNotHttp,
    });
    let text = describe_resend_error(&ResendError::UrlNotHttp);
    assert_eq!(
        state.take_draft_events(),
        vec![DraftEvent::ResendRejected {
            message: text.clone()
        }]
    );
    assert_eq!(state.pending_resend, None);
    let message = state.messages.last().expect("a message");
    assert_eq!(message.severity, Severity::Error);
    assert!(message.text.contains(&text), "{}", message.text);
    assert!(matches!(state.inspected, Inspected::Ready(_)));

    // Nobody was waiting: only the message.
    state.apply(Event::ResendRejected {
        error: ResendError::UrlInvalid,
    });
    assert!(state.take_draft_events().is_empty());
    assert_eq!(state.messages.len(), 2);
}

#[test]
fn the_refusals_are_explained_with_the_texts_of_the_contract() {
    let cases = [
        (
            ResendError::MethodInvalid,
            "El método no es válido (por ejemplo GET, POST, PUT o DELETE; CONNECT no se admite)",
        ),
        (
            ResendError::UrlInvalid,
            "La dirección no es válida; escribe algo como https://api.ejemplo.com/ruta",
        ),
        (
            ResendError::UrlNotHttp,
            "La dirección debe empezar por http:// o https://",
        ),
        (ResendError::UrlNoHost, "Falta el servidor en la dirección"),
        (
            ResendError::UrlHasCredentials,
            "La dirección no puede incluir usuario ni contraseña",
        ),
        (
            ResendError::UrlHasFragment,
            "La dirección no puede incluir fragmento (#): ningún cliente lo envía",
        ),
        (
            ResendError::UrlPointsToProxy,
            "La dirección apunta al propio proxy; usa la del servidor real",
        ),
        (
            ResendError::HeaderInvalid("bad name".into()),
            "La cabecera «bad name» no es válida en HTTP",
        ),
    ];
    for (error, text) in cases {
        assert_eq!(describe_resend_error(&error), text);
    }
}

#[test]
fn the_mark_of_a_resend_goes_when_its_entry_leaves_the_traffic() {
    let mut state = AppState::new(Mode::Passthrough);
    let numbered = |id: u64| TrafficEntry {
        id,
        ..traffic("http://h/x", Source::Network, 200, Mode::Passthrough)
    };
    state.apply(Event::Traffic(numbered(1)));
    state.apply(Event::Resent { from: 0, id: 1 });
    assert_eq!(state.resent.get(&1), Some(&0));
    for id in 2..=(MAX_TRAFFIC as u64) {
        state.apply(Event::Traffic(numbered(id)));
    }
    assert!(state.resent.contains_key(&1), "still in the list");
    state.apply(Event::Traffic(numbered(MAX_TRAFFIC as u64 + 1)));
    assert!(!state.resent.contains_key(&1), "its entry is gone");
}

fn changed(save: SaveOutcome, key: &str) -> Event {
    Event::Traffic(TrafficEntry {
        save,
        key: Some(key.to_string()),
        ..traffic("http://a/x", Source::Network, 200, Mode::Refresh)
    })
}

fn lists(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|c| matches!(c, Command::ListResponses))
        .count()
}

#[test]
fn every_change_of_what_is_stored_refreshes_the_list() {
    for save in [
        SaveOutcome::Stored,
        SaveOutcome::Updated,
        SaveOutcome::KeptAfterError,
        SaveOutcome::NotModified,
    ] {
        let mut state = AppState::new(Mode::Refresh);
        assert_eq!(lists(&state.apply(changed(save, KEY))), 1, "{save:?}");
    }
    for save in [
        SaveOutcome::ServedAfterFailure,
        SaveOutcome::NotStored(NotStoredReason::Partial),
        SaveOutcome::NotStored(NotStoredReason::NotModified),
    ] {
        let mut state = AppState::new(Mode::Refresh);
        assert_eq!(lists(&state.apply(changed(save, KEY))), 0, "{save:?}");
    }
}

#[test]
fn a_burst_of_traffic_asks_for_the_list_once_at_a_time() {
    let mut state = AppState::new(Mode::Refresh);
    let listed = || Event::ResponsesListed(Vec::new());
    assert_eq!(lists(&state.apply(changed(SaveOutcome::Updated, KEY))), 1);
    assert_eq!(lists(&state.apply(changed(SaveOutcome::Updated, KEY))), 0);
    assert_eq!(lists(&state.apply(changed(SaveOutcome::Updated, KEY))), 0);
    assert_eq!(lists(&state.apply(listed())), 1);
    assert_eq!(lists(&state.apply(listed())), 0);

    // A command that failed frees the wait.
    assert_eq!(lists(&state.apply(changed(SaveOutcome::Updated, KEY))), 1);
    state.apply(Event::Warning {
        kind: WarningKind::CommandFailed,
        message: "list responses".into(),
    });
    assert_eq!(lists(&state.apply(changed(SaveOutcome::Updated, KEY))), 1);
}

#[test]
fn the_open_response_is_asked_for_again_when_it_changes() {
    let asks = |commands: &[Command]| {
        commands
            .iter()
            .any(|c| matches!(c, Command::GetResponse(k) if k == KEY))
    };
    let mut state = AppState::new(Mode::Refresh);
    state.select(KEY);
    assert!(asks(&state.apply(changed(SaveOutcome::Updated, KEY))));
    assert_eq!(state.take_refreshed().as_deref(), Some(KEY));
    assert_eq!(state.take_refreshed(), None);
    assert!(!asks(
        &state.apply(changed(SaveOutcome::Updated, &"b".repeat(64)))
    ));

    let mut state = open(7, Some(KEY));
    assert!(asks(
        &state.apply(changed(SaveOutcome::KeptAfterError, KEY))
    ));
}

#[test]
fn a_proxy_that_cannot_listen_leaves_the_simulated_back_end_usable() {
    let mut state = AppState::new(Mode::Passthrough);
    let started = format!("{:?}", state.apply(Event::Started { port: 1 }));
    let failed = state.apply(Event::ProxyFailed {
        port: 8080,
        error: proxy_core::api::ProxyBindError::InUse,
    });
    assert_eq!(format!("{failed:?}"), started);
    assert_eq!(state.port, None);
    assert!(state.proxy_error.as_ref().unwrap().contains("8080"));
    for (screen, shown) in [
        (proxy_gui::state::Screen::Main, true),
        (proxy_gui::state::Screen::Settings, true),
        (proxy_gui::state::Screen::Mock, false),
    ] {
        state.screen = screen;
        assert_eq!(state.shows_proxy_error(), shown, "{screen:?}");
    }
    assert!(matches!(
        state.retry_proxy(" 9000 "),
        Some(Command::StartProxy { port: 9000 })
    ));
    assert!(state.retry_proxy("x").is_none());
    assert_eq!(
        state.proxy_error.as_deref(),
        Some(proxy_gui::state::BAD_PORT)
    );
    state.apply(Event::Started { port: 9000 });
    assert_eq!(state.proxy_error, None);
}
