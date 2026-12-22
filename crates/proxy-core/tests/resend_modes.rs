//! A resend follows the active mode exactly like the same request from the
//! app (specs/003-json-body-editor, FR-019 and SC-014).

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use bytes::Bytes;
use common::{spawn_upstream, FakeUpstream, TestProxy};
use proxy_core::api::{Command, Event, SaveOutcome, Source, TrafficEntry};
use proxy_core::inspector::Exchange;
use proxy_core::resend::{ResendBody, ResendRequest};
use proxy_core::store::ResponseData;
use proxy_core::Mode;

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

fn next_entry(proxy: &TestProxy) -> TrafficEntry {
    match proxy.wait_for(|e| matches!(e, Event::Traffic(_))) {
        Event::Traffic(entry) => entry,
        _ => unreachable!(),
    }
}

/// An app's request through the proxy; returns its traffic entry.
async fn from_the_app(proxy: &TestProxy, upstream: &FakeUpstream, body: &str) -> TrafficEntry {
    proxy
        .client()
        .post(upstream.url("/items"))
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    next_entry(proxy)
}

/// The same request, as the resend form would send it.
fn the_same(from: &Exchange, url: &str) -> ResendRequest {
    ResendRequest {
        from: from.id,
        method: from.method.clone(),
        url: url.to_string(),
        headers: vec![pair("content-type", "application/json")],
        body: ResendBody::Original(Bytes::copy_from_slice(&from.request.body)),
    }
}

/// Files of the cache by kind: `responses` or `overrides`.
fn files(proxy: &TestProxy, kind: &str) -> BTreeSet<PathBuf> {
    proxy
        .stored_files()
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.components().any(|c| c.as_os_str() == kind))
        .collect()
}

fn cache_header(exchange: &Exchange) -> Option<&str> {
    exchange
        .response
        .headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("x-proxy-cache"))
        .map(|(_, v)| v.as_str())
}

fn edit(proxy: &TestProxy, from: &Exchange, body: &str) {
    let edition = from
        .to_stored(ResponseData::from_parts(
            200,
            vec![pair("content-type", "text/plain")],
            body.as_bytes(),
        ))
        .expect("the entry has a key");
    proxy
        .handle
        .send(Command::SaveOverride {
            key: edition.key.clone(),
            response: Box::new(edition),
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn record_serves_the_stored_response_when_only_a_header_changed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let entry = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
    let original = proxy.exchange(entry.id).unwrap();
    assert_eq!(files(&proxy, "responses").len(), 1);
    let hits = upstream.hits();

    let mut request = the_same(&original, &upstream.url("/items"));
    request.headers.push(pair("x-try", "2"));
    let resent = proxy.resend_and_collect(request);
    // Same method, address and body: the stored response answers, and the
    // server is not asked (spec 004; use Passthrough to reach it).
    assert_eq!(resent.entry.source, Source::Cache);
    assert_eq!(resent.entry.save, SaveOutcome::AlreadyStored);
    assert_eq!(resent.entry.key, entry.key);
    assert_eq!(files(&proxy, "responses").len(), 1);
    assert_eq!(upstream.hits(), hits);
}

#[tokio::test(flavor = "multi_thread")]
async fn record_stores_another_response_when_the_body_changed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let entry = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
    let original = proxy.exchange(entry.id).unwrap();

    let mut request = the_same(&original, &upstream.url("/items"));
    request.body = ResendBody::Edited(r#"{"a":2}"#.into());
    let resent = proxy.resend_and_collect(request);
    assert_eq!(files(&proxy, "responses").len(), 2);
    assert_eq!(resent.entry.save, SaveOutcome::Stored);
    assert_ne!(resent.entry.key, entry.key, "another body, another request");
}

#[tokio::test(flavor = "multi_thread")]
async fn record_keeps_an_existing_edition_and_it_still_wins_later() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let entry = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
    let original = proxy.exchange(entry.id).unwrap();
    edit(&proxy, &original, "edited");
    assert_eq!(files(&proxy, "overrides").len(), 1);

    let hits = upstream.hits();

    let mut request = the_same(&original, &upstream.url("/items"));
    request.headers.push(pair("x-try", "2"));
    let resent = proxy.resend_and_collect(request.clone());
    assert_eq!(resent.entry.source, Source::Override);
    assert_eq!(upstream.hits(), hits, "the edition answers, not the server");
    assert_eq!(files(&proxy, "overrides").len(), 1, "the edition stays");

    proxy.set_mode(Mode::ReplayOnly);
    let again = proxy.resend_and_collect(request);
    assert_eq!(again.entry.source, Source::Override);
    let shown = proxy.exchange(again.id).unwrap();
    assert_eq!(&shown.response.body[..], b"edited");
}

#[tokio::test(flavor = "multi_thread")]
async fn replay_only_answers_from_the_cache_and_never_reaches_the_network() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let entry = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
    let original = proxy.exchange(entry.id).unwrap();
    proxy.set_mode(Mode::ReplayOnly);
    let hits = upstream.hits();

    // Something never stored: a miss, without touching the network.
    let mut unknown = the_same(&original, &upstream.url("/items"));
    unknown.body = ResendBody::Edited(r#"{"never":"seen"}"#.into());
    let miss = proxy.resend_and_collect(unknown);
    assert_eq!(miss.entry.source, Source::Error);
    assert_eq!(miss.entry.status, Some(504));
    let shown = proxy.exchange(miss.id).unwrap();
    assert_eq!(cache_header(&shown), Some("MISS"));
    assert_eq!(upstream.hits(), hits);

    // Something stored: a hit.
    let hit = proxy.resend_and_collect(the_same(&original, &upstream.url("/items")));
    assert_eq!(hit.entry.source, Source::Cache);
    assert_eq!(cache_header(&proxy.exchange(hit.id).unwrap()), Some("HIT"));
    assert_eq!(upstream.hits(), hits);

    // Something edited: the edition.
    edit(&proxy, &original, "edited");
    let edited = proxy.resend_and_collect(the_same(&original, &upstream.url("/items")));
    assert_eq!(edited.entry.source, Source::Override);
    assert_eq!(upstream.hits(), hits);
}

#[tokio::test(flavor = "multi_thread")]
async fn cache_fallback_uses_the_cache_when_the_network_fails() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let entry = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
    let original = proxy.exchange(entry.id).unwrap();
    proxy.set_mode(Mode::CacheFallback);
    upstream.stop().await;

    let stored = proxy.resend_and_collect(the_same(&original, &upstream.url("/items")));
    assert_eq!(stored.entry.source, Source::Cache);

    let mut unknown = the_same(&original, &upstream.url("/items"));
    unknown.body = ResendBody::Edited("never stored".into());
    let failed = proxy.resend_and_collect(unknown);
    assert_eq!(failed.entry.source, Source::Error);
    assert_eq!(failed.entry.status, Some(502));
}

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_goes_to_the_network_and_stores_nothing() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let entry = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
    let original = proxy.exchange(entry.id).unwrap();
    proxy.set_mode(Mode::Passthrough);
    let hits = upstream.hits();
    let before: BTreeSet<_> = proxy.stored_files().into_iter().map(|(p, _)| p).collect();

    let resent = proxy.resend_and_collect(the_same(&original, &upstream.url("/items")));
    assert_eq!(resent.entry.source, Source::Network);
    assert_eq!(upstream.hits(), hits + 1);
    let after: BTreeSet<_> = proxy.stored_files().into_iter().map(|(p, _)| p).collect();
    assert_eq!(before, after);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resend_behaves_like_the_same_request_from_the_app() {
    for mode in Mode::ALL {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start(Mode::Record);
        // Something to be found in the modes that read the cache.
        from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
        proxy.set_mode(mode);

        let app = from_the_app(&proxy, &upstream, r#"{"a":1}"#).await;
        let app_exchange = proxy.exchange(app.id).unwrap();
        let files_after_the_app: BTreeSet<_> =
            proxy.stored_files().into_iter().map(|(p, _)| p).collect();

        let resent = proxy.resend_and_collect(the_same(&app_exchange, &upstream.url("/items")));
        let resent_exchange = proxy.exchange(resent.id).unwrap();
        let files_after_the_resend: BTreeSet<_> =
            proxy.stored_files().into_iter().map(|(p, _)| p).collect();

        assert_eq!(resent.entry.source, app.source, "{mode:?}");
        assert_eq!(resent.entry.status, app.status, "{mode:?}");
        assert_eq!(resent.entry.mode, app.mode, "{mode:?}");
        assert_eq!(resent.entry.save, app.save, "{mode:?}");
        assert_eq!(resent.entry.key, app.key, "{mode:?}");
        assert_eq!(
            resent_exchange.response.body, app_exchange.response.body,
            "{mode:?}"
        );
        assert_eq!(files_after_the_resend, files_after_the_app, "{mode:?}");
    }
}
