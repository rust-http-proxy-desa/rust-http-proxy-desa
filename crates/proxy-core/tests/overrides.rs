mod common;

use common::{spawn_upstream, FakeUpstream, TestProxy};
use proxy_core::api::{Command, Event, Source};
use proxy_core::store::StoredResponse;
use proxy_core::Mode;

/// Records `/json` and returns the stored response as the core reports it.
async fn record_json(proxy: &TestProxy, upstream: &FakeUpstream) -> StoredResponse {
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    proxy.handle.send(Command::ListResponses).unwrap();
    let Event::ResponsesListed(list) =
        proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if !l.is_empty()))
    else {
        unreachable!()
    };
    detail(proxy, &list[0].key).0.expect("recorded")
}

fn detail(proxy: &TestProxy, key: &str) -> (Option<StoredResponse>, Option<StoredResponse>) {
    while proxy.handle.try_recv().is_some() {}
    proxy
        .handle
        .send(Command::GetResponse(key.to_string()))
        .unwrap();
    let Event::ResponseDetail {
        recorded, edited, ..
    } = proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }))
    else {
        unreachable!()
    };
    (recorded.map(|b| *b), edited.map(|b| *b))
}

fn edited_copy(recorded: &StoredResponse, body: &str) -> StoredResponse {
    let mut edit = recorded.clone();
    edit.response.body = body.to_string();
    edit
}

fn save(proxy: &TestProxy, edit: &StoredResponse) {
    proxy
        .handle
        .send(Command::SaveOverride {
            key: edit.key.clone(),
            response: Box::new(edit.clone()),
        })
        .unwrap();
    // A saved edit announces both the new list and the new detail.
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)));
    proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_override_is_served_instead_of_the_recorded_response() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let recorded = record_json(&proxy, &upstream).await;
    save(&proxy, &edited_copy(&recorded, "{\"items\":[\"edited\"]}"));

    proxy.set_mode(Mode::ReplayOnly);
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.headers()["x-proxy-cache"], "OVERRIDE");
    assert_eq!(response.text().await.unwrap(), "{\"items\":[\"edited\"]}");
    let Event::Traffic(entry) =
        proxy.wait_for(|e| matches!(e, Event::Traffic(t) if t.mode == Mode::ReplayOnly))
    else {
        unreachable!()
    };
    assert_eq!(entry.source, Source::Override);

    // Also when the network is down in fallback mode.
    proxy.set_mode(Mode::CacheFallback);
    upstream.stop().await;
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.headers()["x-proxy-cache"], "OVERRIDE");
    assert_eq!(response.text().await.unwrap(), "{\"items\":[\"edited\"]}");
}

#[tokio::test(flavor = "multi_thread")]
async fn in_record_mode_the_override_is_served_and_nothing_is_rewritten() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let recorded = record_json(&proxy, &upstream).await;
    save(&proxy, &edited_copy(&recorded, "EDITED"));
    let sets = proxy.data_dir().join("sets/default");
    let recorded_path = sets.join(format!("responses/{}.json", recorded.key));
    let override_path = sets.join(format!("overrides/{}.json", recorded.key));
    let recorded_before = std::fs::read(&recorded_path).unwrap();
    let override_before = std::fs::read(&override_path).unwrap();
    let hits = upstream.hits();

    // Record mode answers with the edition and does not ask the server.
    let served = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(served.headers()["x-proxy-cache"], "OVERRIDE");
    assert_eq!(served.text().await.unwrap(), "EDITED");
    assert_eq!(upstream.hits(), hits, "the server was not asked");
    assert_eq!(std::fs::read(&recorded_path).unwrap(), recorded_before);
    assert_eq!(std::fs::read(&override_path).unwrap(), override_before);

    proxy.set_mode(Mode::ReplayOnly);
    let replay = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(replay.text().await.unwrap(), "EDITED");
}

#[tokio::test(flavor = "multi_thread")]
async fn discarding_the_override_brings_the_recorded_response_back() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let recorded = record_json(&proxy, &upstream).await;
    save(&proxy, &edited_copy(&recorded, "EDITED"));
    proxy.set_mode(Mode::ReplayOnly);
    assert_eq!(
        client
            .get(upstream.url("/json"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "EDITED"
    );

    proxy
        .handle
        .send(Command::DiscardOverride(recorded.key.clone()))
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if l.iter().all(|r| !r.has_override)));
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.headers()["x-proxy-cache"], "HIT");
    assert_eq!(response.text().await.unwrap(), "{\"items\":[1,2]}");
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_edits_are_rejected_and_the_previous_version_is_kept() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let recorded = record_json(&proxy, &upstream).await;
    save(&proxy, &edited_copy(&recorded, "GOOD"));

    let mut bad_status = edited_copy(&recorded, "BAD");
    bad_status.response.status = 99;
    let mut bad_header = edited_copy(&recorded, "BAD");
    bad_header
        .response
        .headers
        .push(("Set-Cookie".into(), "sid=1".into()));
    let mut bad_base64 = edited_copy(&recorded, "***not base64***");
    bad_base64.response.body_encoding = proxy_core::store::BodyEncoding::Base64;
    let mut bad_key = edited_copy(&recorded, "BAD");
    bad_key.key = "not-a-key".into();
    let mut mismatched = edited_copy(&recorded, "BAD");
    mismatched.key = "0".repeat(64);

    for bad in [bad_status, bad_header, bad_base64, bad_key, mismatched] {
        proxy
            .handle
            .send(Command::SaveOverride {
                key: recorded.key.clone(),
                response: Box::new(bad),
            })
            .unwrap();
        let Event::OverrideRejected { reason, .. } =
            proxy.wait_for(|e| matches!(e, Event::OverrideRejected { .. }))
        else {
            unreachable!()
        };
        assert!(!reason.is_empty());
    }

    proxy.set_mode(Mode::ReplayOnly);
    assert_eq!(
        client
            .get(upstream.url("/json"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "GOOD"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_edited_by_hand_outside_the_app_is_respected_without_restart() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let recorded = record_json(&proxy, &upstream).await;
    proxy.set_mode(Mode::ReplayOnly);
    assert_eq!(
        client
            .get(upstream.url("/json"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "{\"items\":[1,2]}"
    );

    let dir = proxy.data_dir().join("sets/default");
    std::fs::create_dir_all(dir.join("overrides")).unwrap();
    let text =
        std::fs::read_to_string(dir.join(format!("responses/{}.json", recorded.key))).unwrap();
    let edited = text.replace("{\\\"items\\\":[1,2]}", "by hand");
    assert_ne!(text, edited, "the replacement must hit the body");
    std::fs::write(dir.join(format!("overrides/{}.json", recorded.key)), edited).unwrap();

    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.headers()["x-proxy-cache"], "OVERRIDE");
    assert_eq!(response.text().await.unwrap(), "by hand");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_override_can_exist_without_a_recorded_response() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let recorded = record_json(&proxy, &upstream).await;
    save(&proxy, &edited_copy(&recorded, "ONLY-EDIT"));
    // Remove only the recorded file by hand.
    std::fs::remove_file(
        proxy
            .data_dir()
            .join(format!("sets/default/responses/{}.json", recorded.key)),
    )
    .unwrap();

    proxy.set_mode(Mode::ReplayOnly);
    let response = client.get(upstream.url("/json")).send().await.unwrap();
    assert_eq!(response.text().await.unwrap(), "ONLY-EDIT");

    proxy.handle.send(Command::ListResponses).unwrap();
    let Event::ResponsesListed(list) = proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)))
    else {
        unreachable!()
    };
    assert_eq!(list.len(), 1);
    assert!(list[0].has_override);
}

/// A compressed recording edited as text: the client gets the new body and no
/// compression it could not undo.
#[tokio::test(flavor = "multi_thread")]
async fn an_edited_compressed_response_is_served_uncompressed() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let url = upstream.url("/gzip");
    let target = proxy.client();
    let original = target.get(&url).send().await.unwrap();
    let original = original.bytes().await.unwrap();
    proxy.handle.send(Command::ListResponses).unwrap();
    let Event::ResponsesListed(list) =
        proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if !l.is_empty()))
    else {
        unreachable!()
    };
    let recorded = detail(&proxy, &list[0].key).0.expect("recorded");

    let mut edit = recorded.clone();
    let headers = proxy_core::headers::without_encoding(edit.response.headers.clone());
    edit.response = proxy_core::store::ResponseData::from_parts(200, headers, b"EDITED");
    save(&proxy, &edit);
    proxy.set_mode(Mode::ReplayOnly);
    let response = target.get(&url).send().await.unwrap();
    assert!(response.headers().get("content-encoding").is_none());
    assert_eq!(response.headers()["content-length"], "6");
    assert_eq!(response.text().await.unwrap(), "EDITED");

    proxy
        .handle
        .send(Command::DiscardOverride(recorded.key.clone()))
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if l.iter().all(|r| !r.has_override)));
    let response = target.get(&url).send().await.unwrap();
    assert_eq!(response.headers()["content-encoding"], "gzip");
    assert_eq!(response.bytes().await.unwrap(), original);
}

/// Only the status changes: the compressed bytes are served as they were.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_status_keeps_the_compressed_body_readable() {
    use std::io::Read;

    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    let url = upstream.url("/gzip");
    let original = client
        .get(&url)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    proxy.handle.send(Command::ListResponses).unwrap();
    let Event::ResponsesListed(list) =
        proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if !l.is_empty()))
    else {
        unreachable!()
    };
    let mut edit = detail(&proxy, &list[0].key).0.expect("recorded");
    edit.response.status = 500;
    save(&proxy, &edit);

    proxy.set_mode(Mode::ReplayOnly);
    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), 500);
    assert_eq!(response.headers()["content-encoding"], "gzip");
    let body = response.bytes().await.unwrap();
    assert_eq!(body, original);
    let mut text = String::new();
    flate2::read::GzDecoder::new(&body[..])
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, common::COMPRESSED_JSON);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_of_a_marked_recording_does_not_carry_the_mark() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Refresh);
    proxy
        .client()
        .get(upstream.url("/dynamic"))
        .send()
        .await
        .unwrap();
    upstream.set_dynamic(500, &[], b"broken");
    proxy
        .client()
        .get(upstream.url("/dynamic"))
        .send()
        .await
        .unwrap();
    proxy.handle.send(Command::ListResponses).unwrap();
    let Event::ResponsesListed(list) = proxy.wait_for(
        |e| matches!(e, Event::ResponsesListed(l) if l.iter().any(|r| r.refresh_failure.is_some())),
    ) else {
        unreachable!()
    };
    let recorded = detail(&proxy, &list[0].key).0.expect("recorded");
    assert!(recorded.refresh_failure.is_some());

    save(&proxy, &edited_copy(&recorded, "mine"));
    let (recorded, edited) = detail(&proxy, &list[0].key);
    assert_eq!(edited.expect("edited").refresh_failure, None);
    assert!(recorded.expect("recorded").refresh_failure.is_some());
}
