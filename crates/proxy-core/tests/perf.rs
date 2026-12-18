mod common;

use std::time::{Duration, Instant};

use common::{spawn_upstream, TestProxy};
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
