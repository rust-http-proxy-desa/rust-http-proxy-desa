mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Event, Source};
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn recorded_responses_are_replayed_identically_without_network() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    let real = client
        .get(upstream.url("/json?page=1"))
        .send()
        .await
        .unwrap();
    assert_eq!(real.status(), 200);
    let real_type = real.headers()["content-type"].clone();
    let real_body = real.bytes().await.unwrap();

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);

    let replayed = client
        .get(upstream.url("/json?page=1"))
        .send()
        .await
        .unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(replayed.headers()["content-type"], real_type);
    assert_eq!(replayed.headers()["x-proxy-cache"], "HIT");
    assert_eq!(replayed.bytes().await.unwrap(), real_body);
}

#[tokio::test(flavor = "multi_thread")]
async fn replay_without_a_stored_response_is_504_miss_and_never_touches_the_network() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::ReplayOnly);
    let client = proxy.client();

    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.status(), 504);
    assert_eq!(response.headers()["x-proxy-cache"], "MISS");
    let text = response.text().await.unwrap();
    assert!(text.contains("no cached response"), "{text}");
    assert_eq!(upstream.hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn different_query_or_body_are_different_requests() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    let a = client
        .post(upstream.url("/echo?x=1"))
        .body("one")
        .send()
        .await
        .unwrap();
    let a = a.text().await.unwrap();
    let b = client
        .post(upstream.url("/echo?x=1"))
        .body("two")
        .send()
        .await
        .unwrap();
    let b = b.text().await.unwrap();
    assert_ne!(a, b);

    proxy.set_mode(Mode::ReplayOnly);
    let again = client
        .post(upstream.url("/echo?x=1"))
        .body("two")
        .send()
        .await
        .unwrap();
    assert_eq!(again.text().await.unwrap(), b);
    let other = client
        .post(upstream.url("/echo?x=2"))
        .body("two")
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 504);
}

#[tokio::test(flavor = "multi_thread")]
async fn headers_do_not_take_part_in_the_identity() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .get(upstream.url("/json"))
        .header("accept-language", "es")
        .send()
        .await
        .unwrap();
    proxy.set_mode(Mode::ReplayOnly);
    let response = client
        .get(upstream.url("/json"))
        .header("accept-language", "en")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_bodies_status_codes_and_redirects_survive_the_round_trip() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let binary = client
        .get(upstream.url("/binary"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let missing = client.get(upstream.url("/missing")).send().await.unwrap();
    assert_eq!(missing.status(), 404);
    let redirect = client.get(upstream.url("/redirect")).send().await.unwrap();
    assert_eq!(redirect.status(), 302);

    proxy.set_mode(Mode::ReplayOnly);
    let replay = client.get(upstream.url("/binary")).send().await.unwrap();
    assert_eq!(replay.bytes().await.unwrap(), binary);
    assert_eq!(
        client
            .get(upstream.url("/missing"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let redirect = client.get(upstream.url("/redirect")).send().await.unwrap();
    assert_eq!(redirect.status(), 302);
    assert_eq!(redirect.headers()["location"], "/json");
}

#[tokio::test(flavor = "multi_thread")]
async fn traffic_events_report_the_source() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Network);
    assert_eq!(entry.mode, Mode::Record);
    assert_eq!(entry.status, Some(200));

    proxy.set_mode(Mode::ReplayOnly);
    client.get(upstream.url("/json")).send().await.unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Cache);
    client.get(upstream.url("/other")).send().await.unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Error);
    assert_eq!(entry.status, Some(504));
}

#[tokio::test(flavor = "multi_thread")]
async fn network_failure_in_record_mode_is_a_clear_502() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let url = upstream.url("/json");
    upstream.stop().await;
    let response = client.get(url).send().await.unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(response.headers()["x-proxy-cache"], "ERROR");
}
