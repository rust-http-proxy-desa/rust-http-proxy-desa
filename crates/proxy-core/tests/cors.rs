//! CORS for a SPA served from a local origin that calls the proxy directly
//! (specs/002-upstream-targets, user story 4, contracts/proxy-behavior.md §4).

mod common;

use common::{spawn_upstream, targets_json, FakeUpstream, TestProxy};
use proxy_core::api::Event;
use proxy_core::Mode;

const SPA: &str = "http://localhost:5173";

fn root_target(proxy: &TestProxy, upstream: &FakeUpstream) {
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}", upstream.addr))]),
    );
}

fn url(proxy: &TestProxy, path: &str) -> String {
    format!("{}{path}", proxy.base_url())
}

fn header(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .map(|v| v.to_str().unwrap().to_string())
}

fn all(response: &reqwest::Response, name: &str) -> Vec<String> {
    response
        .headers()
        .get_all(name)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

fn cors_headers(response: &reqwest::Response) -> Vec<String> {
    response
        .headers()
        .keys()
        .map(|k| k.as_str().to_string())
        .filter(|k| k.starts_with("access-control-"))
        .collect()
}

fn preflight(proxy: &TestProxy, path: &str, origin: &str) -> reqwest::RequestBuilder {
    proxy
        .plain_client()
        .request(reqwest::Method::OPTIONS, url(proxy, path))
        .header("origin", origin)
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "content-type, x-token")
}

fn traffic_seen(proxy: &TestProxy) -> bool {
    let mut seen = false;
    while let Some(event) = proxy
        .handle
        .recv_timeout(std::time::Duration::from_millis(200))
    {
        seen |= matches!(event, Event::Traffic(_));
    }
    seen
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preflight_from_a_local_origin_is_answered_by_the_proxy() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    let response = preflight(&proxy, "/api/users", SPA).send().await.unwrap();
    assert_eq!(response.status(), 204);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );
    assert_eq!(
        header(&response, "access-control-allow-methods").as_deref(),
        Some("POST")
    );
    assert_eq!(
        header(&response, "access-control-allow-headers").as_deref(),
        Some("content-type, x-token")
    );
    assert_eq!(
        header(&response, "access-control-max-age").as_deref(),
        Some("600")
    );
    let vary = all(&response, "vary").join(",").to_lowercase();
    for token in [
        "origin",
        "access-control-request-method",
        "access-control-request-headers",
    ] {
        assert!(vary.contains(token), "{vary}");
    }
    assert!(header(&response, "access-control-allow-credentials").is_none());
    assert_ne!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some("*")
    );

    assert_eq!(upstream.hits(), 0, "the server never saw it");
    assert!(proxy
        .stored_files()
        .iter()
        .all(|(p, _)| p.ends_with("targets.json")));
    assert!(!traffic_seen(&proxy), "a preflight is not traffic");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preflight_leaves_out_allow_headers_when_none_were_asked() {
    let proxy = TestProxy::start(Mode::Record);
    let response = proxy
        .plain_client()
        .request(reqwest::Method::OPTIONS, url(&proxy, "/x"))
        .header("origin", SPA)
        .header("access-control-request-method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    assert!(header(&response, "access-control-allow-headers").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preflight_works_in_every_mode_even_without_a_target_or_network() {
    let proxy = TestProxy::start(Mode::Record);
    for mode in [
        Mode::Record,
        Mode::ReplayOnly,
        Mode::CacheFallback,
        Mode::Passthrough,
    ] {
        proxy.set_mode(mode);
        let response = preflight(&proxy, "/anything", SPA).send().await.unwrap();
        assert_eq!(response.status(), 204, "{mode:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_response_carries_the_origin_of_the_caller() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .get(url(&proxy, "/json"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );
    assert_eq!(
        header(&response, "access-control-expose-headers").as_deref(),
        Some("*")
    );
    assert!(all(&response, "vary")
        .join(",")
        .to_lowercase()
        .contains("origin"));
    assert!(header(&response, "access-control-allow-credentials").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn it_also_works_without_network_from_the_cache() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    client.get(url(&proxy, "/json")).send().await.unwrap();

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    let response = client
        .get(url(&proxy, "/json"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["x-proxy-cache"], "HIT");
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_response_served_in_record_mode_carries_the_origin_of_the_caller() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();
    let ask = || {
        client
            .get(url(&proxy, "/json"))
            .header("origin", SPA)
            .send()
    };
    ask().await.unwrap();

    let stored = ask().await.unwrap();
    assert_eq!(stored.headers()["x-proxy-cache"], "HIT");
    assert_eq!(
        header(&stored, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );
    assert_eq!(upstream.hits(), 1, "the second one never left the proxy");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cors_headers_of_the_server_are_replaced_not_added_to() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .get(url(&proxy, "/cors"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(all(&response, "access-control-allow-origin"), [SPA]);
    assert_eq!(all(&response, "access-control-expose-headers"), ["*"]);
    assert!(
        header(&response, "access-control-allow-credentials").is_none(),
        "never allow credentials"
    );
    assert!(header(&response, "access-control-allow-methods").is_none());
    assert_eq!(
        cors_headers(&response).len(),
        2,
        "{:?}",
        cors_headers(&response)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn error_answers_of_the_proxy_carry_the_origin_too() {
    let proxy = TestProxy::start(Mode::ReplayOnly);

    // No target: 404 NO-TARGET.
    let response = proxy
        .plain_client()
        .get(url(&proxy, "/x"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );

    // A target but nothing recorded: 504 MISS.
    let upstream = spawn_upstream().await;
    root_target(&proxy, &upstream);
    let response = proxy
        .plain_client()
        .get(url(&proxy, "/x"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 504);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );

    // The server is gone: 502.
    proxy.set_mode(Mode::Record);
    let mut gone = spawn_upstream().await;
    root_target(&proxy, &gone);
    gone.stop().await;
    let response = proxy
        .plain_client()
        .get(url(&proxy, "/x"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_stored_has_no_cors_headers_added_by_the_proxy() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    proxy
        .plain_client()
        .get(url(&proxy, "/json"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    let stored: Vec<String> = proxy
        .stored_files()
        .into_iter()
        .filter(|(p, _)| p.components().any(|c| c.as_os_str() == "responses"))
        .map(|(_, text)| text.to_lowercase())
        .collect();
    assert_eq!(stored.len(), 1);
    assert!(!stored[0].contains("access-control"), "{}", stored[0]);

    // A later caller with no origin gets the response without CORS headers.
    proxy.set_mode(Mode::ReplayOnly);
    let response = proxy
        .plain_client()
        .get(url(&proxy, "/json"))
        .send()
        .await
        .unwrap();
    assert!(cors_headers(&response).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn outside_a_local_origin_no_cors_header_is_added_or_removed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);
    let client = proxy.plain_client();

    let expected = vec![
        "access-control-allow-credentials",
        "access-control-allow-methods",
        "access-control-allow-origin",
        "access-control-expose-headers",
    ];
    let sorted = |r: &reqwest::Response| {
        let mut names = cors_headers(r);
        names.sort();
        names
    };

    // No Origin.
    let response = client.get(url(&proxy, "/cors")).send().await.unwrap();
    assert_eq!(sorted(&response), expected);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some("https://otro.example"),
        "the server's own value is untouched"
    );

    // An origin from the internet.
    let response = client
        .get(url(&proxy, "/cors"))
        .header("origin", "https://app.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(sorted(&response), expected);
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some("https://otro.example")
    );

    // Two Origin headers.
    let response = client
        .get(url(&proxy, "/cors"))
        .header("origin", SPA)
        .header("origin", "http://localhost:3000")
        .send()
        .await
        .unwrap();
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some("https://otro.example")
    );

    // Nothing is added to a response that had no CORS headers.
    let response = client
        .get(url(&proxy, "/json"))
        .header("origin", "https://app.example.com")
        .send()
        .await
        .unwrap();
    assert!(cors_headers(&response).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_classic_request_gets_no_cors_treatment_even_from_a_local_origin() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);

    let response = proxy
        .client()
        .get(upstream.url("/cors"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some("https://otro.example"),
        "the response is exactly the server's"
    );
    assert_eq!(
        all(&response, "access-control-expose-headers"),
        ["x-secret-thing"]
    );

    let preflight = proxy
        .client()
        .request(reqwest::Method::OPTIONS, upstream.url("/json"))
        .header("origin", SPA)
        .header("access-control-request-method", "POST")
        .send()
        .await
        .unwrap();
    assert_ne!(preflight.status(), 204, "the proxy does not answer it");
    assert_eq!(upstream.hits(), 2, "both requests reached the server");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_options_request_without_request_method_is_not_a_preflight() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = proxy
        .plain_client()
        .request(reqwest::Method::OPTIONS, url(&proxy, "/json"))
        .header("origin", SPA)
        .send()
        .await
        .unwrap();
    assert_eq!(upstream.hits(), 1, "it took the normal path");
    assert_eq!(*upstream.last_method.lock().unwrap(), "OPTIONS");
    assert_eq!(
        header(&response, "access-control-allow-origin").as_deref(),
        Some(SPA)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preflight_from_a_non_local_origin_is_forwarded_like_any_request() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    root_target(&proxy, &upstream);

    let response = preflight(&proxy, "/json", "https://app.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(upstream.hits(), 1);
    assert_eq!(*upstream.last_method.lock().unwrap(), "OPTIONS");
    assert!(header(&response, "access-control-allow-origin").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preflight_from_a_non_local_origin_is_recorded_according_to_the_mode() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    root_target(&proxy, &upstream);

    preflight(&proxy, "/json", "https://app.example.com")
        .send()
        .await
        .unwrap();
    let stored = proxy
        .stored_files()
        .into_iter()
        .filter(|(p, _)| p.components().any(|c| c.as_os_str() == "responses"))
        .count();
    assert_eq!(stored, 1);
}
