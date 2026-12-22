mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Event, WarningKind};
use proxy_core::Mode;

/// Strings that must never reach the disk or the event stream.
const SECRETS: [&str; 5] = [
    "SECRET-SESSION",
    "Bearer top-secret",
    "sid=abc",
    "hunter2",
    "proxy-secret",
];

fn assert_no_secrets_on_disk(proxy: &TestProxy) {
    let files = proxy.stored_files();
    assert!(!files.is_empty(), "nothing was stored");
    for (path, text) in files {
        let lower = text.to_lowercase();
        for secret in SECRETS {
            assert!(
                !text.contains(secret),
                "{} contains {secret}",
                path.display()
            );
        }
        for name in [
            "\"set-cookie\"",
            "\"set-cookie2\"",
            "\"cookie\"",
            "\"authorization\"",
            "\"proxy-authorization\"",
        ] {
            assert!(
                !lower.contains(name),
                "{} contains header {name}",
                path.display()
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn set_cookie_is_never_stored_nor_replayed() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    let real = client.get(upstream.url("/cookie")).send().await.unwrap();
    assert!(
        real.headers().contains_key("set-cookie"),
        "the real response still carries it"
    );
    assert_eq!(real.text().await.unwrap(), "cookie set");

    assert_no_secrets_on_disk(&proxy);

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    let replayed = client.get(upstream.url("/cookie")).send().await.unwrap();
    assert_eq!(replayed.status(), 200);
    assert!(!replayed.headers().contains_key("set-cookie"));
    assert_eq!(replayed.text().await.unwrap(), "cookie set");
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_with_credentials_are_forwarded_and_their_responses_are_stored_without_secrets() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    for (header, value, path) in [
        ("authorization", "Bearer top-secret", "/a"),
        ("cookie", "sid=abc", "/b"),
        ("proxy-authorization", "Basic proxy-secret", "/c"),
    ] {
        let response = client
            .get(upstream.url(path))
            .header(header, value)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        if header != "proxy-authorization" {
            let seen = upstream.last_headers.lock().unwrap().clone();
            assert!(
                seen.iter().any(|(n, v)| n == header && v == value),
                "{header} must reach the upstream: {seen:?}"
            );
        }
    }
    // One file per request, and none of them keeps a credential.
    assert_eq!(proxy.stored_files().len(), 3, "{:?}", proxy.stored_files());
    assert_no_secrets_on_disk(&proxy);

    // Without the credentials, the stored response is served all the same.
    proxy.set_mode(Mode::ReplayOnly);
    for path in ["/a", "/b", "/c"] {
        let hit = client.get(upstream.url(path)).send().await.unwrap();
        assert_eq!(hit.status(), 200, "{path}");
        assert_eq!(hit.headers()["x-proxy-cache"], "HIT", "{path}");
        assert!(!hit.headers().contains_key("set-cookie"), "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn request_headers_and_body_are_never_persisted() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .post(upstream.url("/json"))
        .header("x-custom", "visible-only-in-flight")
        .body("password=hunter2")
        .send()
        .await
        .unwrap();

    assert_no_secrets_on_disk(&proxy);
    for (_, text) in proxy.stored_files() {
        assert!(!text.contains("visible-only-in-flight"));
        assert!(text.contains("body_sha256"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn events_never_carry_cookie_or_authorization_values() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .get(upstream.url("/cookie"))
        .header("authorization", "Bearer top-secret")
        .send()
        .await
        .unwrap();
    client
        .get(upstream.url("/cookie"))
        .header("cookie", "sid=abc")
        .send()
        .await
        .unwrap();
    proxy.set_mode(Mode::ReplayOnly);
    client.get(upstream.url("/cookie")).send().await.unwrap();

    while let Some(event) = proxy
        .handle
        .recv_timeout(std::time::Duration::from_millis(200))
    {
        let text = format!("{event:?}");
        for secret in SECRETS {
            assert!(!text.contains(secret), "event leaks {secret}: {text}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn urls_with_secret_looking_parameters_are_stored_as_is_and_flagged() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let url = upstream.url("/json?page=1&api_key=abc123");
    client.get(&url).send().await.unwrap();

    let Event::Warning { kind, message } = proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::UrlLooksSecret,
                ..
            }
        )
    }) else {
        unreachable!()
    };
    assert_eq!(kind, WarningKind::UrlLooksSecret);
    assert!(message.contains("api_key"), "{message}");

    let files = proxy.stored_files();
    assert_eq!(files.len(), 1);
    let json: serde_json::Value = serde_json::from_str(&files[0].1).unwrap();
    assert_eq!(json["request"]["url"], url);
    assert_eq!(json["url_warning"], true);

    // Replay finds it by the URL exactly as sent.
    proxy.set_mode(Mode::ReplayOnly);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 200);
    let traffic = proxy
        .wait_for(|e| matches!(e, Event::Traffic(t) if t.source == proxy_core::api::Source::Cache));
    let Event::Traffic(entry) = traffic else {
        unreachable!()
    };
    assert!(entry.url_warning);
}

#[tokio::test(flavor = "multi_thread")]
async fn ordinary_urls_are_not_flagged() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .get(upstream.url("/json?page=1"))
        .send()
        .await
        .unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert!(!entry.url_warning);
    let files = proxy.stored_files();
    let json: serde_json::Value = serde_json::from_str(&files[0].1).unwrap();
    assert_eq!(json["url_warning"], false);
}
