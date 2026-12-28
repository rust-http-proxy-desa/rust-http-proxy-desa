//! The in-memory inspector: a client can ask for the request and the response
//! of any recent traffic entry, in every mode, without anything reaching the disk.

mod common;

use common::{spawn_upstream, targets_json, FakeUpstream, TestProxy, COMPRESSED_JSON};
use proxy_core::api::{Command, Event, Source, TrafficEntry};
use proxy_core::inspector::{BodyNote, Exchange, REDACTED, RETAINED_BODY_BYTES};
use proxy_core::Mode;

/// Points the default set at `upstream` with a single root target.
fn root_target(proxy: &TestProxy, upstream: &FakeUpstream) {
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}", upstream.addr))]),
    );
}

/// Files the cache holds, not counting the targets the test wrote itself.
fn cached_files(proxy: &TestProxy) -> Vec<std::path::PathBuf> {
    proxy
        .stored_files()
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.file_name().is_some_and(|name| name != "targets.json"))
        .collect()
}

/// Waits for the next traffic entry.
fn next_entry(proxy: &TestProxy) -> TrafficEntry {
    match proxy.wait_for(|e| matches!(e, Event::Traffic(_))) {
        Event::Traffic(entry) => entry,
        _ => unreachable!(),
    }
}

/// Asks the core for the exchange of a traffic entry.
fn exchange_of(proxy: &TestProxy, id: u64) -> Option<Exchange> {
    proxy.handle.send(Command::GetExchange(id)).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::ExchangeDetail { id: got, .. } if *got == id)) {
        Event::ExchangeDetail { exchange, .. } => exchange.map(|boxed| *boxed),
        _ => unreachable!(),
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_traffic_can_be_inspected_and_nothing_is_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .post(format!("{}/echo?x=1", proxy.base_url()))
        .header("x-app", "demo")
        .body("hello")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let entry = next_entry(&proxy);

    let exchange = exchange_of(&proxy, entry.id).expect("the exchange is kept");
    assert_eq!(exchange.id, entry.id);
    assert_eq!(exchange.method, "POST");
    assert_eq!(exchange.url, upstream.url("/echo?x=1"));
    assert_eq!(exchange.mode, Mode::Passthrough);
    assert_eq!(exchange.source, Source::Network);
    assert_eq!(exchange.status, Some(200));
    assert_eq!(exchange.at, entry.at);

    assert_eq!(header(&exchange.request.headers, "x-app"), Some("demo"));
    assert_eq!(&exchange.request.body[..], b"hello");
    assert_eq!(
        header(&exchange.response.headers, "x-upstream"),
        Some("yes")
    );
    assert_eq!(
        exchange.response.view().text.as_deref(),
        Some("POST /echo?x=1 body=hello")
    );
    assert_eq!(
        cached_files(&proxy),
        Vec::<std::path::PathBuf>::new(),
        "the inspector never writes to disk"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn credentials_are_never_kept_by_the_inspector() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(format!("{}/cookie", proxy.base_url()))
        .header("authorization", "Bearer SUPER-SECRET-TOKEN")
        .header("cookie", "session=MY-OWN-COOKIE")
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();

    // The names stay, so the user can see they were sent; the values do not.
    assert_eq!(
        header(&exchange.request.headers, "authorization"),
        Some(REDACTED)
    );
    assert_eq!(header(&exchange.request.headers, "cookie"), Some(REDACTED));
    assert_eq!(
        header(&exchange.response.headers, "set-cookie"),
        Some(REDACTED)
    );
    let everything = format!("{exchange:?}");
    for secret in ["SUPER-SECRET-TOKEN", "MY-OWN-COOKIE", "SECRET-SESSION"] {
        assert!(
            !everything.contains(secret),
            "{secret} leaked: {everything}"
        );
    }
    // The body of the response is still readable.
    assert_eq!(exchange.response.view().text.as_deref(), Some("cookie set"));
    // Its response is stored (spec 004), and the file carries no secret either.
    assert_eq!(cached_files(&proxy).len(), 1);
    for (path, text) in proxy.stored_files() {
        for secret in ["SUPER-SECRET-TOKEN", "MY-OWN-COOKIE", "SECRET-SESSION"] {
            assert!(!text.contains(secret), "{secret} in {}", path.display());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_response_served_from_the_cache_can_be_inspected() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());
    client.get(&url).send().await.unwrap();
    next_entry(&proxy);

    proxy.set_mode(Mode::ReplayOnly);
    client.get(&url).send().await.unwrap();
    let entry = next_entry(&proxy);
    assert_eq!(entry.source, Source::Cache);

    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert_eq!(exchange.source, Source::Cache);
    assert_eq!(exchange.key, entry.key);
    assert_eq!(
        header(&exchange.response.headers, "x-proxy-cache"),
        Some("HIT")
    );
    assert_eq!(
        exchange.response.view().text.as_deref(),
        Some("{\n  \"items\": [\n    1,\n    2\n  ]\n}"),
        "JSON is shown indented"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_answered_by_the_proxy_can_be_inspected() {
    let proxy = TestProxy::start(Mode::Record);

    let response = proxy
        .plain_client()
        .get(format!("{}/nowhere", proxy.base_url()))
        .header("x-app", "demo")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let entry = next_entry(&proxy);

    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert_eq!(exchange.source, Source::Error);
    assert_eq!(exchange.status, Some(404));
    assert_eq!(
        header(&exchange.response.headers, "x-proxy-cache"),
        Some("NO-TARGET")
    );
    assert_eq!(header(&exchange.request.headers, "x-app"), Some("demo"));
    assert!(exchange
        .response
        .view()
        .text
        .unwrap()
        .contains("no target of the set"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cors_headers_added_for_a_local_app_are_not_part_of_the_response() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .header("origin", "http://localhost:5173")
        .send()
        .await
        .unwrap();
    assert!(
        response
            .headers()
            .contains_key("access-control-allow-origin"),
        "the app itself does get them"
    );
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert_eq!(
        header(&exchange.response.headers, "access-control-allow-origin"),
        None,
        "the inspector shows what the server sent"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_exchange_is_reported_as_gone() {
    let proxy = TestProxy::start(Mode::Passthrough);
    assert!(exchange_of(&proxy, 9999).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_bodies_are_shown_decompressed_and_in_their_original_order() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    let expected = "{\n  \"b\": [\n    2,\n    3\n  ],\n  \"a\": {\n    \"x\": \"1,2\"\n  }\n}";
    assert_ne!(COMPRESSED_JSON, expected);

    for (path, encoding) in [("/gzip", "gzip"), ("/brotli", "br")] {
        let response = client
            .get(format!("{}{path}", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["content-encoding"], encoding);
        let entry = next_entry(&proxy);
        let exchange = exchange_of(&proxy, entry.id).unwrap();
        let view = exchange.response.view();
        assert_eq!(view.text.as_deref(), Some(expected), "{path}");
        assert_eq!(view.size, COMPRESSED_JSON.len(), "{path}");
        assert_eq!(
            view.notes,
            vec![BodyNote::Decompressed(encoding.to_string())]
        );
        assert_ne!(
            &exchange.response.body[..],
            COMPRESSED_JSON.as_bytes(),
            "the retained body is the one that travelled"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unsupported_compression_is_reported_instead_of_shown_as_garbage() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(format!("{}/compress", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let view = exchange_of(&proxy, entry.id).unwrap().response.view();
    assert_eq!(view.text, None);
    assert_eq!(
        view.notes,
        vec![BodyNote::UnsupportedEncoding("compress".to_string())]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn zstandard_is_shown_decompressed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(format!("{}/zstd", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let view = exchange_of(&proxy, entry.id).unwrap().response.view();
    assert_eq!(view.notes, vec![BodyNote::Decompressed("zstd".to_string())]);
    assert!(view.json);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_huge_body_is_cut_to_bound_the_memory() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);
    let size = RETAINED_BODY_BYTES + 1024;

    let response = proxy
        .plain_client()
        .get(format!("{}/big?n={size}", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.bytes().await.unwrap().len(),
        size,
        "the app gets the whole body"
    );
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert!(exchange.response.is_cut());
    assert_eq!(exchange.response.body.len(), RETAINED_BODY_BYTES);
    assert_eq!(exchange.response.body_len, size);
    assert!(exchange
        .response
        .view()
        .notes
        .contains(&BodyNote::CutAtCapture {
            kept: RETAINED_BODY_BYTES,
            total: size
        }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binary_body_has_no_text() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(format!("{}/binary", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let view = exchange_of(&proxy, entry.id).unwrap().response.view();
    assert_eq!(view.text, None);
    assert_eq!(view.size, 4);
    assert_eq!(view.notes, vec![BodyNote::Binary]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_exchange_remembers_what_a_resend_needs() {
    use proxy_core::key::{sha256_hex, RequestKey};

    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let body = r#"{"qty":1}"#;

    proxy
        .client()
        .post(upstream.url("/items"))
        .body(body)
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert_eq!(exchange.request_sha256, sha256_hex(body.as_bytes()));
    assert!(exchange.verify_tls, "verification is on by default");
    assert!(!exchange.via_target, "the classic use has no target");
    assert_eq!(
        exchange.key.as_deref(),
        Some(RequestKey::compute("POST", &upstream.url("/items"), body.as_bytes()).as_str()),
        "the key of the cache did not change"
    );

    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let empty = exchange_of(&proxy, entry.id).unwrap();
    assert_eq!(
        empty.request_sha256,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hash_of_a_cut_request_body_is_the_one_of_the_whole_body() {
    use proxy_core::key::sha256_hex;

    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let body = vec![b'y'; RETAINED_BODY_BYTES + 1024];

    proxy
        .client()
        .post(upstream.url("/echo"))
        .body(body.clone())
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert!(exchange.request.is_cut());
    assert_eq!(exchange.request_sha256, sha256_hex(&body));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_marks_the_exchange_and_keeps_its_certificate_setting() {
    use common::spawn_tls_upstream;

    // An address of a plain server: through a target, verification stays on.
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);
    proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert!(exchange.via_target);
    assert!(exchange.verify_tls);

    // A target that does not verify the certificate says so in the exchange.
    let (tls, _ca) = spawn_tls_upstream().await;
    proxy.write_targets(
        "default",
        &serde_json::json!({
            "schema_version": 1,
            "targets": [{
                "prefix": "/",
                "address": format!("https://{}", tls.addr),
                "verify_tls": false
            }]
        })
        .to_string(),
    );
    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert!(exchange.via_target);
    assert!(!exchange.verify_tls);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_answer_of_the_proxy_without_a_target_has_the_neutral_values() {
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .plain_client()
        .get(format!("{}/nowhere", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = exchange_of(&proxy, entry.id).unwrap();
    assert_eq!(exchange.key, None);
    assert_eq!(
        exchange.request_sha256,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert!(exchange.verify_tls);
    assert!(exchange.via_target);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_text_body_reaches_the_screen_whole() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);
    let size = 3 * 1024 * 1024;

    proxy
        .plain_client()
        .get(format!("{}/big?n={size}", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let view = exchange_of(&proxy, entry.id).unwrap().response.view();
    assert_eq!(view.text.map(|t| t.len()), Some(size));
    assert!(view.notes.is_empty(), "{:?}", view.notes);
}
