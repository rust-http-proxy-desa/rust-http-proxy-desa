mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Event, Source};
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn with_network_the_real_response_is_returned_and_nothing_is_written() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::CacheFallback);
    let client = proxy.client();

    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["x-upstream"], "yes");
    assert!(!response.headers().contains_key("x-proxy-cache"));
    assert_eq!(upstream.hits(), 1);
    assert!(
        proxy.stored_files().is_empty(),
        "fallback mode must not record"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn network_down_serves_the_stored_response() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let real = client
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();

    proxy.set_mode(Mode::CacheFallback);
    upstream.stop().await;
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["x-proxy-cache"], "HIT");
    assert_eq!(response.bytes().await.unwrap(), real);

    let Event::Traffic(entry) = proxy.wait_for(
        |e| matches!(e, Event::Traffic(t) if t.mode == Mode::CacheFallback && t.source == Source::Cache),
    ) else {
        unreachable!()
    };
    assert_eq!(entry.status, Some(200));
}

#[tokio::test(flavor = "multi_thread")]
async fn network_down_without_a_stored_response_is_a_clear_502() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::CacheFallback);
    let client = proxy.client();
    let url = upstream.url("/json");
    upstream.stop().await;

    let response = client.get(url).send().await.unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(response.headers()["x-proxy-cache"], "ERROR");
    let text = response.text().await.unwrap();
    assert!(text.contains("network request failed"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_error_status_is_not_confused_with_a_network_failure() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    // The server answers 404 for /missing; with network up the real 404 wins.
    proxy.set_mode(Mode::CacheFallback);
    let response = client.get(upstream.url("/missing")).send().await.unwrap();
    assert_eq!(response.status(), 404);
    assert!(!response.headers().contains_key("x-proxy-cache"));
}
