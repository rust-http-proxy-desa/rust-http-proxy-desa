//! The "refresh" mode: the network first, and what it answers keeps the
//! recording up to date (specs/010-refresh-cache-mode).

mod common;

use common::{next_entry, spawn_upstream, FakeUpstream, TestProxy};
use proxy_core::api::{
    Command, Event, NotStoredReason, SaveOutcome, Source, TrafficEntry, WarningKind,
};
use proxy_core::store::StoredResponse;
use proxy_core::Mode;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// What the app got.
struct Got {
    status: u16,
    tag: Option<String>,
    body: Vec<u8>,
}

async fn send(proxy: &TestProxy, request: reqwest::RequestBuilder) -> (Got, TrafficEntry) {
    let response = request.send().await.unwrap();
    let got = Got {
        status: response.status().as_u16(),
        tag: response
            .headers()
            .get("x-proxy-cache")
            .map(|v| v.to_str().unwrap().to_string()),
        body: response.bytes().await.unwrap().to_vec(),
    };
    (got, next_entry(proxy))
}

async fn get(proxy: &TestProxy, url: &str) -> (Got, TrafficEntry) {
    send(proxy, proxy.client().get(url)).await
}

async fn started() -> (TestProxy, FakeUpstream) {
    let upstream = spawn_upstream().await;
    (TestProxy::start(Mode::Refresh), upstream)
}

/// The recordings on disk, parsed.
fn recordings(proxy: &TestProxy) -> Vec<StoredResponse> {
    proxy
        .stored_files()
        .into_iter()
        .filter(|(path, _)| path.parent().is_some_and(|p| p.ends_with("responses")))
        .map(|(_, text)| serde_json::from_str(&text).unwrap())
        .collect()
}

/// The body of the only recording.
fn recorded_body(proxy: &TestProxy) -> Vec<u8> {
    let all = recordings(proxy);
    assert_eq!(all.len(), 1, "one recording");
    all[0].response.body_bytes().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_latest_version_is_served_once_the_network_is_gone() {
    let (proxy, mut upstream) = started().await;
    let url = upstream.url("/dynamic");

    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(
        (got.body.as_slice(), got.tag.as_deref()),
        (&b"v1"[..], None)
    );
    assert_eq!(
        (entry.save, entry.source),
        (SaveOutcome::Stored, Source::Network)
    );

    upstream.set_dynamic(200, &[], b"v2");
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(
        (got.body.as_slice(), got.tag.as_deref()),
        (&b"v2"[..], None)
    );
    assert_eq!(entry.save, SaveOutcome::Updated);
    assert_eq!(upstream.hits(), 2);

    upstream.stop().await;
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body, b"v2");
    assert_eq!(got.tag.as_deref(), Some("HIT"));
    assert_eq!(
        (entry.save, entry.source),
        (SaveOutcome::ServedAfterFailure, Source::Cache)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_network_and_nothing_stored_is_a_502() {
    let (proxy, mut upstream) = started().await;
    let url = upstream.url("/dynamic");
    upstream.stop().await;
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!((got.status, got.tag.as_deref()), (502, Some("ERROR")));
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::NoResponse)
    );
    assert!(proxy.stored_files().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_is_never_touched_and_wins_without_network() {
    let (proxy, mut upstream) = started().await;
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;

    let set = proxy.data_dir().join("sets").join("default");
    let file = std::fs::read_dir(set.join("responses"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let mut edit = recordings(&proxy).remove(0);
    edit.response.body = "mine".into();
    edit.recorded_at = None;
    edit.edited_at = Some("2026-12-29T10:00:00Z".into());
    std::fs::create_dir_all(set.join("overrides")).unwrap();
    let edit_path = set.join("overrides").join(file.file_name());
    std::fs::write(&edit_path, serde_json::to_vec_pretty(&edit).unwrap()).unwrap();
    let before = std::fs::read(&edit_path).unwrap();

    upstream.set_dynamic(200, &[], b"v2");
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body, b"v2");
    assert_eq!(entry.save, SaveOutcome::Updated);
    assert_eq!(std::fs::read(&edit_path).unwrap(), before);
    assert_eq!(recorded_body(&proxy), b"v2");

    upstream.stop().await;
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body, b"mine");
    assert_eq!(got.tag.as_deref(), Some("OVERRIDE"));
    assert_eq!(entry.source, Source::Override);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_error_never_replaces_a_good_recording() {
    for status in [500, 401] {
        let (proxy, mut upstream) = started().await;
        let url = upstream.url("/dynamic");
        get(&proxy, &url).await;
        upstream.set_dynamic(status, &[], b"broken");
        let (got, entry) = get(&proxy, &url).await;
        assert_eq!((got.status, got.body.as_slice()), (status, &b"broken"[..]));
        assert_eq!(entry.save, SaveOutcome::KeptAfterError);
        assert_eq!(recorded_body(&proxy), b"v1");
        upstream.stop().await;
        assert_eq!(get(&proxy, &url).await.0.body, b"v1");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_is_stored_when_there_is_nothing_good_and_then_replaced() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    upstream.set_dynamic(500, &[], b"first");
    assert_eq!(get(&proxy, &url).await.1.save, SaveOutcome::Stored);
    upstream.set_dynamic(503, &[], b"second");
    assert_eq!(get(&proxy, &url).await.1.save, SaveOutcome::Updated);
    assert_eq!(recorded_body(&proxy), b"second");
    upstream.set_dynamic(200, &[], b"good");
    assert_eq!(get(&proxy, &url).await.1.save, SaveOutcome::Updated);
    assert_eq!(recorded_body(&proxy), b"good");
}

#[tokio::test(flavor = "multi_thread")]
async fn not_modified_and_partial_answers_leave_the_content_alone() {
    for (status, outcome) in [
        (304, SaveOutcome::NotModified),
        (206, SaveOutcome::NotStored(NotStoredReason::Partial)),
    ] {
        let (proxy, upstream) = started().await;
        let url = upstream.url("/dynamic");
        get(&proxy, &url).await;
        upstream.set_dynamic(status, &[], b"pi");
        let (got, entry) = get(&proxy, &url).await;
        assert_eq!(got.status, status);
        assert_eq!(entry.save, outcome);
        assert_eq!(recorded_body(&proxy), b"v1");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn not_modified_and_partial_answers_store_nothing_by_themselves() {
    for (status, reason) in [
        (304, NotStoredReason::NotModified),
        (206, NotStoredReason::Partial),
    ] {
        let (proxy, upstream) = started().await;
        upstream.set_dynamic(status, &[], b"pi");
        let (_, entry) = get(&proxy, &upstream.url("/dynamic")).await;
        assert_eq!(entry.save, SaveOutcome::NotStored(reason));
        assert!(proxy.stored_files().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_response_too_large_keeps_the_previous_copy() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start_with(Mode::Refresh, |config| config.max_body_bytes = 16);
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;
    upstream.set_dynamic(200, &[], &[b'x'; 100]);
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body.len(), 100);
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::TooLarge)
    );
    assert_eq!(recorded_body(&proxy), b"v1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_body_is_a_network_failure() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/x", listener.local_addr().unwrap());
    tokio::spawn(async move {
        for reply in [
            "HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nwhole",
            "HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\ncut",
        ] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).await.unwrap();
            stream.write_all(reply.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    });
    let proxy = TestProxy::start(Mode::Refresh);
    assert_eq!(get(&proxy, &url).await.0.body, b"whole");
    let (got, entry) = get(&proxy, &url).await;
    assert_eq!(got.body, b"whole");
    assert_eq!(entry.save, SaveOutcome::ServedAfterFailure);
    assert_eq!(recorded_body(&proxy), b"whole");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_write_keeps_the_previous_copy() {
    use std::os::unix::fs::PermissionsExt;

    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;
    let dir = proxy.data_dir().join("sets/default/responses");
    let mode = |bits| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(bits));
    mode(0o500).unwrap();
    upstream.set_dynamic(200, &[], b"v2");
    let (got, entry) = get(&proxy, &url).await;
    mode(0o700).unwrap();
    assert_eq!(got.body, b"v2");
    assert_eq!(
        entry.save,
        SaveOutcome::NotStored(NotStoredReason::WriteFailed)
    );
    assert_eq!(recorded_body(&proxy), b"v1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_recording_is_reported_and_replaced() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;
    let (path, _) = proxy.stored_files().remove(0);
    std::fs::write(&path, "not json").unwrap();
    proxy.client().get(&url).send().await.unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptEntry,
                ..
            }
        )
    });
    assert_eq!(next_entry(&proxy).save, SaveOutcome::Stored);
    assert_eq!(recorded_body(&proxy), b"v1");
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_reach_the_server_and_each_body_has_its_own_entry() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/post");
    for body in ["a", "b", "a"] {
        send(&proxy, proxy.client().post(&url).body(body)).await;
    }
    assert_eq!(upstream.hits(), 3);
    assert_eq!(recordings(&proxy).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn simultaneous_identical_requests_leave_one_whole_copy() {
    let (proxy, upstream) = started().await;
    upstream.set_dynamic(200, &[], &vec![b'z'; 200_000]);
    let url = upstream.url("/dynamic");
    let client = proxy.client();
    let requests: Vec<_> = (0..20)
        .map(|_| {
            let (client, url) = (client.clone(), url.clone());
            tokio::spawn(async move { client.get(url).send().await.unwrap().bytes().await })
        })
        .collect();
    for request in requests {
        assert_eq!(request.await.unwrap().unwrap().len(), 200_000);
    }
    for _ in 0..20 {
        let save = next_entry(&proxy).save;
        assert!(
            matches!(save, SaveOutcome::Stored | SaveOutcome::Updated),
            "{save:?}"
        );
    }
    assert_eq!(recorded_body(&proxy).len(), 200_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn credentials_are_never_written_or_emitted() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    upstream.set_dynamic(200, &[("set-cookie", "sid=CANARY-SET")], b"v1");
    let mut events = Vec::new();
    for _ in 0..2 {
        let request = proxy
            .client()
            .get(&url)
            .header("cookie", "a=CANARY-COOKIE")
            .header("authorization", "Bearer CANARY-AUTH")
            .header("proxy-authorization", "Basic CANARY-PROXY");
        request.send().await.unwrap();
        events.push(next_entry(&proxy));
    }
    let text = format!("{events:?}{:?}", proxy.stored_files());
    assert!(!text.contains("CANARY"), "{text}");
    assert_eq!(events[1].save, SaveOutcome::Updated);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_in_the_address_is_announced_only_when_first_stored() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic?token=x");
    let warned = |e: &Event| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::UrlLooksSecret,
                ..
            }
        )
    };
    proxy.client().get(&url).send().await.unwrap();
    proxy.wait_for(warned);
    next_entry(&proxy);
    proxy.client().get(&url).send().await.unwrap();
    let event = proxy.wait_for(|e| warned(e) || matches!(e, Event::Traffic(_)));
    assert!(matches!(event, Event::Traffic(_)), "{event:?}");
}

/// The bytes of the only recording.
fn recorded_file(proxy: &TestProxy) -> String {
    let files = proxy.stored_files();
    assert_eq!(files.len(), 1, "one recording");
    files[0].1.clone()
}

fn mark_of(proxy: &TestProxy) -> Option<u16> {
    recordings(proxy)[0]
        .refresh_failure
        .as_ref()
        .map(|m| m.status)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_copy_is_marked_until_the_server_answers_well_again() {
    for good in [200, 304] {
        let (proxy, upstream) = started().await;
        let url = upstream.url("/dynamic");
        get(&proxy, &url).await;
        let before = recordings(&proxy).remove(0);

        upstream.set_dynamic(500, &[("x-canary", "CANARY-HEADER")], b"CANARY-BODY");
        assert_eq!(get(&proxy, &url).await.1.save, SaveOutcome::KeptAfterError);
        let marked = recordings(&proxy).remove(0);
        let mark = marked.refresh_failure.clone().expect("marked");
        assert_eq!(mark.status, 500);
        assert!(mark.at.ends_with('Z'), "{}", mark.at);
        let mut unmarked = marked;
        unmarked.refresh_failure = None;
        assert_eq!(unmarked, before, "only the mark changes");
        assert!(!recorded_file(&proxy).contains("CANARY"));

        upstream.set_dynamic(503, &[], b"again");
        get(&proxy, &url).await;
        assert_eq!(mark_of(&proxy), Some(503));

        upstream.set_dynamic(good, &[], b"v1");
        get(&proxy, &url).await;
        assert_eq!(mark_of(&proxy), None, "{good}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_304_without_a_mark_does_not_rewrite_the_file() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;
    let path = proxy.stored_files()[0].0.clone();
    let written = || std::fs::metadata(&path).unwrap().modified().unwrap();
    let before = written();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    upstream.set_dynamic(304, &[], b"");
    assert_eq!(get(&proxy, &url).await.1.save, SaveOutcome::NotModified);
    assert_eq!(written(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_answer_of_the_server_changes_the_mark() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start_with(Mode::Refresh, |config| config.max_body_bytes = 16);
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;
    // A huge error still marks.
    upstream.set_dynamic(500, &[], &[b'x'; 100]);
    assert_eq!(get(&proxy, &url).await.1.save, SaveOutcome::KeptAfterError);
    let marked = recorded_file(&proxy);
    for (status, body) in [(206, &b"pi"[..]), (200, &[b'x'; 100][..])] {
        upstream.set_dynamic(status, &[], body);
        get(&proxy, &url).await;
        assert_eq!(recorded_file(&proxy), marked, "{status}");
    }
    let mut upstream = upstream;
    upstream.stop().await;
    let (got, _) = get(&proxy, &url).await;
    assert_eq!(recorded_file(&proxy), marked);
    // What the app gets does not depend on the mark.
    assert_eq!((got.status, got.body.as_slice()), (200, &b"v1"[..]));
    assert_eq!(got.tag.as_deref(), Some("HIT"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_over_an_error_leaves_no_mark() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    upstream.set_dynamic(500, &[], b"one");
    get(&proxy, &url).await;
    assert_eq!(mark_of(&proxy), None);
    upstream.set_dynamic(404, &[], b"two");
    get(&proxy, &url).await;
    assert_eq!(mark_of(&proxy), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_carries_the_mark_and_deleting_forgets_it() {
    let (proxy, upstream) = started().await;
    let url = upstream.url("/dynamic");
    get(&proxy, &url).await;
    upstream.set_dynamic(500, &[], b"broken");
    get(&proxy, &url).await;

    let listed = || {
        proxy.handle.send(Command::ListResponses).unwrap();
        let Event::ResponsesListed(list) =
            proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)))
        else {
            unreachable!()
        };
        list
    };
    let list = listed();
    assert_eq!(
        list[0].refresh_failure.as_ref().map(|m| m.status),
        Some(500)
    );

    // With an edit on top, the mark of the recording is still listed.
    let set = proxy.data_dir().join("sets").join("default");
    let mut edit = recordings(&proxy).remove(0);
    edit.refresh_failure = None;
    edit.recorded_at = None;
    edit.edited_at = Some("2026-12-29T10:00:00Z".into());
    std::fs::create_dir_all(set.join("overrides")).unwrap();
    std::fs::write(
        set.join("overrides").join(format!("{}.json", edit.key)),
        serde_json::to_vec(&edit).unwrap(),
    )
    .unwrap();
    let list = listed();
    assert!(list[0].has_override);
    assert_eq!(
        list[0].refresh_failure.as_ref().map(|m| m.status),
        Some(500)
    );

    proxy
        .handle
        .send(Command::DeleteResponse(edit.key.clone()))
        .unwrap();
    upstream.set_dynamic(200, &[], b"v1");
    get(&proxy, &url).await;
    assert_eq!(mark_of(&proxy), None);
}
