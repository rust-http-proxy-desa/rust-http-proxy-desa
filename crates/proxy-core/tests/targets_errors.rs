//! Broken or dangerous `targets.json` files edited by hand
//! (specs/002-upstream-targets, contracts/proxy-behavior.md §2 and §3).

mod common;

use std::time::Duration;

use common::{spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Event, WarningKind};
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_points_to_the_proxy_itself_is_a_508_and_is_never_forwarded() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    let own = format!("http://127.0.0.1:{}", proxy.port());
    proxy.write_targets("default", &targets_json(&[("/", &own)]));

    let response = tokio::time::timeout(
        Duration::from_secs(5),
        proxy
            .plain_client()
            .get(format!("{}/x", proxy.base_url()))
            .send(),
    )
    .await
    .expect("the proxy does not loop")
    .unwrap();
    assert_eq!(response.status(), 508);
    assert_eq!(response.headers()["x-proxy-cache"], "ERROR");
    assert_eq!(upstream.hits(), 0);
    assert!(proxy
        .stored_files()
        .iter()
        .all(|(path, _)| path.ends_with("targets.json")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_targets_file_warns_and_is_treated_as_no_targets() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", "{ this is not json");
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());

    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["x-proxy-cache"], "NO-TARGET");
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptTargets,
                ..
            }
        )
    });

    // The proxy keeps running and recovers as soon as the file is fixed.
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}", upstream.addr))]),
    );
    assert_eq!(client.get(&url).send().await.unwrap().status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_with_credentials_written_by_hand_is_never_used() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://user:secret@{}", upstream.addr))]),
    );

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(upstream.hits(), 0);
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CorruptTargets,
                ..
            }
        )
    });
}
