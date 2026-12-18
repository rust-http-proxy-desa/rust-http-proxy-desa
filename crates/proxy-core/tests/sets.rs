mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::Mode;

fn list(proxy: &TestProxy) -> (Vec<String>, String) {
    proxy.handle.send(Command::ListSets).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::SetsListed { .. })) {
        Event::SetsListed { sets, active } => (sets, active),
        _ => unreachable!(),
    }
}

fn sets_after(proxy: &TestProxy, command: Command) -> (Vec<String>, String) {
    proxy.handle.send(command).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::SetsListed { .. })) {
        Event::SetsListed { sets, active } => (sets, active),
        _ => unreachable!(),
    }
}

fn expect_failure(proxy: &TestProxy, command: Command) {
    proxy.handle.send(command).unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CommandFailed,
                ..
            }
        )
    });
}

#[test]
fn a_fresh_core_has_exactly_one_active_default_set() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let (sets, active) = list(&proxy);
    assert_eq!(sets, vec!["default".to_string()]);
    assert_eq!(active, "default");
}

#[test]
fn sets_can_be_created_selected_renamed_and_deleted() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let (sets, _) = sets_after(&proxy, Command::CreateSet("mi-app".into()));
    assert_eq!(sets, vec!["default".to_string(), "mi-app".to_string()]);

    let (_, active) = sets_after(&proxy, Command::SelectSet("mi-app".into()));
    assert_eq!(active, "mi-app");

    let (sets, active) = sets_after(
        &proxy,
        Command::RenameSet {
            from: "mi-app".into(),
            to: "otra".into(),
        },
    );
    assert_eq!(sets, vec!["default".to_string(), "otra".to_string()]);
    assert_eq!(active, "otra", "the active set follows the rename");

    let (sets, active) = sets_after(&proxy, Command::DeleteSet("otra".into()));
    assert_eq!(sets, vec!["default".to_string()]);
    assert_eq!(
        active, "default",
        "deleting the active set activates another"
    );
}

#[test]
fn deleting_the_only_set_creates_a_fresh_default() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let (sets, active) = sets_after(&proxy, Command::DeleteSet("default".into()));
    assert_eq!(sets, vec!["default".to_string()]);
    assert_eq!(active, "default");
}

#[test]
fn invalid_names_and_missing_sets_are_rejected_without_changes() {
    let proxy = TestProxy::start(Mode::Passthrough);
    for name in ["", "../x", "a/b", "with space", ".", "..", &"a".repeat(65)] {
        expect_failure(&proxy, Command::CreateSet(name.to_string()));
    }
    expect_failure(&proxy, Command::SelectSet("missing".into()));
    expect_failure(&proxy, Command::DeleteSet("missing".into()));
    expect_failure(&proxy, Command::CreateSet("default".into()));
    expect_failure(
        &proxy,
        Command::RenameSet {
            from: "default".into(),
            to: "../x".into(),
        },
    );
    let (sets, active) = list(&proxy);
    assert_eq!(sets, vec!["default".to_string()]);
    assert_eq!(active, "default");
}

#[test]
fn names_of_64_characters_are_accepted() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let name = "a".repeat(64);
    let (sets, _) = sets_after(&proxy, Command::CreateSet(name.clone()));
    assert!(sets.contains(&name));
}

#[tokio::test(flavor = "multi_thread")]
async fn responses_are_saved_and_looked_up_only_in_the_active_set() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();

    sets_after(&proxy, Command::CreateSet("otro".into()));
    sets_after(&proxy, Command::SelectSet("otro".into()));
    proxy.set_mode(Mode::ReplayOnly);
    let in_other = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(in_other.status(), 504, "the other set does not see it");

    sets_after(&proxy, Command::SelectSet("default".into()));
    let in_default = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(in_default.status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_active_set_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let make = || {
        let mut config =
            proxy_core::ProxyConfig::new(dir.path().join("data"), dir.path().join("cfg"));
        config.port = 0;
        config
    };
    let first = proxy_core::Core::start(make(), None).unwrap();
    first.send(Command::CreateSet("persist".into())).unwrap();
    first.send(Command::SelectSet("persist".into())).unwrap();
    // Give the core a moment to process, then restart.
    for _ in 0..50 {
        if matches!(
            first.recv_timeout(std::time::Duration::from_millis(50)),
            Some(Event::SetsListed { ref active, .. }) if active == "persist"
        ) {
            break;
        }
    }
    first.shutdown();

    let second = proxy_core::Core::start(make(), None).unwrap();
    second.send(Command::ListSets).unwrap();
    loop {
        if let Some(Event::SetsListed { active, .. }) =
            second.recv_timeout(std::time::Duration::from_secs(2))
        {
            assert_eq!(active, "persist");
            break;
        }
    }
    second.shutdown();
}
