//! A relative request is completed with the address of its target
//! (specs/002-upstream-targets, user story 1).

mod common;

use common::{spawn_upstream, targets_json, FakeUpstream, TestProxy};
use proxy_core::api::{Event, Source};
use proxy_core::Mode;

/// Points the default set at `upstream` with a single root target.
fn root_target(proxy: &TestProxy, upstream: &FakeUpstream) {
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}", upstream.addr))]),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_records_and_replays_without_network() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    let url = format!("{}/json?page=1", proxy.base_url());

    let real = client.get(&url).send().await.unwrap();
    assert_eq!(real.status(), 200);
    assert_eq!(real.headers()["x-upstream"], "yes");
    let real_type = real.headers()["content-type"].clone();
    let real_body = real.bytes().await.unwrap();
    assert_eq!(upstream.hits(), 1);

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);

    let replayed = client.get(&url).send().await.unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(replayed.headers()["content-type"], real_type);
    assert_eq!(replayed.headers()["x-proxy-cache"], "HIT");
    assert_eq!(replayed.bytes().await.unwrap(), real_body);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_stored_url_is_the_real_address_and_the_classic_mode_shares_it() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    let through_target = proxy
        .plain_client()
        .get(format!("{}/json?page=1", proxy.base_url()))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();

    let stored: Vec<String> = proxy
        .stored_files()
        .into_iter()
        .filter(|(path, _)| path.components().any(|c| c.as_os_str() == "responses"))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(stored.len(), 1);
    let json: serde_json::Value = serde_json::from_str(&stored[0]).unwrap();
    assert_eq!(json["request"]["url"], upstream.url("/json?page=1"));

    // The same resource asked the classic way finds the same stored response.
    proxy.set_mode(Mode::ReplayOnly);
    let classic = proxy
        .client()
        .get(upstream.url("/json?page=1"))
        .send()
        .await
        .unwrap();
    assert_eq!(classic.status(), 200);
    assert_eq!(classic.headers()["x-proxy-cache"], "HIT");
    assert_eq!(classic.bytes().await.unwrap(), through_target);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_response_recorded_the_classic_way_is_replayed_through_a_target() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();

    proxy.set_mode(Mode::ReplayOnly);
    let replayed = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(replayed.headers()["x-proxy-cache"], "HIT");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_base_path_of_the_target_goes_before_the_requested_path() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}/api/v2", upstream.addr))]),
    );

    let response = proxy
        .plain_client()
        .get(format!("{}/users?page=2", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(*upstream.last_uri.lock().unwrap(), "/api/v2/users?page=2");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_method_and_the_body_reach_the_server() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .post(format!("{}/echo?x=1", proxy.base_url()))
        .body("hello")
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "POST /echo?x=1 body=hello");
    assert_eq!(*upstream.last_method.lock().unwrap(), "POST");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_receives_its_own_host_header() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let headers = upstream.last_headers.lock().unwrap().clone();
    let host = headers
        .iter()
        .find(|(name, _)| name == "host")
        .map(|(_, value)| value.clone())
        .expect("the server received a Host header");
    assert_eq!(host, upstream.addr.to_string());
    assert_ne!(host, format!("127.0.0.1:{}", proxy.port()));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_targets_a_relative_request_gets_a_404_no_target_and_touches_nothing() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);

    let response = proxy
        .plain_client()
        .get(format!("{}/users", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["x-proxy-cache"], "NO-TARGET");
    let text = response.text().await.unwrap();
    assert!(text.contains("default"), "names the set: {text}");
    assert!(text.contains("target"), "explains what is missing: {text}");
    assert_eq!(upstream.hits(), 0);
    assert!(proxy.stored_files().is_empty(), "nothing is stored");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_with_no_target_is_the_same_error_in_every_mode() {
    let proxy = TestProxy::start(Mode::Record);
    for mode in [
        Mode::Record,
        Mode::ReplayOnly,
        Mode::CacheFallback,
        Mode::Passthrough,
    ] {
        proxy.set_mode(mode);
        let response = proxy
            .plain_client()
            .get(format!("{}/x", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{mode:?}");
        assert_eq!(response.headers()["x-proxy-cache"], "NO-TARGET", "{mode:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn traffic_shows_the_real_address_of_a_routed_request() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(format!("{}/json?page=1", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.url, upstream.url("/json?page=1"));
    assert_eq!(entry.source, Source::Network);
    assert_eq!(entry.status, Some(200));
    assert!(entry.key.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn traffic_reports_a_missing_target_as_an_error_without_a_key() {
    let proxy = TestProxy::start(Mode::Record);

    proxy
        .plain_client()
        .get(format!("{}/nowhere", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.url, "/nowhere");
    assert_eq!(entry.source, Source::Error);
    assert_eq!(entry.status, Some(404));
    assert_eq!(entry.key, None);
}
