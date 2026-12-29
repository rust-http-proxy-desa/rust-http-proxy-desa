//! The "selective" mode: only the marked endpoints are answered from the cache
//! (specs/011-selective-cache-mode).

mod common;

use common::{next_entry, simulate, spawn_upstream, targets_json, FakeUpstream, TestProxy};
use proxy_core::api::{Command, Event, SaveOutcome, Source, TrafficEntry, WarningKind};
use proxy_core::endpoints::Endpoint;
use proxy_core::simulation::Fault;
use proxy_core::Mode;

/// What the app got.
struct Got {
    status: u16,
    body: Vec<u8>,
}

async fn send(proxy: &TestProxy, request: reqwest::RequestBuilder) -> (Got, TrafficEntry) {
    let response = request.send().await.unwrap();
    let got = Got {
        status: response.status().as_u16(),
        body: response.bytes().await.unwrap().to_vec(),
    };
    (got, next_entry(proxy))
}

async fn get(proxy: &TestProxy, url: &str) -> (Got, TrafficEntry) {
    send(proxy, proxy.client().get(url)).await
}

async fn started() -> (TestProxy, FakeUpstream) {
    let upstream = spawn_upstream().await;
    (TestProxy::start(Mode::Selective), upstream)
}

fn mark(proxy: &TestProxy, method: &str, url: &str, marked: bool) {
    let endpoint = Endpoint::of(method, url).unwrap();
    proxy
        .handle
        .send(Command::SetEndpoint { endpoint, marked })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::EndpointsListed { .. }));
}

/// The stored responses and edits on disk.
fn saved(proxy: &TestProxy) -> Vec<(std::path::PathBuf, String)> {
    proxy
        .stored_files()
        .into_iter()
        .filter(|(path, _)| {
            path.parent()
                .is_some_and(|p| p.ends_with("responses") || p.ends_with("overrides"))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_marked_endpoint_is_stored_once_and_then_served() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    mark(&proxy, "GET", &url, true);

    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(
        (got.body.as_slice(), entry.save),
        (&b"v1"[..], SaveOutcome::Stored)
    );

    upstream.set_dynamic(200, &[], b"v2");
    let before = upstream.hits();
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body, b"v1");
    assert_eq!(entry.source, Source::Cache);
    assert_eq!(entry.save, SaveOutcome::AlreadyStored);
    assert_eq!(upstream.hits(), before);

    // Another variant of the same endpoint has its own copy.
    let other = format!("{url}?page=2");
    let (got, entry) = get(&proxy, &other).await;
    assert_eq!(
        (got.body.as_slice(), entry.save),
        (&b"v2"[..], SaveOutcome::Stored)
    );
    assert_eq!(saved(&proxy).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unmarked_endpoint_always_goes_to_the_server_and_touches_nothing() {
    let (proxy, mut upstream) = started().await;
    let url = upstream.url("/dynamic");
    mark(&proxy, "GET", &url, true);
    get(&proxy, &url).await;
    mark(&proxy, "GET", &url, false);
    let files = saved(&proxy);

    upstream.set_dynamic(200, &[], b"v2");
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body, b"v2");
    assert_eq!(entry.source, Source::Network);
    assert_eq!(entry.save, SaveOutcome::NotMarked);
    assert_eq!(saved(&proxy), files);

    // Marking again takes effect on the next request.
    mark(&proxy, "GET", &url, true);
    assert_eq!(get(&proxy, &url).await.0.body, b"v1");
    mark(&proxy, "GET", &url, false);

    upstream.stop().await;
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.status, 502);
    assert_eq!(entry.save, SaveOutcome::NotMarked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_marked_endpoint_with_nothing_saved_and_no_network_stores_nothing() {
    let (proxy, mut upstream) = started().await;
    let url = upstream.url("/dynamic");
    mark(&proxy, "GET", &url, true);
    upstream.stop().await;

    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.status, 502);
    assert_eq!(entry.source, Source::Error);
    assert!(saved(&proxy).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_file_of_marks_means_nothing_is_marked() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    std::fs::write(
        proxy.data_dir().join("sets/default/endpoints.json"),
        "broken",
    )
    .unwrap();

    proxy.client().get(&url).send().await.unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptEndpoints,
                ..
            }
        )
    });
    assert_eq!(next_entry(&proxy).save, SaveOutcome::NotMarked);
    assert!(saved(&proxy).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_simulated_fault_does_not_serve_the_copy() {
    let (proxy, upstream) = started().await;
    proxy.write_targets("default", &targets_json(&[("/api", &upstream.url(""))]));
    let url = format!("{}/api/dynamic", proxy.base_url());
    mark(&proxy, "GET", &upstream.url("/dynamic"), true);
    let (_, entry) = send(&proxy, proxy.plain_client().get(&url)).await;
    assert_eq!(entry.save, SaveOutcome::Stored, "{}", entry.url);

    simulate(&proxy, "/api", 0, Some(Fault::ServerError));
    let (got, entry) = send(&proxy, proxy.plain_client().get(&url)).await;
    assert_eq!(got.status, 500);
    assert_eq!(entry.save, SaveOutcome::NotRecording);

    simulate(&proxy, "/api", 0, Some(Fault::NoNetwork));
    assert!(proxy.plain_client().get(&url).send().await.is_err());
    assert_eq!(next_entry(&proxy).save, SaveOutcome::NotRecording);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_marks_change_nothing_in_the_other_modes() {
    for mode in Mode::ALL.into_iter().filter(|m| *m != Mode::Selective) {
        let mut outcomes = Vec::new();
        for marked in [false, true] {
            let upstream = spawn_upstream().await;
            let proxy = TestProxy::start(mode);
            let url = upstream.url("/dynamic");
            if marked {
                mark(&proxy, "GET", &url, true);
            }
            let first = get(&proxy, &url).await.1;
            let second = get(&proxy, &url).await.1;
            outcomes.push([(first.source, first.save), (second.source, second.save)]);
        }
        assert_eq!(outcomes[0], outcomes[1], "{mode}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_of_marks_holds_no_secret() {
    let (proxy, upstream) = started().await;
    let url = format!("{}?token=CANARY-QUERY", upstream.url("/dynamic"));
    mark(&proxy, "GET", &url, true);
    let request = proxy
        .client()
        .get(&url)
        .header("cookie", "s=CANARY-COOKIE")
        .header("authorization", "Bearer CANARY-AUTH");
    send(&proxy, request).await;

    let text =
        std::fs::read_to_string(proxy.data_dir().join("sets/default/endpoints.json")).unwrap();
    assert!(!text.contains("CANARY"), "{text}");
}
