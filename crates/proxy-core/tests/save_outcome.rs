//! What the core says happened to the stored copy of each response
//! (specs/004-auto-save-recording, data-model.md, decision table).

mod common;

use common::{next_entry, spawn_upstream, TestProxy};
use proxy_core::api::{Command, Event, NotStoredReason, SaveOutcome, Source, WarningKind};
use proxy_core::store::ResponseData;
use proxy_core::Mode;

/// The exchange the inspector keeps says the same as the traffic entry.
fn assert_same_in_the_exchange(proxy: &TestProxy, entry: &proxy_core::api::TrafficEntry) {
    let exchange = proxy.exchange(entry.id).expect("the exchange is kept");
    assert_eq!(exchange.save, entry.save);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_request_in_record_mode_is_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();

    let entry = next_entry(&proxy);
    assert_eq!(entry.save, SaveOutcome::Stored);
    assert_eq!(entry.source, Source::Network);
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_with_credentials_is_stored_too() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy
        .client()
        .get(upstream.url("/json"))
        .header("authorization", "Bearer top-secret")
        .send()
        .await
        .unwrap();

    let entry = next_entry(&proxy);
    assert_eq!(entry.save, SaveOutcome::Stored);
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_request_is_already_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    next_entry(&proxy);

    client.get(upstream.url("/json")).send().await.unwrap();
    let entry = next_entry(&proxy);
    assert_eq!(entry.save, SaveOutcome::AlreadyStored);
    assert_eq!(entry.source, Source::Cache);
    assert_eq!(upstream.hits(), 1, "the server was not asked");
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_over_the_limit_is_not_stored() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start_with(Mode::Record, |c| c.max_body_bytes = 1000);
    let response = proxy
        .client()
        .get(upstream.url("/big?n=5000"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.bytes().await.unwrap().len(),
        5000,
        "the app gets it all"
    );

    // The warning arrives before the entry.
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::BodyTooLarge,
                ..
            }
        )
    });
    let entry = next_entry(&proxy);
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::TooLarge)
    );
    assert_eq!(entry.source, Source::Network);
    assert!(proxy.stored_files().is_empty());
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_from_the_server_is_not_stored() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let url = upstream.url("/json");
    upstream.stop().await;

    let response = proxy.client().get(url).send().await.unwrap();
    assert_eq!(response.status(), 502);

    let entry = next_entry(&proxy);
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::NoResponse)
    );
    assert_eq!(entry.source, Source::Error);
    assert!(proxy.stored_files().is_empty());
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edition_is_already_stored_too() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    let first = next_entry(&proxy);

    let original = proxy.exchange(first.id).unwrap();
    let edition = original
        .to_stored(ResponseData::from_parts(
            418,
            vec![("content-type".to_string(), "application/json".to_string())],
            br#"{"edited":true}"#,
        ))
        .expect("the entry has a key");
    proxy
        .handle
        .send(Command::SaveOverride {
            key: edition.key.clone(),
            response: Box::new(edition),
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)));
    proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }));

    let served = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(served.status(), 418);
    let entry = next_entry(&proxy);
    assert_eq!(entry.source, Source::Override);
    assert_eq!(entry.save, SaveOutcome::AlreadyStored);
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_write_is_not_stored_and_the_app_still_gets_the_response() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);

    // A file where the directory of the responses should be: creating the
    // directory (and so writing into it) fails on every system.
    let responses = proxy.data_dir().join("sets/default/responses");
    let _ = std::fs::remove_dir_all(&responses);
    std::fs::create_dir_all(responses.parent().unwrap()).unwrap();
    std::fs::write(&responses, b"not a directory").unwrap();

    let response = proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), "{\"items\":[1,2]}");

    // Reading the broken directory may warn too, so only this one is awaited.
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CommandFailed,
                ..
            }
        )
    });
    let entry = next_entry(&proxy);
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::WriteFailed)
    );
    assert_eq!(entry.source, Source::Network);
    assert_same_in_the_exchange(&proxy, &entry);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_modes_never_record() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    next_entry(&proxy);

    for mode in [Mode::ReplayOnly, Mode::CacheFallback, Mode::Passthrough] {
        proxy.set_mode(mode);
        client.get(upstream.url("/json")).send().await.unwrap();
        let entry = next_entry(&proxy);
        assert_eq!(entry.save, SaveOutcome::NotRecording, "{mode:?}");
        assert_same_in_the_exchange(&proxy, &entry);
    }

    // A miss in replay mode (504) is not a recording either.
    proxy.set_mode(Mode::ReplayOnly);
    let miss = client.get(upstream.url("/other")).send().await.unwrap();
    assert_eq!(miss.status(), 504);
    let entry = next_entry(&proxy);
    assert_eq!(entry.source, Source::Error);
    assert_eq!(entry.save, SaveOutcome::NotRecording);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_of_the_proxy_itself_is_not_recorded() {
    let proxy = TestProxy::start(Mode::Record);

    let response = proxy
        .plain_client()
        .get(format!("{}/nowhere", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);

    let entry = next_entry(&proxy);
    assert_eq!(entry.key, None, "the proxy answered by itself");
    assert_eq!(entry.save, SaveOutcome::NotRecording);
    assert_same_in_the_exchange(&proxy, &entry);
}
