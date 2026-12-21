//! A resend inherits the certificate exception only for the server it came
//! from (specs/003-json-body-editor, FR-023 and FR-024).
//!
//! The proxy does not trust the CA of the test servers, so they play the part
//! of self-signed servers.

mod common;

use bytes::Bytes;
use common::{spawn_tls_upstream, spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, Source, TrafficEntry};
use proxy_core::resend::{ResendBody, ResendRequest};
use proxy_core::targets::Target;
use proxy_core::Mode;

fn request(from: u64, url: &str) -> ResendRequest {
    ResendRequest {
        from,
        method: "GET".into(),
        url: url.into(),
        headers: Vec::new(),
        body: ResendBody::Original(Bytes::new()),
    }
}

fn next_entry(proxy: &TestProxy) -> TrafficEntry {
    match proxy.wait_for(|e| matches!(e, Event::Traffic(_))) {
        Event::Traffic(entry) => entry,
        _ => unreachable!(),
    }
}

/// A root target at `address` that does not verify the certificate.
fn trust_without_checking(proxy: &TestProxy, address: &str) {
    proxy
        .handle
        .send(Command::SaveTarget {
            original_prefix: None,
            target: Target {
                prefix: "/".into(),
                address: address.into(),
                verify_tls: false,
            },
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }));
}

/// Makes a request through the target and returns its entry (number 1 in a fresh core).
async fn through_the_target(proxy: &TestProxy) -> TrafficEntry {
    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    next_entry(proxy)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_exception_is_inherited_by_the_same_server() {
    let (upstream, _ca) = spawn_tls_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    trust_without_checking(&proxy, &format!("https://{}", upstream.addr));
    let first = through_the_target(&proxy).await;

    let resent = proxy.resend_and_collect(request(first.id, &upstream.url("/other")));
    assert_eq!(resent.entry.status, Some(200));
    assert_eq!(resent.entry.source, Source::Network);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_server_is_verified_normally() {
    let (upstream, _ca) = spawn_tls_upstream().await;
    let (other, _other_ca) = spawn_tls_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    trust_without_checking(&proxy, &format!("https://{}", upstream.addr));
    let first = through_the_target(&proxy).await;

    // Another port is another server, even on the same machine.
    let resent = proxy.resend_and_collect(request(first.id, &other.url("/json")));
    assert_eq!(resent.entry.status, Some(502));
    assert_eq!(resent.entry.source, Source::Error);
    let shown = proxy.exchange(resent.id).unwrap();
    let text = String::from_utf8_lossy(&shown.response.body).to_lowercase();
    assert!(text.contains("certificate"), "{text}");
    assert!(
        !text.contains("target"),
        "it is not a target: no advice to edit one: {text}"
    );
    assert_eq!(other.hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_entry_verifies_normally() {
    let (upstream, _ca) = spawn_tls_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    trust_without_checking(&proxy, &format!("https://{}", upstream.addr));
    let first = through_the_target(&proxy).await;

    let resent = proxy.resend_and_collect(request(first.id + 1000, &upstream.url("/json")));
    assert_eq!(resent.entry.status, Some(502));
    assert_eq!(resent.entry.source, Source::Error);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_classic_use_never_gets_the_exception() {
    let (secure, _ca) = spawn_tls_upstream().await;
    let plain = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.client().get(plain.url("/json")).send().await.unwrap();
    let first = next_entry(&proxy);
    assert!(proxy.exchange(first.id).unwrap().verify_tls);

    let resent = proxy.resend_and_collect(request(first.id, &secure.url("/json")));
    assert_eq!(resent.entry.status, Some(502));
    assert_eq!(resent.entry.source, Source::Error);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_network_failure_is_an_entry_not_a_rejection() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let first = next_entry(&proxy);
    upstream.stop().await;

    // `resend_and_collect` fails the test if the resend is refused.
    let resent = proxy.resend_and_collect(request(first.id, &upstream.url("/json")));
    assert_eq!(resent.from, first.id);
    assert_eq!(resent.entry.source, Source::Error);
    assert_eq!(resent.entry.status, Some(502));
}
