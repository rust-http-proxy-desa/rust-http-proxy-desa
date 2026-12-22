mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, ResponseSummary, WarningKind};
use proxy_core::Mode;

fn responses(proxy: &TestProxy) -> Vec<ResponseSummary> {
    proxy.handle.send(Command::ListResponses).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_))) {
        Event::ResponsesListed(list) => list,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recorded_responses_are_listed_with_their_details() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    assert!(responses(&proxy).is_empty());

    let url = upstream.url("/json?page=1");
    client.get(&url).send().await.unwrap();
    client.get(upstream.url("/missing")).send().await.unwrap();

    let list = responses(&proxy);
    assert_eq!(list.len(), 2);
    let json = list.iter().find(|r| r.url == url).expect("listed");
    assert_eq!(json.method, "GET");
    assert_eq!(json.status, 200);
    assert!(!json.has_override);
    assert!(!json.url_warning);
    assert!(json.recorded_at.is_some());
    assert!(list.iter().any(|r| r.status == 404));

    proxy
        .handle
        .send(Command::GetResponse(json.key.clone()))
        .unwrap();
    let Event::ResponseDetail {
        recorded,
        edited,
        key,
    } = proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }))
    else {
        unreachable!()
    };
    assert_eq!(key, json.key);
    assert!(edited.is_none());
    let recorded = recorded.expect("recorded response");
    assert_eq!(recorded.response.body, "{\"items\":[1,2]}");
    assert!(recorded
        .response
        .headers
        .iter()
        .any(|(n, v)| n == "content-type" && v == "application/json"));
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_response_removes_it_from_the_cache() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    let key = responses(&proxy)[0].key.clone();

    proxy
        .handle
        .send(Command::DeleteResponse(key.clone()))
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if l.is_empty()));

    proxy.set_mode(Mode::ReplayOnly);
    assert_eq!(
        client
            .get(upstream.url("/json"))
            .send()
            .await
            .unwrap()
            .status(),
        504
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_stored_response_makes_record_go_to_the_network_again() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    let again = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(again.headers()["x-proxy-cache"], "HIT");
    assert_eq!(upstream.hits(), 1);

    // Deleting it is how a stored response is refreshed (spec 004, FR-006).
    let key = responses(&proxy)[0].key.clone();
    proxy.handle.send(Command::DeleteResponse(key)).unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if l.is_empty()));

    let fresh = client.get(upstream.url("/json")).send().await.unwrap();
    assert!(!fresh.headers().contains_key("x-proxy-cache"));
    assert_eq!(upstream.hits(), 2, "the server was asked again");
    assert_eq!(responses(&proxy).len(), 1, "and its response was stored");
}

#[test]
fn unknown_or_malformed_keys_do_not_crash_the_core() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .handle
        .send(Command::GetResponse("../../etc/passwd".into()))
        .unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CommandFailed,
                ..
            }
        )
    });
    proxy
        .handle
        .send(Command::DeleteResponse("zz".into()))
        .unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CommandFailed,
                ..
            }
        )
    });

    let valid_but_missing =
        proxy_core::key::RequestKey::compute("GET", "http://x/", b"").to_string();
    proxy
        .handle
        .send(Command::GetResponse(valid_but_missing))
        .unwrap();
    let Event::ResponseDetail {
        recorded, edited, ..
    } = proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }))
    else {
        unreachable!()
    };
    assert!(recorded.is_none() && edited.is_none());
}
