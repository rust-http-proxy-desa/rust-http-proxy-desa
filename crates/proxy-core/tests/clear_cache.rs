//! `ClearResponses`: empties one set and nothing else (spec 007).

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::store::ClearReport;
use proxy_core::Mode;

fn set_dir(proxy: &TestProxy, set: &str) -> PathBuf {
    proxy.data_dir().join("sets").join(set)
}

/// Keys of the files in `responses/` of a set.
fn recorded_keys(proxy: &TestProxy, set: &str) -> Vec<String> {
    let mut keys: Vec<String> = std::fs::read_dir(set_dir(proxy, set).join("responses"))
        .map(|read| {
            read.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter_map(|n| n.strip_suffix(".json").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    keys.sort();
    keys
}

/// Turns the recording of `key` into an edit too.
fn edit(proxy: &TestProxy, key: &str) {
    let set = set_dir(proxy, "default");
    let file = format!("{key}.json");
    std::fs::create_dir_all(set.join("overrides")).unwrap();
    std::fs::copy(
        set.join("responses").join(&file),
        set.join("overrides").join(&file),
    )
    .unwrap();
}

/// Sends the clear and returns the report, the list and the counts that follow.
fn clear(proxy: &TestProxy, set: &str) -> (ClearReport, usize, (usize, usize, usize)) {
    proxy
        .handle
        .send(Command::ClearResponses { set: set.into() })
        .unwrap();
    let Event::ResponsesCleared { set: got, report } =
        proxy.wait_for(|e| matches!(e, Event::ResponsesCleared { .. }))
    else {
        unreachable!()
    };
    assert_eq!(got, set);
    let Event::ResponsesListed(list) = proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)))
    else {
        unreachable!()
    };
    (report, list.len(), counts(proxy))
}

/// The next `StoreCounted`, as `(total, edited, unreadable)`.
fn counts(proxy: &TestProxy) -> (usize, usize, usize) {
    match proxy.wait_for(|e| matches!(e, Event::StoreCounted { .. })) {
        Event::StoreCounted {
            total,
            edited,
            unreadable,
            ..
        } => (total, edited, unreadable),
        _ => unreachable!(),
    }
}

fn list_counts(proxy: &TestProxy) -> (usize, usize, usize) {
    proxy.handle.send(Command::ListResponses).unwrap();
    counts(proxy)
}

fn report(removed: usize) -> ClearReport {
    ClearReport {
        removed,
        remaining: 0,
        reason: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn clearing_removes_recordings_and_edits_and_the_next_request_goes_out() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    client.get(upstream.url("/missing")).send().await.unwrap();
    edit(&proxy, &recorded_keys(&proxy, "default")[0]);
    assert_eq!(list_counts(&proxy), (2, 1, 0));

    assert_eq!(clear(&proxy, "default"), (report(2), 0, (0, 0, 0)));
    assert!(proxy.stored_files().is_empty());

    proxy.set_mode(Mode::ReplayOnly);
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.status(), 504);
    assert_eq!(response.headers()["x-proxy-cache"], "MISS");

    proxy.set_mode(Mode::Record);
    let hits = upstream.hits();
    client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(upstream.hits(), hits + 1);
    assert_eq!(recorded_keys(&proxy, "default").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn clearing_touches_only_the_cache_of_the_given_set() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    proxy
        .handle
        .send(Command::CreateSet("other".into()))
        .unwrap();
    proxy
        .handle
        .send(Command::SelectSet("other".into()))
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::SetsListed { active, .. } if active == "other"));
    proxy.write_targets("other", &targets_json(&[("/", "http://127.0.0.1:9")]));
    client.get(upstream.url("/json")).send().await.unwrap();
    proxy
        .handle
        .send(Command::SelectSet("default".into()))
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::SetsListed { active, .. } if active == "default"));
    client.get(upstream.url("/missing")).send().await.unwrap();

    let state = std::fs::read(proxy.data_dir().join("state.json")).unwrap();
    let targets = std::fs::read(set_dir(&proxy, "other").join("targets.json")).unwrap();

    // Not the active set: only that one is emptied.
    proxy
        .handle
        .send(Command::ClearResponses {
            set: "other".into(),
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesCleared { set, report: r } if set == "other" && *r == report(1)));
    assert!(recorded_keys(&proxy, "other").is_empty());
    assert_eq!(recorded_keys(&proxy, "default").len(), 1);
    assert_eq!(
        std::fs::read(proxy.data_dir().join("state.json")).unwrap(),
        state
    );
    assert_eq!(
        std::fs::read(set_dir(&proxy, "other").join("targets.json")).unwrap(),
        targets
    );
    // The mode is still the same: this request is stored.
    client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(recorded_keys(&proxy, "default").len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_files_are_counted_and_removed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let broken = set_dir(&proxy, "default")
        .join("responses")
        .join(format!("{}.json", "a".repeat(64)));
    std::fs::write(&broken, "not json").unwrap();
    assert_eq!(list_counts(&proxy), (2, 0, 1));

    assert_eq!(clear(&proxy, "default"), (report(2), 0, (0, 0, 0)));
    assert!(!broken.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_removed_is_reported_and_the_rest_goes() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    // A directory with the name of a file cannot be removed as a file.
    let stuck = set_dir(&proxy, "default")
        .join("responses")
        .join(format!("{}.json", "b".repeat(64)));
    std::fs::create_dir_all(&stuck).unwrap();

    let (report, _, after) = clear(&proxy, "default");
    assert_eq!((report.removed, report.remaining), (1, 1));
    assert!(report.reason.is_some());
    assert_eq!(after, (1, 0, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_set_that_does_not_exist_is_only_a_warning() {
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .handle
        .send(Command::ClearResponses { set: "nope".into() })
        .unwrap();
    // The first thing the core says is the warning; the list asked for after it
    // shows nothing else came in between.
    proxy.handle.send(Command::ListSets).unwrap();
    let warned = std::cell::Cell::new(false);
    proxy.wait_for(|e| {
        assert!(!matches!(e, Event::ResponsesCleared { .. }));
        if matches!(e, Event::Warning { kind, .. } if *kind == WarningKind::CommandFailed) {
            warned.set(true);
        }
        matches!(e, Event::SetsListed { .. })
    });
    assert!(warned.get());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_comes_back_after_a_restart() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    clear(&proxy, "default");
    let TestProxy { handle, dir } = proxy;
    handle.shutdown();

    let data = dir.path().join("data");
    let again = TestProxy::start_with(Mode::Record, |config| config.data_dir = data.clone());
    assert_eq!(list_counts(&again), (0, 0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_in_flight_ends_well() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let url = upstream.url("/slow");
    let pending = tokio::spawn(async move { client.get(url).send().await.unwrap() });
    tokio::time::sleep(Duration::from_millis(100)).await;
    clear(&proxy, "default");
    assert_eq!(pending.await.unwrap().text().await.unwrap(), "slow");
}

#[tokio::test(flavor = "multi_thread")]
async fn five_hundred_responses_are_cleared_in_under_two_seconds() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let key = recorded_keys(&proxy, "default")[0].clone();
    let dir = set_dir(&proxy, "default").join("responses");
    let text = std::fs::read_to_string(dir.join(format!("{key}.json"))).unwrap();
    for n in 1..500 {
        let other = format!("{n:064x}");
        std::fs::write(
            dir.join(format!("{other}.json")),
            text.replace(&key, &other),
        )
        .unwrap();
    }

    let start = Instant::now();
    let (report, listed, _) = clear(&proxy, "default");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    assert_eq!((report.removed, listed), (500, 0));
}
