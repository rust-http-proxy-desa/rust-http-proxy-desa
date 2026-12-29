mod common;

use std::time::{Duration, Instant};

use common::{spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Command, Event};
use proxy_core::targets::Target;
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn serving_from_the_cache_is_fast() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .get(upstream.url("/big?n=100000"))
        .send()
        .await
        .unwrap();
    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);

    // Warm the connection, then measure a batch (SC-006: < 100 ms each).
    client
        .get(upstream.url("/big?n=100000"))
        .send()
        .await
        .unwrap();
    let mut worst = Duration::ZERO;
    for _ in 0..20 {
        let start = Instant::now();
        let response = client
            .get(upstream.url("/big?n=100000"))
            .send()
            .await
            .unwrap();
        let body = response.bytes().await.unwrap();
        worst = worst.max(start.elapsed());
        assert_eq!(body.len(), 100_000);
    }
    assert!(
        worst < Duration::from_millis(100),
        "slowest replay took {worst:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn serving_what_is_stored_without_leaving_record_mode_is_fast() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let client = proxy.client();
    client
        .get(upstream.url("/big?n=100000"))
        .send()
        .await
        .unwrap();
    upstream.stop().await;

    // Same as above, but the mode stays Record (spec 004, SC-006).
    client
        .get(upstream.url("/big?n=100000"))
        .send()
        .await
        .unwrap();
    let mut worst = Duration::ZERO;
    for _ in 0..20 {
        let start = Instant::now();
        let response = client
            .get(upstream.url("/big?n=100000"))
            .send()
            .await
            .unwrap();
        let body = response.bytes().await.unwrap();
        worst = worst.max(start.elapsed());
        assert_eq!(body.len(), 100_000);
    }
    assert!(
        worst < Duration::from_millis(100),
        "slowest stored answer in Record mode took {worst:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mode_change_takes_effect_in_under_a_second() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let client = proxy.client();
    client.get(upstream.url("/json")).send().await.unwrap();
    assert!(proxy.stored_files().is_empty());

    let start = Instant::now();
    proxy.set_mode(Mode::Record); // sends the command and waits for the confirmation
    client.get(upstream.url("/json")).send().await.unwrap();
    let elapsed = start.elapsed();
    assert_eq!(
        proxy.stored_files().len(),
        1,
        "the very next request was recorded"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "switch + first request took {elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn serving_from_the_cache_through_a_target_is_fast() {
    let mut upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy.write_targets(
        "default",
        &targets_json(&[("/api", &format!("http://{}", upstream.addr))]),
    );
    let client = proxy.plain_client();
    let url = format!("{}/api/big?n=100000", proxy.base_url());
    client.get(&url).send().await.unwrap();
    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);

    // Warm the connection, then measure a batch (001 SC-006: < 100 ms each).
    client.get(&url).send().await.unwrap();
    let mut worst = Duration::ZERO;
    for _ in 0..20 {
        let start = Instant::now();
        let response = client.get(&url).send().await.unwrap();
        let body = response.bytes().await.unwrap();
        worst = worst.max(start.elapsed());
        assert_eq!(body.len(), 100_000);
    }
    assert!(
        worst < Duration::from_millis(100),
        "slowest replay through a target took {worst:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_target_is_effective_for_the_next_request_in_under_a_second() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());
    assert_eq!(client.get(&url).send().await.unwrap().status(), 404);

    let start = Instant::now();
    proxy
        .handle
        .send(Command::SaveTarget {
            original_prefix: None,
            target: Target {
                prefix: "/".into(),
                address: format!("http://{}", upstream.addr),
                verify_tls: true,
            },
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }));
    let response = client.get(&url).send().await.unwrap();
    let elapsed = start.elapsed();
    assert_eq!(response.status(), 200);
    assert!(
        elapsed < Duration::from_secs(1),
        "save + first request took {elapsed:?} (SC-003)"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn keeping_the_recording_up_to_date_adds_little() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let client = proxy.client();
    let url = upstream.url("/big?n=100000");
    let worst = |client: reqwest::Client, url: String| async move {
        // Warm the connection, then measure a batch.
        client
            .get(&url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        let mut worst = Duration::ZERO;
        for _ in 0..20 {
            let start = Instant::now();
            let body = client.get(&url).send().await.unwrap().bytes().await;
            worst = worst.max(start.elapsed());
            assert_eq!(body.unwrap().len(), 100_000);
        }
        worst
    };
    let passthrough = worst(client.clone(), url.clone()).await;
    proxy.set_mode(Mode::Refresh);
    // The warm-up records, so every measured request replaces the copy.
    let refresh = worst(client, url).await;
    assert!(
        refresh < passthrough + Duration::from_millis(100),
        "refresh took {refresh:?}, passthrough {passthrough:?} (SC-007)"
    );
}
