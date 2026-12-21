//! Per-target certificate verification
//! (specs/002-upstream-targets, user story 3, FR-015 and SC-010).
//!
//! The proxy does not trust the CA of the test server, so it plays the part
//! of a self-signed server.

mod common;

use common::{spawn_tls_upstream, TestProxy};
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::targets::Target;
use proxy_core::Mode;

fn target(prefix: &str, address: &str, verify_tls: bool) -> Target {
    Target {
        prefix: prefix.to_string(),
        address: address.to_string(),
        verify_tls,
    }
}

fn save(proxy: &TestProxy, target: Target) {
    proxy
        .handle
        .send(Command::SaveTarget {
            original_prefix: None,
            target,
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }));
}

fn certificate_warning(event: &Event) -> bool {
    matches!(
        event,
        Event::Warning {
            kind: WarningKind::UpstreamCertificateRejected,
            ..
        }
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn an_untrusted_certificate_is_a_502_that_explains_the_option() {
    let (upstream, _ca) = spawn_tls_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    save(
        &proxy,
        target("/", &format!("https://{}", upstream.addr), true),
    );

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(response.headers()["x-proxy-cache"], "ERROR");
    let text = response.text().await.unwrap().to_lowercase();
    assert!(text.contains("certificate"), "{text}");
    assert!(
        text.contains("target"),
        "mentions the option of the target: {text}"
    );
    assert_eq!(upstream.hits(), 0);

    let Event::Warning { message, .. } = proxy.wait_for(certificate_warning) else {
        unreachable!()
    };
    assert!(
        message.contains(&upstream.addr.to_string()),
        "the warning names the server: {message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_verification_the_request_works_and_is_recorded() {
    let mut upstream = spawn_tls_upstream().await.0;
    let proxy = TestProxy::start(Mode::Record);
    save(
        &proxy,
        target("/", &format!("https://{}", upstream.addr), false),
    );
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());

    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(upstream.hits(), 1);

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    let replayed = client.get(&url).send().await.unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(replayed.headers()["x-proxy-cache"], "HIT");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_exception_belongs_to_one_target_only() {
    let (upstream, _ca) = spawn_tls_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    let address = format!("https://{}", upstream.addr);
    save(&proxy, target("/loose", &address, false));
    save(&proxy, target("/strict", &address, true));
    let client = proxy.plain_client();

    let loose = client
        .get(format!("{}/loose/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(loose.status(), 200);

    let strict = client
        .get(format!("{}/strict/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(
        strict.status(),
        502,
        "same server, but this target verifies"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_classic_way_still_verifies_a_server_that_has_a_loose_target() {
    let (upstream, _ca) = spawn_tls_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    save(
        &proxy,
        target("/", &format!("https://{}", upstream.addr), false),
    );

    // The client trusts the proxy, so the request reaches the proxy and it is
    // the proxy that checks the certificate of the real server: the exception
    // of the target does not extend to requests made the classic way.
    let ca = proxy.handle.ca_certificate_pem();
    let response = proxy
        .client_trusting(ca.as_bytes())
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(response.headers()["x-proxy-cache"], "ERROR");
    let text = response.text().await.unwrap().to_lowercase();
    assert!(text.contains("certificate"), "{text}");
    assert!(
        !text.contains("target"),
        "the hint about targets only appears for target traffic: {text}"
    );
    assert_eq!(upstream.hits(), 0);

    // No warning about targets either: the request did not go through one.
    while let Some(event) = proxy
        .handle
        .recv_timeout(std::time::Duration::from_millis(200))
    {
        assert!(!certificate_warning(&event), "{event:?}");
    }
}

#[test]
fn an_http_target_saved_without_verification_is_normalized_to_verify() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy
        .handle
        .send(Command::SaveTarget {
            original_prefix: None,
            target: target("/", "http://localhost:3000", false),
        })
        .unwrap();
    let Event::TargetsListed { targets, .. } =
        proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }))
    else {
        unreachable!()
    };
    assert!(targets[0].verify_tls);
}
