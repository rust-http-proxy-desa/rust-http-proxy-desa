//! The proxy and the simulated back-end at the same time, and neither one
//! depending on the other (specs/012-mock-backend, FR-006, FR-026).

mod common;

use std::net::{Ipv4Addr, TcpListener};

use common::{simulate, spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Command, Event, ProxyBindError};
use proxy_core::endpoints::Endpoint;
use proxy_core::mock::{MockEndpoint, MockMethod, MockPortError};
use proxy_core::simulation::Fault;
use proxy_core::{Core, Mode, ProxyConfig, StartError};

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn save(proxy: &TestProxy, path: &str, body: &str) {
    proxy
        .handle
        .send(Command::SaveMockEndpoint {
            original: None,
            endpoint: MockEndpoint {
                method: MockMethod::Get,
                path: path.into(),
                status: 200,
                body: body.into(),
            },
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::MockEndpointsListed { .. }));
}

fn start_mock(proxy: &TestProxy) -> u16 {
    let port = free_port();
    proxy.handle.send(Command::StartMock { port }).unwrap();
    proxy.wait_for(|e| matches!(e, Event::MockServer { running: true, .. }));
    port
}

async fn body_of(client: &reqwest::Client, url: String) -> String {
    client.get(url).send().await.unwrap().text().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn both_answer_at_once_and_one_does_not_affect_the_other() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    save(&proxy, "/dynamic", "simulado");
    let mock = start_mock(&proxy);
    let mock_url = format!("http://127.0.0.1:{mock}/dynamic");
    let client = proxy.client();
    let plain = proxy.plain_client();

    let mut both = tokio::task::JoinSet::new();
    for _ in 0..50 {
        let (client, plain) = (client.clone(), plain.clone());
        let (real, mock) = (upstream.url("/dynamic"), mock_url.clone());
        both.spawn(async move { assert_eq!(body_of(&client, real).await, "v1") });
        both.spawn(async move { assert_eq!(body_of(&plain, mock).await, "simulado") });
    }
    while let Some(done) = both.join_next().await {
        done.unwrap();
    }

    // Nothing of the proxy reaches the simulated answers.
    proxy.write_targets("default", &targets_json(&[("/", &upstream.url(""))]));
    simulate(&proxy, "/", 0, Some(Fault::ServerError));
    proxy
        .handle
        .send(Command::SetEndpoint {
            endpoint: Endpoint::of("GET", &mock_url).unwrap(),
            marked: true,
        })
        .unwrap();
    for mode in Mode::ALL {
        proxy.set_mode(mode);
        assert_eq!(
            body_of(&plain, mock_url.clone()).await,
            "simulado",
            "{mode}"
        );
    }
    proxy.handle.send(Command::ListResponses).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_) | Event::Traffic(_))) {
        Event::ResponsesListed(list) => assert!(list.is_empty(), "{list:?}"),
        other => panic!("{other:?}"),
    }

    proxy.handle.send(Command::ClearSimulations).unwrap();
    proxy.set_mode(Mode::Passthrough);
    proxy.handle.send(Command::StopMock).unwrap();
    proxy.wait_for(|e| matches!(e, Event::MockServer { running: false, .. }));
    assert_eq!(body_of(&client, upstream.url("/dynamic")).await, "v1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_may_point_to_the_simulated_server() {
    let proxy = TestProxy::start(Mode::Record);
    save(&proxy, "/x", "simulado");
    let mock = start_mock(&proxy);
    proxy.write_targets(
        "default",
        &targets_json(&[("/api", &format!("http://127.0.0.1:{mock}"))]),
    );
    let url = format!("{}/api/x", proxy.base_url());
    assert_eq!(body_of(&proxy.plain_client(), url).await, "simulado");
    proxy.handle.send(Command::ListResponses).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::ResponsesListed(list) if !list.is_empty())) {
        Event::ResponsesListed(list) => assert_eq!(list.len(), 1),
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_simulated_server_works_while_the_proxy_port_is_taken() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    let proxy = TestProxy::start_with(Mode::Passthrough, |config| {
        config.port = port;
        config.run_without_proxy = true;
    });
    proxy.wait_for(
        |e| matches!(e, Event::ProxyFailed { port: p, error: ProxyBindError::InUse } if *p == port),
    );
    assert_eq!(proxy.port(), 0);
    proxy.handle.send(Command::ListSets).unwrap();
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
    save(&proxy, "/a", "ok");
    proxy.handle.send(Command::StartMock { port }).unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::MockServer {
                running: false,
                error: Some(MockPortError::UsedByProxy),
                ..
            }
        )
    });
    let mock = start_mock(&proxy);
    let url = format!("http://127.0.0.1:{mock}/a");
    let client = proxy.plain_client();
    assert_eq!(body_of(&client, url.clone()).await, "ok");

    drop(taken);
    proxy.handle.send(Command::StartProxy { port }).unwrap();
    proxy.wait_for(|e| matches!(e, Event::Started { port: p } if *p == port));
    assert_eq!(proxy.port(), port);
    assert_eq!(body_of(&client, url.clone()).await, "ok");

    // Already listening: nothing happens.
    proxy
        .handle
        .send(Command::StartProxy { port: free_port() })
        .unwrap();
    proxy.handle.send(Command::ListSets).unwrap();
    match proxy.wait_for(|e| {
        matches!(
            e,
            Event::Started { .. } | Event::ProxyFailed { .. } | Event::SetsListed { .. }
        )
    }) {
        Event::SetsListed { .. } => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn without_the_option_a_taken_port_stops_the_start() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut config = ProxyConfig::new(dir.path().join("data"), dir.path().join("config"));
    config.port = taken.local_addr().unwrap().port();
    assert!(matches!(
        Core::start(config, None),
        Err(StartError::PortInUse(_))
    ));
}
