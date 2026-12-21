//! Editing the response of a traffic entry: the helpers of the core that let a
//! client build an edition from what the inspector remembers.

mod common;

use bytes::Bytes;
use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, Source, TrafficEntry};
use proxy_core::inspector::{EditableHeaders, Exchange, Message};
use proxy_core::key::sha256_hex;
use proxy_core::store::{ResponseData, SCHEMA_VERSION};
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

fn exchange_of(proxy: &TestProxy, id: u64) -> Exchange {
    proxy.handle.send(Command::GetExchange(id)).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::ExchangeDetail { id: got, .. } if *got == id)) {
        Event::ExchangeDetail { exchange, .. } => *exchange.expect("kept"),
        _ => unreachable!(),
    }
}

/// Saves `edition` as an edit and waits until the core confirms it.
fn save(proxy: &TestProxy, edition: proxy_core::store::StoredResponse) {
    proxy
        .handle
        .send(Command::SaveOverride {
            key: edition.key.clone(),
            response: Box::new(edition),
        })
        .unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::ResponseDetail {
                edited: Some(_),
                ..
            }
        )
    });
}

#[test]
fn the_headers_that_cannot_be_edited_are_left_out_and_named() {
    let headers = [
        pair("Content-Type", "application/json"),
        pair("Set-Cookie", "sid=SECRET"),
        pair("X-Proxy-Cache", "HIT"),
        pair("ETag", "\"abc\""),
        pair("set-cookie2", "x=y"),
    ];
    let message = Message::from_response(&headers, &Bytes::new());
    let EditableHeaders { kept, omitted } = message.editable_headers();
    assert_eq!(
        kept,
        vec![
            pair("Content-Type", "application/json"),
            pair("ETag", "\"abc\"")
        ]
    );
    assert_eq!(omitted, vec!["Set-Cookie", "X-Proxy-Cache", "set-cookie2"]);
    assert!(
        !format!("{kept:?}").contains("SECRET"),
        "no secret reaches the editable headers"
    );
}

#[test]
fn the_secret_headers_of_a_request_are_left_out_too() {
    let mut headers = hyper::header::HeaderMap::new();
    headers.insert("authorization", "Bearer abc".parse().unwrap());
    headers.insert("x-app", "demo".parse().unwrap());
    let message = Message::from_request(&headers, &Bytes::new());
    let editable = message.editable_headers();
    assert_eq!(editable.kept, vec![pair("x-app", "demo")]);
    assert_eq!(editable.omitted, vec!["authorization"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edition_is_built_from_the_exchange() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let body = r#"{"qty":1}"#;
    let url = format!("{}?token=abc", upstream.url("/items"));
    proxy.client().post(&url).body(body).send().await.unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id);

    let data = ResponseData::from_parts(201, vec![pair("x-a", "b")], b"x");
    let stored = exchange.to_stored(data.clone()).expect("has a key");
    assert_eq!(stored.schema_version, SCHEMA_VERSION);
    assert_eq!(Some(stored.key.as_str()), exchange.key.as_deref());
    assert_eq!(stored.request.method, "POST");
    assert_eq!(stored.request.url, url);
    assert_eq!(stored.request.body_sha256, sha256_hex(body.as_bytes()));
    assert_eq!(stored.response, data);
    assert_eq!(stored.recorded_at, None);
    assert_eq!(stored.edited_at, None, "the core sets it when it saves");
    assert!(stored.url_warning, "the token in the address is flagged");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_of_the_proxy_has_no_request_to_attach_an_edition_to() {
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .plain_client()
        .get(format!("{}/nowhere", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id);
    assert_eq!(exchange.key, None);
    assert!(exchange
        .to_stored(ResponseData::from_parts(200, vec![], b""))
        .is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_entry_that_was_never_recorded_can_be_edited_and_is_served() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let url = upstream.url("/json");
    proxy.client().get(&url).send().await.unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id);
    assert!(
        proxy.stored_files().is_empty(),
        "Passthrough recorded nothing"
    );

    let edition = exchange
        .to_stored(ResponseData::from_parts(
            418,
            vec![
                pair("content-type", "application/json"),
                pair("x-edit", "1"),
            ],
            br#"{"edited":true}"#,
        ))
        .unwrap();
    let key = edition.key.clone();
    save(&proxy, edition);

    // Only the edition is on disk.
    let files = proxy.stored_files();
    assert_eq!(files.len(), 1, "{files:?}");
    let path = files[0].0.to_string_lossy().replace('\\', "/");
    assert!(
        path.contains("/overrides/") && path.contains(&key),
        "{path}"
    );

    // And a mode that uses the cache serves it, without touching the network.
    proxy.set_mode(Mode::ReplayOnly);
    let hits = upstream.hits();
    let response = proxy.client().get(&url).send().await.unwrap();
    assert_eq!(response.status(), 418);
    assert_eq!(response.headers()["x-proxy-cache"], "OVERRIDE");
    assert_eq!(response.headers()["x-edit"], "1");
    assert_eq!(response.text().await.unwrap(), r#"{"edited":true}"#);
    assert_eq!(next_entry(&proxy).source, Source::Override);
    assert_eq!(upstream.hits(), hits);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edited_body_longer_than_a_compressed_original_is_served_consistently() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let url = upstream.url("/gzip");
    proxy.client().get(&url).send().await.unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id);
    assert!(exchange.response.header("content-encoding").is_some());

    // The original carried `Content-Encoding: gzip` and a `Content-Length`; the
    // edition has neither, and a body that is longer than the compressed one.
    let text = format!(r#"{{"long":"{}"}}"#, "z".repeat(500));
    let edition = exchange
        .to_stored(ResponseData::from_parts(
            200,
            vec![pair("content-type", "application/json")],
            text.as_bytes(),
        ))
        .unwrap();
    save(&proxy, edition);

    proxy.set_mode(Mode::ReplayOnly);
    let response = proxy.client().get(&url).send().await.unwrap();
    assert!(response.headers().get("content-encoding").is_none());
    assert_eq!(
        response.headers()["content-length"].to_str().unwrap(),
        text.len().to_string()
    );
    assert_eq!(response.text().await.unwrap(), text);
}
