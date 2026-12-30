//! The simulated back-end answering real requests
//! (specs/012-mock-backend, contracts/mock-behavior.md).

mod common;

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use common::TestProxy;
use proxy_core::api::{Command, Event, MockRequest, WarningKind};
use proxy_core::mock::{MockEndpoint, MockId, MockMethod, MockPortError};
use proxy_core::{Core, Mode, ProxyConfig};
use reqwest::Method;

fn endpoint(method: MockMethod, path: &str, status: u16, body: &str) -> MockEndpoint {
    MockEndpoint {
        method,
        path: path.to_string(),
        status,
        body: body.to_string(),
    }
}

fn get(path: &str, body: &str) -> MockEndpoint {
    endpoint(MockMethod::Get, path, 200, body)
}

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// What the core said about the server: port, running and why not.
fn state(proxy: &TestProxy) -> (u16, bool, Option<MockPortError>) {
    match proxy.wait_for(|e| matches!(e, Event::MockServer { .. })) {
        Event::MockServer {
            port,
            running,
            error,
        } => (port, running, error),
        _ => unreachable!(),
    }
}

fn start(proxy: &TestProxy) -> u16 {
    let port = free_port();
    proxy.handle.send(Command::StartMock { port }).unwrap();
    assert_eq!(state(proxy), (port, true, None));
    port
}

fn stop(proxy: &TestProxy) {
    proxy.handle.send(Command::StopMock).unwrap();
    assert!(!state(proxy).1);
}

fn save(proxy: &TestProxy, original: Option<MockId>, endpoint: MockEndpoint) {
    proxy
        .handle
        .send(Command::SaveMockEndpoint { original, endpoint })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::MockEndpointsListed { .. }));
}

fn url(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

async fn ask(port: u16, method: Method, path: &str) -> (u16, String, String) {
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .request(method, url(port, path))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let kind = response
        .headers()
        .get("content-type")
        .map_or(String::new(), |v| v.to_str().unwrap().to_string());
    (status, kind, response.text().await.unwrap())
}

async fn body_of(port: u16, path: &str) -> String {
    ask(port, Method::GET, path).await.2
}

const JSON: &str = "application/json; charset=utf-8";
const TEXT: &str = "text/plain; charset=utf-8";

#[tokio::test(flavor = "multi_thread")]
async fn an_endpoint_answers_exactly_what_was_written() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let json = "{\n  \"b\": 1,\n  \"a\": \"ñ\"\n}\n";
    save(&proxy, None, get("/usuarios", json));
    save(
        &proxy,
        None,
        endpoint(MockMethod::Post, "/usuarios", 201, "creado"),
    );
    save(&proxy, None, get("/años", ""));
    save(
        &proxy,
        None,
        endpoint(MockMethod::Delete, "/u", 204, "nada"),
    );
    save(&proxy, None, endpoint(MockMethod::Put, "/u", 304, "nada"));
    let port = start(&proxy);

    assert_eq!(
        ask(port, Method::GET, "/usuarios/?pagina=2").await,
        (200, JSON.into(), json.into())
    );
    assert_eq!(
        ask(port, Method::POST, "/usuarios").await,
        (201, TEXT.into(), "creado".into())
    );
    assert_eq!(
        ask(port, Method::GET, "/a%C3%B1os").await,
        (200, TEXT.into(), String::new())
    );
    for (method, status) in [(Method::DELETE, 204), (Method::PUT, 304)] {
        assert_eq!(
            ask(port, method, "/u").await,
            (status, String::new(), String::new())
        );
    }
    assert_eq!(
        ask(port, Method::GET, "/Usuarios").await,
        (
            404,
            TEXT.into(),
            "mock back-end: no endpoint for GET /Usuarios".into()
        )
    );
    assert_eq!(ask(port, Method::HEAD, "/usuarios").await.0, 404);
    let options = ask(port, Method::OPTIONS, "/usuarios").await;
    assert_eq!(
        options.2,
        "mock back-end: no endpoint for OPTIONS /usuarios"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_request_body_does_not_break_the_answer() {
    let proxy = TestProxy::start(Mode::Passthrough);
    save(&proxy, None, endpoint(MockMethod::Post, "/a", 200, "ok"));
    let port = start(&proxy);
    let response = proxy
        .plain_client()
        .post(url(port, "/a"))
        .body(vec![b'x'; 1024 * 1024])
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
}

#[tokio::test(flavor = "multi_thread")]
async fn local_apps_may_read_with_every_method() {
    let proxy = TestProxy::start(Mode::Passthrough);
    for method in MockMethod::ALL {
        save(&proxy, None, endpoint(method, "/a", 200, ""));
    }
    let port = start(&proxy);
    let client = proxy.plain_client();
    let allowed = |response: &reqwest::Response| {
        response
            .headers()
            .get("access-control-allow-origin")
            .map(|v| v.to_str().unwrap().to_string())
    };
    for method in MockMethod::ALL {
        for path in ["/a", "/missing"] {
            let preflight = client
                .request(Method::OPTIONS, url(port, path))
                .header("origin", "http://localhost:5173")
                .header("access-control-request-method", method.as_str())
                .send()
                .await
                .unwrap();
            assert_eq!(preflight.status(), 204);
            assert!(allowed(&preflight).is_some());
            for (origin, expected) in [
                ("http://localhost:5173", Some("http://localhost:5173")),
                ("https://otro.com", None),
            ] {
                let method = Method::from_bytes(method.as_str().as_bytes()).unwrap();
                let response = client
                    .request(method, url(port, path))
                    .header("origin", origin)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(allowed(&response).as_deref(), expected);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ports_that_cannot_be_used_are_explained() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let fails = |port: u16, error: MockPortError| {
        proxy.handle.send(Command::StartMock { port }).unwrap();
        let (_, running, got) = state(&proxy);
        assert_eq!((running, got), (false, Some(error)), "{port}");
    };
    fails(80, MockPortError::OutOfRange);
    fails(proxy.port(), MockPortError::UsedByProxy);
    for address in [Ipv4Addr::LOCALHOST, Ipv4Addr::UNSPECIFIED] {
        let taken = TcpListener::bind((address, 0)).unwrap();
        fails(taken.local_addr().unwrap().port(), MockPortError::InUse);
    }
}

#[test]
fn stopping_closes_reused_connections_and_the_port_can_be_reused() {
    let proxy = TestProxy::start(Mode::Passthrough);
    save(&proxy, None, get("/a", "ok"));
    let port = start(&proxy);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    assert!(stream.peer_addr().unwrap().ip().is_loopback());
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let request = b"GET /a HTTP/1.1\r\nHost: x\r\n\r\n";
    stream.write_all(request).unwrap();
    let mut buffer = [0; 512];
    assert!(stream.read(&mut buffer).unwrap() > 0);

    stop(&proxy);
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    let _ = stream.write_all(request);
    assert_eq!(stream.read(&mut buffer).unwrap_or(0), 0);

    proxy.handle.send(Command::StartMock { port }).unwrap();
    assert_eq!(state(&proxy), (port, true, None));
}

#[test]
fn the_port_is_remembered_and_the_server_starts_stopped() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let port = free_port();
    proxy.handle.send(Command::SetMockPort(port)).unwrap();
    assert_eq!(state(&proxy), (port, false, None));
    proxy.handle.send(Command::SetMockPort(80)).unwrap();
    assert_eq!(
        state(&proxy),
        (port, false, Some(MockPortError::OutOfRange))
    );
    proxy.handle.send(Command::StartMock { port }).unwrap();
    assert_eq!(state(&proxy), (port, true, None));
    proxy
        .handle
        .send(Command::SetMockPort(free_port()))
        .unwrap();
    assert_eq!(state(&proxy), (port, true, None));

    let TestProxy { handle, dir } = proxy;
    handle.shutdown();
    let mut config = ProxyConfig::new(dir.path().join("data"), dir.path().join("config"));
    config.port = 0;
    let handle = Core::start(config, None).unwrap();
    let proxy = TestProxy { handle, dir };
    proxy.handle.send(Command::GetMockServer).unwrap();
    assert_eq!(state(&proxy), (port, false, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_apply_without_restarting_and_follow_the_set() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let port = start(&proxy);
    assert_eq!(ask(port, Method::GET, "/a").await.0, 404);
    save(&proxy, None, get("/a", "1"));
    assert_eq!(body_of(port, "/a").await, "1");
    let id = get("/a", "").id();
    save(&proxy, Some(id.clone()), get("/a", "2"));
    assert_eq!(body_of(port, "/a").await, "2");

    proxy
        .handle
        .send(Command::CreateSet("otro".into()))
        .unwrap();
    proxy
        .handle
        .send(Command::SelectSet("otro".into()))
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::SetsListed { active, .. } if active == "otro"));
    assert_eq!(ask(port, Method::GET, "/a").await.0, 404);

    proxy
        .handle
        .send(Command::SelectSet("default".into()))
        .unwrap();
    proxy.handle.send(Command::DeleteMockEndpoint(id)).unwrap();
    proxy.wait_for(|e| matches!(e, Event::MockEndpointsListed { .. }));
    assert_eq!(ask(port, Method::GET, "/a").await.0, 404);
}

#[test]
fn a_request_still_being_sent_ends_with_the_old_definition() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let post = |body: &str| endpoint(MockMethod::Post, "/a", 200, body);
    save(&proxy, None, post("old"));
    let port = start(&proxy);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(
            b"POST /a HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: 2\r\n\r\nx",
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    save(&proxy, Some(post("").id()), post("new"));
    stream.write_all(b"y").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.ends_with("old"), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn parameters_answer_and_a_fixed_path_wins() {
    for fixed_first in [true, false] {
        let proxy = TestProxy::start(Mode::Passthrough);
        let mut list = [
            get("/usuarios/activos", "fija"),
            get("/usuarios/:id", "uno"),
        ];
        if !fixed_first {
            list.reverse();
        }
        for e in list {
            save(&proxy, None, e);
        }
        let port = start(&proxy);
        for path in ["/usuarios/1", "/usuarios/abc"] {
            assert_eq!(body_of(port, path).await, "uno");
        }
        assert_eq!(body_of(port, "/usuarios/activos").await, "fija");
        for path in ["/usuarios", "/usuarios/1/pedidos"] {
            assert_eq!(ask(port, Method::GET, path).await.0, 404);
        }
    }
}

fn request_of(proxy: &TestProxy) -> MockRequest {
    match proxy.wait_for(|e| matches!(e, Event::MockRequest(_))) {
        Event::MockRequest(request) => request,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_request_is_reported_without_headers_or_body() {
    let proxy = TestProxy::start(Mode::Passthrough);
    save(&proxy, None, endpoint(MockMethod::Post, "/a", 201, "ok"));
    let port = start(&proxy);
    let client = proxy.plain_client();
    client
        .request(Method::OPTIONS, url(port, "/a"))
        .header("origin", "http://localhost:1")
        .header("access-control-request-method", "POST")
        .send()
        .await
        .unwrap();
    for path in ["/a?x=1", "/nada"] {
        client
            .post(url(port, path))
            .header("cookie", "CANARY-COOKIE")
            .header("authorization", "CANARY-AUTH")
            .body("CANARY-BODY")
            .send()
            .await
            .unwrap();
    }
    let first = request_of(&proxy);
    assert_eq!(
        (first.method.as_str(), first.path.as_str(), first.status),
        ("POST", "/a?x=1", 201)
    );
    assert!(first.matched && first.at.contains('T'));
    let second = request_of(&proxy);
    assert_eq!((second.path.as_str(), second.matched), ("/nada", false));
    let said = format!("{first:?}{second:?}");
    assert!(!said.contains("CANARY"));
    for (path, text) in proxy.stored_files() {
        assert!(!text.contains("CANARY"), "{path:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_file_answers_404_and_warns() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let port = start(&proxy);
    std::fs::write(
        proxy.data_dir().join("sets/default/mock-endpoints.json"),
        "{",
    )
    .unwrap();
    assert_eq!(ask(port, Method::GET, "/a").await.0, 404);
    proxy.wait_for(
        |e| matches!(e, Event::Warning { kind, .. } if *kind == WarningKind::CorruptMockEndpoints),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_hundred_endpoints_answer_at_once() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let body = format!("\"{}\"", "x".repeat(10 * 1024));
    let list: Vec<_> = (0..200).map(|i| get(&format!("/e{i}"), &body)).collect();
    proxy.handle.send(Command::ListMockEndpoints).unwrap();
    proxy.wait_for(|e| matches!(e, Event::MockEndpointsListed { .. }));
    let file = serde_json::json!({ "schema_version": 1, "endpoints": list });
    std::fs::write(
        proxy.data_dir().join("sets/default/mock-endpoints.json"),
        file.to_string(),
    )
    .unwrap();
    let port = start(&proxy);
    let client = proxy.plain_client();
    let mut times = Vec::new();
    for _ in 0..20 {
        let began = Instant::now();
        let response = client.get(url(port, "/e199")).send().await.unwrap();
        assert_eq!(response.bytes().await.unwrap().len(), body.len());
        times.push(began.elapsed());
    }
    times.sort();
    assert!(times[10] < Duration::from_millis(100), "{:?}", times[10]);
}

#[tokio::test(flavor = "multi_thread")]
async fn they_follow_the_data_folder_and_survive_a_restart() {
    let proxy = TestProxy::start(Mode::Passthrough);
    save(&proxy, None, get("/a", "kept"));
    let port = start(&proxy);
    let other = proxy.dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    proxy
        .handle
        .send(Command::ChangeDataDir {
            path: other,
            plan: proxy_core::location::Plan::Copy,
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::DataDirChanged));
    proxy.wait_for(|e| matches!(e, Event::MockEndpointsListed { .. }));
    assert_eq!(body_of(port, "/a").await, "kept", "it was copied");
    let id = get("/a", "").id();
    save(&proxy, Some(id), get("/a", "in the new folder"));
    assert_eq!(body_of(port, "/a").await, "in the new folder");

    let TestProxy { handle, dir } = proxy;
    handle.shutdown();
    let mut config = ProxyConfig::new(dir.path().join("other"), dir.path().join("config"));
    config.port = 0;
    let handle = Core::start(config, None).unwrap();
    let proxy = TestProxy { handle, dir };
    let port = start(&proxy);
    assert_eq!(body_of(port, "/a").await, "in the new folder");
}
