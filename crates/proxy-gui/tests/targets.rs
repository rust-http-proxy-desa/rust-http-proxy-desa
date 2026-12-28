//! State rules for targets (specs/002-upstream-targets, user story 3).

use proxy_core::api::{Command, Event, SaveOutcome, Source, TrafficEntry};
use proxy_core::targets::{Target, TargetError};
use proxy_core::Mode;
use proxy_gui::state::{app_address, describe_target_error, AppState, Severity};

fn target(prefix: &str, address: &str, verify_tls: bool) -> Target {
    Target {
        prefix: prefix.into(),
        address: address.into(),
        verify_tls,
    }
}

fn traffic(url: &str, status: u16) -> TrafficEntry {
    TrafficEntry {
        id: 1,
        method: "GET".into(),
        url: url.into(),
        status: Some(status),
        source: Source::Error,
        mode: Mode::Record,
        key: None,
        url_warning: false,
        at: "2026-12-21T10:00:00Z".into(),
        save: SaveOutcome::NotRecording,
        simulated: None,
    }
}

fn with_active_set(name: &str) -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::SetsListed {
        sets: vec![name.into()],
        active: name.into(),
    });
    state
}

#[test]
fn starting_also_asks_for_the_targets() {
    let mut state = AppState::new(Mode::Passthrough);
    let commands = state.apply(Event::Started { port: 8080 });
    assert!(commands.iter().any(|c| matches!(c, Command::ListTargets)));
    assert!(commands.iter().any(|c| matches!(c, Command::ListSets)));
    assert!(commands.iter().any(|c| matches!(c, Command::ListResponses)));
}

#[test]
fn a_different_active_set_asks_for_its_targets() {
    let mut state = AppState::new(Mode::Record);
    let commands = state.apply(Event::SetsListed {
        sets: vec!["default".into()],
        active: "default".into(),
    });
    assert!(commands.iter().any(|c| matches!(c, Command::ListTargets)));

    let commands = state.apply(Event::SetsListed {
        sets: vec!["default".into(), "otro".into()],
        active: "otro".into(),
    });
    assert!(commands.iter().any(|c| matches!(c, Command::ListTargets)));
    assert!(commands.iter().any(|c| matches!(c, Command::ListResponses)));
}

#[test]
fn the_same_active_set_does_not_ask_again() {
    let mut state = with_active_set("default");
    let commands = state.apply(Event::SetsListed {
        sets: vec!["default".into(), "otro".into()],
        active: "default".into(),
    });
    assert!(!commands.iter().any(|c| matches!(c, Command::ListTargets)));
}

#[test]
fn targets_are_kept_only_for_the_active_set() {
    let mut state = with_active_set("default");
    state.apply(Event::TargetsListed {
        set: "default".into(),
        targets: vec![target("/", "https://a.example", true)],
    });
    assert_eq!(state.targets.len(), 1);

    state.apply(Event::TargetsListed {
        set: "otro".into(),
        targets: vec![],
    });
    assert_eq!(state.targets.len(), 1, "a list of another set is ignored");
}

#[test]
fn changing_the_active_set_drops_the_old_targets_until_the_new_ones_arrive() {
    let mut state = with_active_set("default");
    state.apply(Event::TargetsListed {
        set: "default".into(),
        targets: vec![target("/", "https://a.example", true)],
    });
    state.apply(Event::SetsListed {
        sets: vec!["default".into(), "otro".into()],
        active: "otro".into(),
    });
    assert!(state.targets.is_empty());
}

#[test]
fn every_rejection_becomes_an_error_message_in_spanish() {
    let cases: Vec<(TargetError, &str)> = vec![
        (TargetError::AddressInvalid, "no es válida"),
        (TargetError::AddressNotHttp, "http://"),
        (TargetError::AddressNoHost, "servidor"),
        (TargetError::AddressHasCredentials, "contraseña"),
        (TargetError::AddressHasQueryOrFragment, "parámetros"),
        (TargetError::AddressPointsToProxy, "propio proxy"),
        (TargetError::PrefixInvalid, "prefijo"),
        (TargetError::PrefixDuplicated("/api".into()), "/api"),
        (TargetError::NotFound("/api".into()), "/api"),
    ];
    for (error, keyword) in cases {
        let description = describe_target_error(&error);
        assert!(description.contains(keyword), "{error:?}: {description}");

        let mut state = AppState::new(Mode::Record);
        state.apply(Event::TargetRejected {
            prefix: "/typed".into(),
            error: error.clone(),
        });
        let message = state.messages.last().unwrap();
        assert_eq!(message.severity, Severity::Error);
        assert!(message.text.contains("/typed"), "{}", message.text);
        assert!(message.text.contains(keyword), "{}", message.text);
    }
}

#[test]
fn a_request_without_a_target_says_so() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Traffic(traffic("/users", 404)));
    let message = state.messages.last().unwrap();
    assert_eq!(message.severity, Severity::Error);
    assert_eq!(message.text, "Sin destino configurado para /users");
}

#[test]
fn a_target_that_loops_to_the_proxy_says_so() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Traffic(traffic("http://127.0.0.1:8080/x", 508)));
    let message = state.messages.last().unwrap();
    assert_eq!(message.severity, Severity::Error);
    assert_eq!(
        message.text,
        "El destino de http://127.0.0.1:8080/x apunta al propio proxy"
    );
}

#[test]
fn the_address_for_the_app_is_the_local_one_with_the_real_port() {
    assert_eq!(app_address(8080), "http://127.0.0.1:8080");
    assert_eq!(app_address(5173), "http://127.0.0.1:5173");
}

#[test]
fn only_the_targets_that_skip_the_certificate_check_are_reported() {
    let mut state = with_active_set("default");
    state.apply(Event::TargetsListed {
        set: "default".into(),
        targets: vec![
            target("/a", "https://a.example", true),
            target("/dev", "https://localhost:5001", false),
            target("/b", "https://b.example", true),
            target("/dev2", "https://localhost:5002", false),
        ],
    });
    let prefixes: Vec<&str> = state
        .unverified_targets()
        .iter()
        .map(|t| t.prefix.as_str())
        .collect();
    assert_eq!(prefixes, ["/dev", "/dev2"]);
}

#[test]
fn no_target_is_reported_when_all_of_them_verify() {
    let mut state = with_active_set("default");
    state.apply(Event::TargetsListed {
        set: "default".into(),
        targets: vec![target("/a", "https://a.example", true)],
    });
    assert!(state.unverified_targets().is_empty());
    assert!(AppState::new(Mode::Record).unverified_targets().is_empty());
}

#[test]
fn the_form_can_tell_an_accepted_save_from_a_refused_one() {
    let mut state = with_active_set("default");
    assert_eq!((state.target_listings, state.target_rejections), (0, 0));

    state.apply(Event::TargetsListed {
        set: "default".into(),
        targets: vec![],
    });
    assert_eq!((state.target_listings, state.target_rejections), (1, 0));

    state.apply(Event::TargetRejected {
        prefix: "/x".into(),
        error: TargetError::PrefixInvalid,
    });
    assert_eq!((state.target_listings, state.target_rejections), (1, 1));

    // A list of another set is not an answer for this one.
    state.apply(Event::TargetsListed {
        set: "otro".into(),
        targets: vec![],
    });
    assert_eq!(state.target_listings, 1);
}

#[test]
fn the_app_opens_on_the_main_screen_and_events_do_not_change_screen() {
    use proxy_gui::state::Screen;

    let mut state = AppState::new(Mode::Record);
    assert_eq!(state.screen, Screen::Main);

    state.screen = Screen::Settings;
    state.apply(Event::Started { port: 8080 });
    state.apply(Event::TargetRejected {
        prefix: "/x".into(),
        error: TargetError::PrefixInvalid,
    });
    state.apply(Event::Traffic(traffic("/users", 404)));
    assert_eq!(
        state.screen,
        Screen::Settings,
        "the user stays where they are"
    );
}
