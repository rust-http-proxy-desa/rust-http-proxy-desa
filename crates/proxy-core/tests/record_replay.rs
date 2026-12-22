mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, ResponseSummary, Source, WarningKind};
use proxy_core::{Core, Mode, ProxyConfig};

/// What the app received: status, body and the `x-proxy-cache` marker.
type Received = (u16, Vec<u8>, Option<String>);

async fn send(
    client: &reqwest::Client,
    method: &str,
    url: String,
    body: &str,
    authorization: Option<&str>,
) -> Received {
    let mut request = client
        .request(method.parse().unwrap(), url)
        .body(body.to_string());
    if let Some(value) = authorization {
        request = request.header("authorization", value);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let marker = response
        .headers()
        .get("x-proxy-cache")
        .map(|v| v.to_str().unwrap().to_string());
    (status, response.bytes().await.unwrap().to_vec(), marker)
}

fn responses(proxy: &TestProxy) -> Vec<ResponseSummary> {
    proxy.handle.send(Command::ListResponses).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_))) {
        Event::ResponsesListed(list) => list,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recorded_responses_are_replayed_identically_without_network() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    let real = client
        .get(upstream.url("/json?page=1"))
        .send()
        .await
        .unwrap();
    assert_eq!(real.status(), 200);
    let real_type = real.headers()["content-type"].clone();
    let real_body = real.bytes().await.unwrap();

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);

    let replayed = client
        .get(upstream.url("/json?page=1"))
        .send()
        .await
        .unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(replayed.headers()["content-type"], real_type);
    assert_eq!(replayed.headers()["x-proxy-cache"], "HIT");
    assert_eq!(replayed.bytes().await.unwrap(), real_body);
}

#[tokio::test(flavor = "multi_thread")]
async fn replay_without_a_stored_response_is_504_miss_and_never_touches_the_network() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::ReplayOnly);
    let client = proxy.client();

    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.status(), 504);
    assert_eq!(response.headers()["x-proxy-cache"], "MISS");
    let text = response.text().await.unwrap();
    assert!(text.contains("no cached response"), "{text}");
    assert_eq!(upstream.hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn different_query_or_body_are_different_requests() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    let a = client
        .post(upstream.url("/echo?x=1"))
        .body("one")
        .send()
        .await
        .unwrap();
    let a = a.text().await.unwrap();
    let b = client
        .post(upstream.url("/echo?x=1"))
        .body("two")
        .send()
        .await
        .unwrap();
    let b = b.text().await.unwrap();
    assert_ne!(a, b);

    proxy.set_mode(Mode::ReplayOnly);
    let again = client
        .post(upstream.url("/echo?x=1"))
        .body("two")
        .send()
        .await
        .unwrap();
    assert_eq!(again.text().await.unwrap(), b);
    let other = client
        .post(upstream.url("/echo?x=2"))
        .body("two")
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 504);
}

#[tokio::test(flavor = "multi_thread")]
async fn headers_do_not_take_part_in_the_identity() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .get(upstream.url("/json"))
        .header("accept-language", "es")
        .send()
        .await
        .unwrap();
    proxy.set_mode(Mode::ReplayOnly);
    let response = client
        .get(upstream.url("/json"))
        .header("accept-language", "en")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_bodies_status_codes_and_redirects_survive_the_round_trip() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let binary = client
        .get(upstream.url("/binary"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let missing = client.get(upstream.url("/missing")).send().await.unwrap();
    assert_eq!(missing.status(), 404);
    let redirect = client.get(upstream.url("/redirect")).send().await.unwrap();
    assert_eq!(redirect.status(), 302);

    proxy.set_mode(Mode::ReplayOnly);
    let replay = client.get(upstream.url("/binary")).send().await.unwrap();
    assert_eq!(replay.bytes().await.unwrap(), binary);
    assert_eq!(
        client
            .get(upstream.url("/missing"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let redirect = client.get(upstream.url("/redirect")).send().await.unwrap();
    assert_eq!(redirect.status(), 302);
    assert_eq!(redirect.headers()["location"], "/json");
}

#[tokio::test(flavor = "multi_thread")]
async fn traffic_events_report_the_source() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Network);
    assert_eq!(entry.mode, Mode::Record);
    assert_eq!(entry.status, Some(200));

    proxy.set_mode(Mode::ReplayOnly);
    client.get(upstream.url("/json")).send().await.unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Cache);
    client.get(upstream.url("/other")).send().await.unwrap();
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Error);
    assert_eq!(entry.status, Some(504));
}

#[tokio::test(flavor = "multi_thread")]
async fn network_failure_in_record_mode_is_a_clear_502() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let url = upstream.url("/json");
    upstream.stop().await;
    let response = client.get(url).send().await.unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(response.headers()["x-proxy-cache"], "ERROR");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_response_is_stored_without_manual_steps() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    // (method, path, body, authorization): a read, a write, an error and a
    // request that carries a credential.
    let requests = [
        ("GET", "/json", "", None),
        ("POST", "/echo", "one", None),
        ("GET", "/missing", "", None),
        ("GET", "/json?auth=1", "", Some("Bearer top-secret")),
    ];
    let mut real = Vec::new();
    for (method, path, body, authorization) in requests {
        real.push(send(&client, method, upstream.url(path), body, authorization).await);
    }

    // Nothing else was done: they are all in the list already.
    let list = responses(&proxy);
    assert_eq!(list.len(), 4, "{list:?}");
    assert!(list.iter().any(|r| r.status == 404), "{list:?}");

    // And they answer without the network.
    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    for ((method, path, body, authorization), real) in requests.into_iter().zip(real) {
        let (status, bytes, marker) =
            send(&client, method, upstream.url(path), body, authorization).await;
        assert_eq!((status, bytes), (real.0, real.1), "{method} {path}");
        assert_eq!(marker.as_deref(), Some("HIT"), "{method} {path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn record_serves_what_is_stored_without_touching_the_network() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    let (status, body, marker) = send(&client, "GET", upstream.url("/json"), "", None).await;
    assert_eq!(
        (status, marker),
        (200, None),
        "the first one goes to the server"
    );
    assert_eq!(upstream.hits(), 1);

    let (again_status, again_body, again_marker) =
        send(&client, "GET", upstream.url("/json"), "", None).await;
    assert_eq!(again_status, 200);
    assert_eq!(again_body, body);
    assert_eq!(again_marker.as_deref(), Some("HIT"));
    assert_eq!(upstream.hits(), 1, "the server was not asked again");

    // Without the network, still in Record mode.
    upstream.stop().await;
    let (status, bytes, marker) = send(&client, "GET", upstream.url("/json"), "", None).await;
    assert_eq!(status, 200, "not a 502");
    assert_eq!(bytes, body);
    assert_eq!(marker.as_deref(), Some("HIT"));
}

#[tokio::test(flavor = "multi_thread")]
async fn record_serves_every_method_and_status_from_what_is_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    // (method, path, body, status): writes and error statuses are served from
    // what is stored too, and the server only sees the first one.
    let cases = [
        ("POST", "/echo", "one", 200),
        ("DELETE", "/echo/7", "", 200),
        ("GET", "/boom", "", 500),
        ("GET", "/missing", "", 404),
    ];
    for (n, (method, path, body, status)) in cases.into_iter().enumerate() {
        let first = send(&client, method, upstream.url(path), body, None).await;
        assert_eq!(
            (first.0, first.2.clone()),
            (status, None),
            "{method} {path}"
        );
        assert_eq!(upstream.hits(), n + 1, "{method} {path} reached the server");

        let second = send(&client, method, upstream.url(path), body, None).await;
        assert_eq!(second.0, status, "{method} {path}");
        assert_eq!(second.1, first.1, "{method} {path}");
        assert_eq!(second.2.as_deref(), Some("HIT"), "{method} {path}");
        assert_eq!(upstream.hits(), n + 1, "{method} {path} was served stored");
    }

    // Another body is another request: it does reach the server.
    let other = send(&client, "POST", upstream.url("/echo"), "two", None).await;
    assert_eq!(other.2, None);
    assert_eq!(upstream.hits(), cases.len() + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn in_record_mode_credentials_and_headers_do_not_take_part_in_the_identity() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();

    send(
        &client,
        "GET",
        upstream.url("/json"),
        "",
        Some("Bearer one"),
    )
    .await;
    assert_eq!(upstream.hits(), 1);

    // Other credentials and other headers: the same request.
    let again = client
        .get(upstream.url("/json"))
        .header("authorization", "Bearer two")
        .header("accept-language", "en")
        .send()
        .await
        .unwrap();
    assert_eq!(again.headers()["x-proxy-cache"], "HIT");
    assert_eq!(upstream.hits(), 1);

    // Other parameters: another request, stored apart.
    let page = send(&client, "GET", upstream.url("/json?page=2"), "", None).await;
    assert_eq!(page.2, None);
    assert_eq!(upstream.hits(), 2);
    assert_eq!(proxy.stored_files().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_corrupt_stored_file_is_ignored_by_record_and_replaced() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let real = send(&client, "GET", upstream.url("/json"), "", None).await;
    for (path, _) in proxy.stored_files() {
        std::fs::write(&path, "{ definitely not json").unwrap();
    }

    // A corrupt file counts as missing: the request goes to the server.
    let again = send(&client, "GET", upstream.url("/json"), "", None).await;
    assert_eq!((again.0, &again.1, again.2), (200, &real.1, None));
    assert_eq!(upstream.hits(), 2);
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptEntry,
                ..
            }
        )
    });

    // And its response replaced the file: it is valid again.
    proxy.set_mode(Mode::ReplayOnly);
    let hit = send(&client, "GET", upstream.url("/json"), "", None).await;
    assert_eq!((hit.0, hit.2.as_deref()), (200, Some("HIT")));
    assert_eq!(upstream.hits(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_stored_automatically_survives_restarting_the_core() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let real = send(&proxy.client(), "GET", upstream.url("/json"), "", None).await;
    upstream.stop().await;

    // A new core on the same directories, in Record mode again and without
    // the network: the stored response is still there (spec 004, FR-011).
    let TestProxy { handle, dir } = proxy;
    handle.shutdown();
    let mut config = ProxyConfig::new(dir.path().join("data"), dir.path().join("config"));
    config.port = 0;
    config.initial_mode = Mode::Record;
    let proxy = TestProxy {
        handle: Core::start(config, None).expect("core starts again"),
        dir,
    };

    let again = send(&proxy.client(), "GET", upstream.url("/json"), "", None).await;
    assert_eq!((again.0, &again.1), (real.0, &real.1));
    assert_eq!(again.2.as_deref(), Some("HIT"));
}
