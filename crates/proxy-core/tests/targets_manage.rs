//! Managing targets through the core API
//! (specs/002-upstream-targets, user story 3, contracts/core-api.md).

mod common;

use std::time::{Duration, Instant};

use common::{spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::targets::{Target, TargetError};
use proxy_core::{Core, Mode, ProxyConfig};

fn target(prefix: &str, address: &str) -> Target {
    Target {
        prefix: prefix.to_string(),
        address: address.to_string(),
        verify_tls: true,
    }
}

fn save(prefix: Option<&str>, target: Target) -> Command {
    Command::SaveTarget {
        original_prefix: prefix.map(str::to_string),
        target,
    }
}

/// Sends `command` and returns the list the core answers with.
fn listed_after(proxy: &TestProxy, command: Command) -> Vec<Target> {
    proxy.handle.send(command).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. })) {
        Event::TargetsListed { targets, .. } => targets,
        _ => unreachable!(),
    }
}

/// Sends `command` and returns the error the core rejects it with.
fn rejected_after(proxy: &TestProxy, command: Command) -> (String, TargetError) {
    proxy.handle.send(command).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::TargetRejected { .. })) {
        Event::TargetRejected { prefix, error } => (prefix, error),
        _ => unreachable!(),
    }
}

fn targets_file(proxy: &TestProxy) -> Option<String> {
    std::fs::read_to_string(
        proxy
            .data_dir()
            .join("sets")
            .join("default")
            .join("targets.json"),
    )
    .ok()
}

#[test]
fn a_set_starts_without_targets() {
    let proxy = TestProxy::start(Mode::Passthrough);
    assert_eq!(listed_after(&proxy, Command::ListTargets), vec![]);
}

#[test]
fn saving_without_an_original_prefix_adds_a_target_and_lists_them_sorted() {
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(&proxy, save(None, target("/b", "https://b.example")));
    let list = listed_after(&proxy, save(None, target("/a", "https://a.example")));
    let prefixes: Vec<&str> = list.iter().map(|t| t.prefix.as_str()).collect();
    assert_eq!(prefixes, ["/a", "/b"]);
}

#[test]
fn the_event_names_the_set_it_belongs_to() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.handle.send(Command::ListTargets).unwrap();
    let Event::TargetsListed { set, .. } =
        proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }))
    else {
        unreachable!()
    };
    assert_eq!(set, "default");
}

#[test]
fn saving_with_an_original_prefix_replaces_that_target_and_may_change_its_prefix() {
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(&proxy, save(None, target("/api", "https://old.example")));

    let list = listed_after(
        &proxy,
        save(Some("/api"), target("/api", "https://new.example")),
    );
    assert_eq!(list, vec![target("/api", "https://new.example")]);

    let list = listed_after(
        &proxy,
        save(Some("/api"), target("/v2", "https://new.example")),
    );
    assert_eq!(list, vec![target("/v2", "https://new.example")]);
}

#[test]
fn the_address_is_stored_normalized() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let list = listed_after(
        &proxy,
        save(None, target("/api/", "HTTPS://Api.Example.com:443/")),
    );
    assert_eq!(list, vec![target("/api", "https://api.example.com")]);
}

#[test]
fn every_rejection_names_the_prefix_as_typed_and_leaves_the_file_untouched() {
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(&proxy, save(None, target("/keep", "https://keep.example")));
    let before = targets_file(&proxy);
    let own = format!("http://127.0.0.1:{}", proxy.port());

    let cases: Vec<(Command, &str, TargetError)> = vec![
        (
            save(None, target("/x", "ftp://host")),
            "/x",
            TargetError::AddressNotHttp,
        ),
        (
            save(None, target("/x", "http://")),
            "/x",
            TargetError::AddressNoHost,
        ),
        (
            save(None, target("/x", "https://user:pw@host")),
            "/x",
            TargetError::AddressHasCredentials,
        ),
        (
            save(None, target("/x", "https://host?a=1")),
            "/x",
            TargetError::AddressHasQueryOrFragment,
        ),
        (
            save(None, target("/x", &own)),
            "/x",
            TargetError::AddressPointsToProxy,
        ),
        (
            save(
                None,
                target("/x", &format!("http://localhost:{}", proxy.port())),
            ),
            "/x",
            TargetError::AddressPointsToProxy,
        ),
        (
            save(None, target("no-slash", "https://host")),
            "no-slash",
            TargetError::PrefixInvalid,
        ),
        (
            save(None, target("/keep/", "https://other.example")),
            "/keep/",
            TargetError::PrefixDuplicated("/keep".into()),
        ),
    ];
    for (command, prefix, error) in cases {
        let (got_prefix, got_error) = rejected_after(&proxy, command);
        assert_eq!(got_prefix, prefix);
        assert_eq!(got_error, error);
        assert_eq!(
            targets_file(&proxy),
            before,
            "{error:?} left the file as it was"
        );
    }
}

#[test]
fn editing_a_target_into_the_prefix_of_another_one_is_a_duplicate() {
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(&proxy, save(None, target("/a", "https://a.example")));
    listed_after(&proxy, save(None, target("/b", "https://b.example")));
    let (_, error) = rejected_after(&proxy, save(Some("/b"), target("/a", "https://b.example")));
    assert_eq!(error, TargetError::PrefixDuplicated("/a".into()));
}

#[test]
fn editing_a_target_that_does_not_exist_is_not_found() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let (prefix, error) = rejected_after(
        &proxy,
        save(Some("/ghost"), target("/ghost", "https://h.example")),
    );
    assert_eq!(prefix, "/ghost");
    assert_eq!(error, TargetError::NotFound("/ghost".into()));
}

#[test]
fn deleting_removes_the_target_and_a_missing_one_is_not_found() {
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(&proxy, save(None, target("/a", "https://a.example")));
    listed_after(&proxy, save(None, target("/b", "https://b.example")));

    let list = listed_after(&proxy, Command::DeleteTarget("/a".into()));
    assert_eq!(list, vec![target("/b", "https://b.example")]);

    let (prefix, error) = rejected_after(&proxy, Command::DeleteTarget("/a".into()));
    assert_eq!(prefix, "/a");
    assert_eq!(error, TargetError::NotFound("/a".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_target_serves_the_very_next_request() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let address = format!("http://{}", upstream.addr);

    let started = Instant::now();
    listed_after(&proxy, save(None, target("/", &address)));
    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "SC-003: applied without restarting, in under a second"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_target_stops_serving_its_requests_at_once() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(
        &proxy,
        save(None, target("/", &format!("http://{}", upstream.addr))),
    );
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());
    assert_eq!(client.get(&url).send().await.unwrap().status(), 200);

    listed_after(&proxy, Command::DeleteTarget("/".into()));
    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["x-proxy-cache"], "NO-TARGET");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_request_in_flight_finishes_even_if_its_target_is_deleted() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(
        &proxy,
        save(None, target("/", &format!("http://{}", upstream.addr))),
    );
    let client = proxy.plain_client();
    let url = format!("{}/slow", proxy.base_url());
    let in_flight = tokio::spawn(async move { client.get(url).send().await });

    // Let the request reach the server before the target disappears.
    tokio::time::sleep(Duration::from_millis(100)).await;
    listed_after(&proxy, Command::DeleteTarget("/".into()));

    let response = in_flight.await.unwrap().unwrap();
    assert_eq!(response.status(), 200, "FR-009");
    assert_eq!(response.text().await.unwrap(), "slow");
}

#[test]
fn targets_survive_stopping_and_starting_the_core_again() {
    let proxy = TestProxy::start(Mode::Passthrough);
    listed_after(&proxy, save(None, target("/api", "https://api.example")));
    let common::TestProxy { handle, dir } = proxy;
    handle.shutdown();

    let mut config = ProxyConfig::new(dir.path().join("data"), dir.path().join("config"));
    config.port = 0;
    let handle = Core::start(config, None).expect("core starts again");
    handle.send(Command::ListTargets).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut listed = None;
    while Instant::now() < deadline && listed.is_none() {
        if let Some(Event::TargetsListed { targets, .. }) =
            handle.recv_timeout(Duration::from_millis(50))
        {
            listed = Some(targets);
        }
    }
    assert_eq!(listed, Some(vec![target("/api", "https://api.example")]));
    handle.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn managing_targets_never_deletes_stored_responses() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let address = format!("http://{}", upstream.addr);
    listed_after(&proxy, save(None, target("/", &address)));
    proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let responses = |proxy: &TestProxy| {
        proxy
            .stored_files()
            .into_iter()
            .filter(|(path, _)| path.components().any(|c| c.as_os_str() == "responses"))
            .count()
    };
    assert_eq!(responses(&proxy), 1);

    listed_after(&proxy, save(Some("/"), target("/", &address)));
    listed_after(&proxy, save(Some("/"), target("/api", &address)));
    listed_after(&proxy, Command::DeleteTarget("/api".into()));
    assert_eq!(responses(&proxy), 1, "the recorded response is still there");
}

#[test]
fn an_unreadable_file_makes_listing_warn_and_show_no_targets() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", "{ broken");
    proxy.handle.send(Command::ListTargets).unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptTargets,
                ..
            }
        )
    });
    let Event::TargetsListed { targets, .. } =
        proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }))
    else {
        unreachable!()
    };
    assert_eq!(targets, vec![]);
}

#[test]
fn targets_written_by_hand_show_up_when_listing() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets(
        "default",
        &targets_json(&[("/b", "https://b.example"), ("/a", "https://a.example")]),
    );
    let list = listed_after(&proxy, Command::ListTargets);
    let prefixes: Vec<&str> = list.iter().map(|t| t.prefix.as_str()).collect();
    assert_eq!(prefixes, ["/a", "/b"]);
}
