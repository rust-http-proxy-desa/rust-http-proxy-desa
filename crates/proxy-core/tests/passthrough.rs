mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Event, Source};
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_returns_the_real_response_and_never_touches_the_cache() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    let before = proxy.stored_files();
    assert_eq!(before.len(), 1);

    proxy.set_mode(Mode::Passthrough);
    let hits_before = upstream.hits();
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.headers()["x-upstream"], "yes");
    assert!(!response.headers().contains_key("x-proxy-cache"));
    assert_eq!(
        upstream.hits(),
        hits_before + 1,
        "the request reached the network"
    );

    // A new URL is forwarded but not recorded either.
    client.get(upstream.url("/other")).send().await.unwrap();
    let mut after = proxy.stored_files();
    let mut before = before;
    before.sort();
    after.sort();
    assert_eq!(after, before, "the contents of the cache did not change");

    let Event::Traffic(entry) =
        proxy.wait_for(|e| matches!(e, Event::Traffic(t) if t.mode == Mode::Passthrough))
    else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Network);
}

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_ignores_stored_responses_and_overrides_when_the_network_is_down() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();

    proxy.set_mode(Mode::Passthrough);
    let url = upstream.url("/json");
    upstream.stop().await;
    let response = client.get(url).send().await.unwrap();
    assert_eq!(
        response.status(),
        502,
        "a stored copy is not used in passthrough"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_does_not_even_create_files() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    client.get(upstream.url("/cookie")).send().await.unwrap();
    assert!(proxy.stored_files().is_empty());
}
