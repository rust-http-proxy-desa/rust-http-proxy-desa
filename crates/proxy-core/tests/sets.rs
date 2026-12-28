mod common;

use common::{next_entry, spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Command, Event, NotStoredReason, SaveOutcome, WarningKind};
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

/// How many recordings a set holds on disk.
fn stored_in(proxy: &TestProxy, set: &str) -> usize {
    std::fs::read_dir(proxy.data_dir().join("sets").join(set).join("responses"))
        .map_or(0, |read| read.count())
}

/// Sends `GET url` and, while the server still thinks, runs `command`.
async fn slow_request_with(
    proxy: &TestProxy,
    client: reqwest::Client,
    url: String,
    command: Command,
) -> String {
    let pending = tokio::spawn(async move { client.get(url).send().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    proxy.handle.send(command).unwrap();
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
    pending.await.unwrap().text().await.unwrap()
}

fn with_other_set(mode: Mode) -> TestProxy {
    let proxy = TestProxy::start(mode);
    sets_after(&proxy, Command::CreateSet("other".into()));
    proxy
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_is_stored_in_the_set_active_when_it_arrived() {
    let upstream = spawn_upstream().await;
    let select = || Command::SelectSet("other".into());

    // Classic proxy.
    let proxy = with_other_set(Mode::Record);
    let body = slow_request_with(&proxy, proxy.client(), upstream.url("/slow"), select()).await;
    assert_eq!(body, "slow");
    assert_eq!(next_entry(&proxy).save, SaveOutcome::Stored);
    assert_eq!(
        (stored_in(&proxy, "default"), stored_in(&proxy, "other")),
        (1, 0)
    );

    // Through a target of that set.
    let proxy = with_other_set(Mode::Record);
    proxy.write_targets("default", &targets_json(&[("/", &upstream.url(""))]));
    let url = format!("{}/slow", proxy.base_url());
    let body = slow_request_with(&proxy, proxy.plain_client(), url, select()).await;
    assert_eq!(body, "slow");
    assert_eq!(next_entry(&proxy).save, SaveOutcome::Stored);
    assert_eq!(
        (stored_in(&proxy, "default"), stored_in(&proxy, "other")),
        (1, 0)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_set_that_goes_away_meanwhile_gets_nothing_and_neither_does_another() {
    let upstream = spawn_upstream().await;
    let gone = [
        Command::DeleteSet("default".into()),
        Command::RenameSet {
            from: "default".into(),
            to: "renamed".into(),
        },
    ];
    for command in gone {
        let proxy = with_other_set(Mode::Record);
        let body = slow_request_with(&proxy, proxy.client(), upstream.url("/slow"), command).await;
        assert_eq!(body, "slow");
        proxy.wait_for(|e| {
            matches!(
                e,
                Event::Warning {
                    kind: WarningKind::CommandFailed,
                    ..
                }
            )
        });
        assert_eq!(
            next_entry(&proxy).save,
            SaveOutcome::NotStored(NotStoredReason::WriteFailed)
        );
        assert!(proxy.stored_files().is_empty());
    }
}
