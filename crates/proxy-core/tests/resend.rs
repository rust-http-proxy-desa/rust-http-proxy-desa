//! Resending an edited request (specs/003-json-body-editor, user story 5):
//! validation, what is sent and what the entry shows.

mod common;

use std::time::Duration;

use bytes::Bytes;
use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, Source, TrafficEntry};
use proxy_core::inspector::REDACTED;
use proxy_core::resend::{validate, ResendBody, ResendError, ResendRequest};
use proxy_core::Mode;

const PORT: u16 = 8080;

fn request(from: u64, method: &str, url: &str) -> ResendRequest {
    ResendRequest {
        from,
        method: method.into(),
        url: url.into(),
        headers: Vec::new(),
        body: ResendBody::Edited(String::new()),
    }
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

// --- validation (FR-021) ---

#[test]
fn a_valid_request_is_accepted() {
    for (method, url) in [
        ("GET", "http://host/a"),
        ("post", "https://host:8443/a/b?x=1&y=2"),
        ("PATCH", "HTTP://Host.Example:8080/Path"),
        ("DELETE", "http://127.0.0.1:9/x"),
    ] {
        assert_eq!(
            validate(&request(1, method, url), PORT),
            Ok(()),
            "{method} {url}"
        );
    }
}

#[test]
fn a_method_that_is_not_one_is_refused_and_connect_too() {
    for method in ["", "GE T", "CONNECT", "connect", "Connect", "GET\n"] {
        assert_eq!(
            validate(&request(1, method, "http://host/"), PORT),
            Err(ResendError::MethodInvalid),
            "{method:?}"
        );
    }
}

#[test]
fn an_address_must_be_a_complete_http_address() {
    let cases = [
        ("no es una url", ResendError::UrlInvalid),
        ("http//x", ResendError::UrlInvalid),
        ("", ResendError::UrlInvalid),
        ("ftp://x/y", ResendError::UrlNotHttp),
        ("file:///etc/passwd", ResendError::UrlNotHttp),
        ("ws://x", ResendError::UrlNotHttp),
        ("http://", ResendError::UrlNoHost),
        ("http://u:p@host/", ResendError::UrlHasCredentials),
        ("http://u@host/", ResendError::UrlHasCredentials),
        ("http://host/a#b", ResendError::UrlHasFragment),
    ];
    for (url, expected) in cases {
        assert_eq!(
            validate(&request(1, "GET", url), PORT),
            Err(expected),
            "{url:?}"
        );
    }
}

#[test]
fn an_address_that_points_to_the_proxy_itself_is_refused() {
    for url in [
        format!("http://127.0.0.1:{PORT}/x"),
        format!("http://localhost:{PORT}/"),
        format!("http://[::1]:{PORT}/"),
        format!("http://0.0.0.0:{PORT}/"),
    ] {
        assert_eq!(
            validate(&request(1, "GET", &url), PORT),
            Err(ResendError::UrlPointsToProxy),
            "{url}"
        );
    }
    // Another port is another server.
    assert_eq!(
        validate(&request(1, "GET", "http://127.0.0.1:9999/x"), PORT),
        Ok(())
    );
}

#[test]
fn a_header_that_cannot_be_sent_is_refused_by_name() {
    let cases = [
        (
            pair("bad name", "v"),
            ResendError::HeaderInvalid("bad name".into()),
        ),
        (pair("", "v"), ResendError::HeaderInvalid(String::new())),
        (
            pair("x-a", "line\nbreak"),
            ResendError::HeaderInvalid("x-a".into()),
        ),
        (
            pair("x-a", "line\rbreak"),
            ResendError::HeaderInvalid("x-a".into()),
        ),
    ];
    for (header, expected) in cases {
        let mut bad = request(1, "GET", "http://host/");
        bad.headers = vec![pair("x-ok", "1"), header.clone()];
        assert_eq!(validate(&bad, PORT), Err(expected), "{header:?}");
    }
    let mut fine = request(1, "GET", "http://host/");
    fine.headers = vec![
        pair("x-a", "1"),
        pair("x-a", "2"),
        pair("Authorization", "Bearer x"),
    ];
    assert_eq!(
        validate(&fine, PORT),
        Ok(()),
        "repeated and secret ones are valid"
    );
}

#[test]
fn the_errors_speak_english() {
    for error in [
        ResendError::MethodInvalid,
        ResendError::UrlInvalid,
        ResendError::UrlNotHttp,
        ResendError::UrlNoHost,
        ResendError::UrlHasCredentials,
        ResendError::UrlHasFragment,
        ResendError::UrlPointsToProxy,
        ResendError::HeaderInvalid("x".into()),
    ] {
        let text = error.to_string();
        assert!(text.is_ascii() && !text.is_empty(), "{text}");
    }
}

#[test]
fn printing_a_request_never_shows_a_secret_or_the_body() {
    let mut secret = request(1, "POST", "http://host/a");
    secret.headers = vec![
        pair("Authorization", "Bearer topsecret-1"),
        pair("cookie", "sid=topsecret-2"),
        pair("Proxy-Authorization", "Basic topsecret-3"),
        pair("x-visible", "yes"),
    ];
    secret.body = ResendBody::Edited(r#"{"token":"topsecret-4"}"#.into());
    for printed in [
        format!("{secret:?}"),
        format!("{:?}", Command::Resend(Box::new(secret.clone()))),
        format!("{:#?}", secret),
    ] {
        assert!(!printed.contains("topsecret"), "{printed}");
        assert!(
            printed.contains("x-visible") && printed.contains("yes"),
            "{printed}"
        );
    }
    let original = ResendBody::Original(Bytes::from_static(b"topsecret-5"));
    assert!(!format!("{original:?}").contains("topsecret"));
}

// --- against a running core ---

fn first_entry(proxy: &TestProxy) -> TrafficEntry {
    match proxy.wait_for(|e| matches!(e, Event::Traffic(_))) {
        Event::Traffic(entry) => entry,
        _ => unreachable!(),
    }
}

fn gzip(text: &str) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_resend_touches_nothing_and_takes_no_number() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let first = first_entry(&proxy);
    let hits = upstream.hits();

    let error = proxy.resend_rejected(request(first.id, "GET", "ftp://x/y"));
    assert_eq!(error, ResendError::UrlNotHttp);
    assert_eq!(upstream.hits(), hits);
    // Nothing is reported as traffic.
    let deadline = std::time::Instant::now() + Duration::from_millis(300);
    while std::time::Instant::now() < deadline {
        if let Some(event) = proxy.handle.recv_timeout(Duration::from_millis(50)) {
            assert!(!matches!(event, Event::Traffic(_)), "{event:?}");
        }
    }
    // The next real request is the next number: the refusal took none.
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    assert_eq!(first_entry(&proxy).id, first.id + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resent_request_is_a_new_entry_and_the_original_is_untouched() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .post(upstream.url("/items"))
        .header("content-type", "application/json")
        .body(r#"{"qty":1}"#)
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);
    let before = proxy.exchange(original.id).expect("remembered");

    let resent = proxy.resend_and_collect(ResendRequest {
        from: original.id,
        method: "POST".into(),
        url: upstream.url("/items"),
        headers: vec![pair("content-type", "application/json")],
        body: ResendBody::Edited(r#"{"qty":2}"#.into()),
    });
    assert!(resent.id > original.id);
    assert_eq!(resent.from, original.id);
    assert_eq!(resent.entry.id, resent.id);
    assert_eq!(resent.entry.source, Source::Network);

    let new = proxy.exchange(resent.id).expect("remembered");
    assert_eq!(&new.request.body[..], br#"{"qty":2}"#);
    assert!(
        String::from_utf8_lossy(&new.response.body).contains(r#"body={"qty":2}"#),
        "the answer is the one of the upstream"
    );
    assert_eq!(
        upstream.last_body.lock().unwrap().as_slice(),
        br#"{"qty":2}"#
    );
    assert_eq!(
        proxy.exchange(original.id).expect("still there"),
        before,
        "the original does not change"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn another_method_and_address_are_sent_as_typed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);

    let url = upstream.url("/otro?x=1");
    let resent = proxy.resend_and_collect(request(original.id, "put", &url));
    assert_eq!(*upstream.last_method.lock().unwrap(), "PUT", "upper-cased");
    assert_eq!(*upstream.last_uri.lock().unwrap(), "/otro?x=1");
    assert_eq!(resent.entry.method, "PUT");
    assert_eq!(resent.entry.url, url);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_untouched_body_is_sent_with_the_same_bytes_and_encoding() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);

    let bytes = gzip(r#"{"qty":1}"#);
    proxy.resend_and_collect(ResendRequest {
        from: original.id,
        method: "POST".into(),
        url: upstream.url("/items"),
        headers: vec![
            pair("content-type", "application/json"),
            pair("content-encoding", "gzip"),
        ],
        body: ResendBody::Original(Bytes::from(bytes.clone())),
    });
    assert_eq!(*upstream.last_body.lock().unwrap(), bytes);
    let seen = upstream.last_headers.lock().unwrap().clone();
    assert_eq!(header(&seen, "content-encoding"), Some("gzip"));
    assert_eq!(
        header(&seen, "content-length"),
        Some(bytes.len().to_string().as_str())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edited_body_is_sent_as_text_without_the_old_compression_or_length() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);

    proxy.resend_and_collect(ResendRequest {
        from: original.id,
        method: "POST".into(),
        url: upstream.url("/items"),
        headers: vec![
            pair("content-type", "text/plain"),
            pair("content-encoding", "gzip"),
            pair("content-length", "999"),
        ],
        body: ResendBody::Edited("hello".into()),
    });
    assert_eq!(upstream.last_body.lock().unwrap().as_slice(), b"hello");
    let seen = upstream.last_headers.lock().unwrap().clone();
    assert_eq!(header(&seen, "content-encoding"), None);
    assert_eq!(header(&seen, "content-length"), Some("5"));
    assert_eq!(header(&seen, "content-type"), Some("text/plain"));
}

#[tokio::test(flavor = "multi_thread")]
async fn headers_keep_their_order_and_repetitions() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);

    let mut resend = request(original.id, "GET", &upstream.url("/json"));
    resend.headers = vec![
        pair("x-multi", "1"),
        pair("x-other", "a"),
        pair("x-multi", "2"),
    ];
    proxy.resend_and_collect(resend);
    let seen = upstream.last_headers.lock().unwrap().clone();
    let multi: Vec<&str> = seen
        .iter()
        .filter(|(n, _)| n == "x-multi")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(multi, ["1", "2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn secret_headers_are_sent_but_never_kept_or_reported() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);
    let files_before = proxy.stored_files().len();

    // Another address than the one the app recorded: a repeated request would
    // be answered from the stored response and never reach the server.
    let mut resend = request(original.id, "GET", &upstream.url("/json?with=credentials"));
    resend.headers = vec![
        pair("Authorization", "Bearer topsecret-123"),
        pair("Cookie", "sid=topsecret-456"),
    ];
    let resent = proxy.resend_and_collect(resend);

    let seen = upstream.last_headers.lock().unwrap().clone();
    assert_eq!(header(&seen, "authorization"), Some("Bearer topsecret-123"));
    assert_eq!(header(&seen, "cookie"), Some("sid=topsecret-456"));

    let shown = proxy.exchange(resent.id).expect("remembered");
    assert_eq!(
        header(&shown.request.headers, "authorization"),
        Some(REDACTED)
    );
    assert_eq!(header(&shown.request.headers, "cookie"), Some(REDACTED));

    assert_eq!(
        proxy.stored_files().len(),
        files_before + 1,
        "its response is stored too, without the secrets"
    );
    for (path, text) in proxy.stored_files() {
        assert!(!text.contains("topsecret"), "{}", path.display());
    }
    for event in &resent.events {
        assert!(!format!("{event:?}").contains("topsecret"), "{event:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_resend_does_not_block_other_commands() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let original = first_entry(&proxy);

    proxy
        .handle
        .send(Command::Resend(Box::new(request(
            original.id,
            "GET",
            &upstream.url("/slow"),
        ))))
        .unwrap();
    // The mode changes while the upstream is still thinking.
    proxy.set_mode(Mode::Record);
    proxy.wait_for(|e| matches!(e, Event::Resent { .. }));
}
