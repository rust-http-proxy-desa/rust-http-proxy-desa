//! Rules inherited from spec 001 keep working through targets
//! (specs/002-upstream-targets, FR-003, FR-011, FR-013).

mod common;

use common::{spawn_upstream, targets_json, FakeUpstream, TestProxy};
use proxy_core::Mode;

fn root_target(proxy: &TestProxy, upstream: &FakeUpstream) {
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}", upstream.addr))]),
    );
}

/// Stored responses and edits (not `targets.json`).
fn stored_responses(proxy: &TestProxy) -> Vec<(std::path::PathBuf, String)> {
    proxy
        .stored_files()
        .into_iter()
        .filter(|(path, _)| {
            path.components()
                .any(|c| c.as_os_str() == "responses" || c.as_os_str() == "overrides")
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn credentials_are_forwarded_and_the_response_is_stored_without_them() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .header("cookie", "sid=abc")
        .header("authorization", "Bearer top-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let seen = upstream.last_headers.lock().unwrap().clone();
    assert!(seen.iter().any(|(n, v)| n == "cookie" && v == "sid=abc"));
    assert!(seen.iter().any(|(n, _)| n == "authorization"));

    assert_eq!(stored_responses(&proxy).len(), 1, "the response was stored");
    for (path, text) in proxy.stored_files() {
        assert!(!text.contains("top-secret"), "{}", path.display());
        assert!(!text.contains("sid=abc"), "{}", path.display());
    }

    // The same request without credentials gets the stored response, and the
    // server is not asked again.
    proxy.set_mode(Mode::ReplayOnly);
    let hit = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(hit.status(), 200);
    assert_eq!(hit.headers()["x-proxy-cache"], "HIT");
    assert_eq!(upstream.hits(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn set_cookie_is_never_stored_nor_replayed_through_a_target() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    let url = format!("{}/cookie", proxy.base_url());

    let real = client.get(&url).send().await.unwrap();
    assert!(real.headers().contains_key("set-cookie"));

    let stored = stored_responses(&proxy);
    assert_eq!(stored.len(), 1);
    for (path, text) in &stored {
        let lower = text.to_lowercase();
        assert!(!text.contains("SECRET-SESSION"), "{}", path.display());
        assert!(!lower.contains("\"set-cookie\""), "{}", path.display());
    }

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    let replayed = client.get(&url).send().await.unwrap();
    assert_eq!(replayed.status(), 200);
    assert!(!replayed.headers().contains_key("set-cookie"));
}

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_through_a_target_does_not_touch_the_cache() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(!response.headers().contains_key("x-proxy-cache"));
    assert!(stored_responses(&proxy).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cache_fallback_through_a_target_uses_the_network_and_then_the_cache() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());
    client.get(&url).send().await.unwrap();

    proxy.set_mode(Mode::CacheFallback);
    let live = client.get(&url).send().await.unwrap();
    assert_eq!(live.status(), 200);
    assert!(
        !live.headers().contains_key("x-proxy-cache"),
        "the network answered"
    );

    upstream.stop().await;
    let fallback = client.get(&url).send().await.unwrap();
    assert_eq!(fallback.status(), 200);
    assert_eq!(fallback.headers()["x-proxy-cache"], "HIT");

    let unseen = client
        .get(format!("{}/never-recorded", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(unseen.status(), 502);
    assert_eq!(unseen.headers()["x-proxy-cache"], "ERROR");
}

#[tokio::test(flavor = "multi_thread")]
async fn replay_without_a_stored_response_is_still_a_504_miss_through_a_target() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::ReplayOnly);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 504);
    assert_eq!(response.headers()["x-proxy-cache"], "MISS");
    assert_eq!(upstream.hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_targets_json_by_hand_applies_to_the_next_request() {
    let first = spawn_upstream().await;
    let second = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());

    root_target(&proxy, &first);
    client.get(&url).send().await.unwrap();
    assert_eq!((first.hits(), second.hits()), (1, 0));

    root_target(&proxy, &second);
    client.get(&url).send().await.unwrap();
    assert_eq!((first.hits(), second.hits()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_classic_way_is_unaffected_by_the_presence_of_targets() {
    let configured = spawn_upstream().await;
    let other = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &configured);

    let response = proxy.client().get(other.url("/json")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!((configured.hits(), other.hits()), (0, 1));
}
