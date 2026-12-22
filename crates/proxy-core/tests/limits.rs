mod common;

use common::{spawn_upstream, TestProxy};
use proxy_core::api::{Event, NotStoredReason, SaveOutcome, WarningKind};
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn a_body_over_the_limit_is_forwarded_but_not_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start_with(Mode::Record, |c| c.max_body_bytes = 1000);
    let client = proxy.client();

    let big = client
        .get(upstream.url("/big?n=5000"))
        .send()
        .await
        .unwrap();
    assert_eq!(big.status(), 200);
    assert_eq!(
        big.bytes().await.unwrap().len(),
        5000,
        "the app still gets the whole body"
    );
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::BodyTooLarge,
                ..
            }
        )
    });
    assert!(proxy.stored_files().is_empty());
    // The reason travels in the traffic entry (spec 004, FR-007).
    let Event::Traffic(entry) = proxy.wait_for(|e| matches!(e, Event::Traffic(_))) else {
        unreachable!()
    };
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::TooLarge)
    );

    let small = client.get(upstream.url("/big?n=500")).send().await.unwrap();
    assert_eq!(small.bytes().await.unwrap().len(), 500);
    assert_eq!(proxy.stored_files().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_exactly_at_the_limit_is_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start_with(Mode::Record, |c| c.max_body_bytes = 1000);
    proxy
        .client()
        .get(upstream.url("/big?n=1000"))
        .send()
        .await
        .unwrap();
    assert_eq!(proxy.stored_files().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_corrupt_cache_file_is_ignored_with_a_warning_and_the_proxy_keeps_working() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    client.get(upstream.url("/missing")).send().await.unwrap();
    for (path, _) in proxy.stored_files() {
        if std::fs::read_to_string(&path).unwrap().contains("/json") {
            std::fs::write(&path, "{ definitely not json").unwrap();
        }
    }

    proxy.set_mode(Mode::ReplayOnly);
    let corrupt = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(corrupt.status(), 504, "a corrupt entry counts as missing");
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptEntry,
                ..
            }
        )
    });

    let fine = client.get(upstream.url("/missing")).send().await.unwrap();
    assert_eq!(fine.status(), 404);
    assert_eq!(fine.headers()["x-proxy-cache"], "HIT");

    // Listing also survives the corrupt file.
    proxy
        .handle
        .send(proxy_core::api::Command::ListResponses)
        .unwrap();
    let Event::ResponsesListed(list) = proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)))
    else {
        unreachable!()
    };
    assert_eq!(list.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relative_request_without_a_target_gets_a_404_no_target() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let proxy = TestProxy::start(Mode::Passthrough);
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    stream
        .write_all(b"GET /not-absolute HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 404"), "{reply}");
    assert!(
        reply.to_lowercase().contains("x-proxy-cache: no-target"),
        "{reply}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_with_a_bad_form_gets_a_clear_400_not_a_crash() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let proxy = TestProxy::start(Mode::Passthrough);
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    // Asterisk-form: neither an absolute URL nor a path, so there is nothing to route.
    stream
        .write_all(b"OPTIONS * HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 400"), "{reply}");
    assert!(reply.contains("absolute URL"), "{reply}");
}
