mod common;

use common::{spawn_tls_upstream, TestProxy};
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::tls::LocalCa;
use proxy_core::Mode;

fn start(mode: Mode, upstream_ca: &[u8]) -> TestProxy {
    let root = upstream_ca.to_vec();
    TestProxy::start_with(mode, move |config| config.extra_upstream_roots.push(root))
}

#[test]
fn the_ca_is_created_once_and_reused() {
    let dir = tempfile::tempdir().unwrap();
    let first = LocalCa::load_or_create(dir.path()).unwrap();
    let second = LocalCa::load_or_create(dir.path()).unwrap();
    assert_eq!(first.cert_pem(), second.cert_pem());
    assert!(first.cert_pem().contains("BEGIN CERTIFICATE"));
    assert!(
        !first.cert_pem().contains("PRIVATE KEY"),
        "only the public part is exposed"
    );
}

#[test]
fn the_handle_says_where_the_public_certificate_is() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let path = proxy.handle.ca_certificate_path();
    assert_eq!(
        path,
        proxy
            .dir
            .path()
            .join("config")
            .join("ca")
            .join("ca-cert.pem")
    );
    assert!(path.is_file(), "the certificate file exists");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        proxy.handle.ca_certificate_pem()
    );
    assert!(
        !path.to_string_lossy().contains("ca-key"),
        "the path of the public certificate never points at the key"
    );
}

#[test]
fn concurrent_first_starts_share_one_consistent_ca() {
    // Two instances starting for the first time (CLI and GUI, or parallel
    // tests) must not each write their own key/certificate pair.
    for _ in 0..5 {
        let dir = tempfile::tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let path = dir.path().to_path_buf();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    LocalCa::load_or_create(&path).map(|ca| ca.cert_pem().to_string())
                })
            })
            .collect();
        let certs: Vec<String> = threads
            .into_iter()
            .map(|t| t.join().unwrap().expect("loading the CA must not fail"))
            .collect();
        assert!(
            certs.windows(2).all(|pair| pair[0] == pair[1]),
            "every instance must end up with the same CA"
        );
        let stored = std::fs::read_to_string(dir.path().join("ca/ca-cert.pem")).unwrap();
        assert_eq!(stored, certs[0]);
    }
}

#[cfg(unix)]
#[test]
fn the_private_key_is_owner_only_and_outside_the_cache() {
    use std::os::unix::fs::PermissionsExt;
    let proxy = TestProxy::start(Mode::Passthrough);
    let key = proxy.dir.path().join("config/ca/ca-key.pem");
    let mode = std::fs::metadata(&key).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(
        !key.starts_with(proxy.data_dir()),
        "the key must not live under the data dir"
    );
    assert!(std::fs::read_to_string(&key)
        .unwrap()
        .contains("PRIVATE KEY"));
    // Nothing under the cache directory holds key material.
    for (path, text) in proxy.stored_files() {
        assert!(!text.contains("PRIVATE KEY"), "{}", path.display());
    }
}

#[test]
fn the_certificate_can_be_exported_without_the_key() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let target = proxy.dir.path().join("exported.pem");
    proxy
        .handle
        .send(Command::ExportCa {
            path: target.clone(),
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::CaExported { .. }));
    let text = std::fs::read_to_string(&target).unwrap();
    assert_eq!(text, proxy.handle.ca_certificate_pem());
    assert!(!text.contains("PRIVATE KEY"));
}

#[tokio::test(flavor = "multi_thread")]
async fn https_is_recorded_and_replayed_through_the_local_ca() {
    let (mut upstream, upstream_ca) = spawn_tls_upstream().await;
    let proxy = start(Mode::Record, &upstream_ca);
    let client = proxy.client_trusting(proxy.handle.ca_certificate_pem().as_bytes());

    let url = upstream.url("/json?page=1");
    let real = client.get(&url).send().await.unwrap();
    let status = real.status();
    if status != 200 {
        panic!("expected 200, got {status}: {}", real.text().await.unwrap());
    }
    assert_eq!(real.headers()["x-upstream"], "yes");
    let real_body = real.text().await.unwrap();
    assert_eq!(real_body, "{\"items\":[1,2]}");

    let files = proxy.stored_files();
    assert_eq!(files.len(), 1);
    let json: serde_json::Value = serde_json::from_str(&files[0].1).unwrap();
    assert_eq!(json["request"]["url"], url, "stored with the https URL");

    upstream.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    let replayed = client.get(&url).send().await.unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(replayed.headers()["x-proxy-cache"], "HIT");
    assert_eq!(replayed.text().await.unwrap(), real_body);

    let miss = client
        .get(upstream.url("/not-recorded"))
        .send()
        .await
        .unwrap();
    assert_eq!(miss.status(), 504);
    assert_eq!(miss.headers()["x-proxy-cache"], "MISS");
}

#[tokio::test(flavor = "multi_thread")]
async fn https_works_in_fallback_passthrough_and_with_edits() {
    let (mut upstream, upstream_ca) = spawn_tls_upstream().await;
    let proxy = start(Mode::Record, &upstream_ca);
    let client = proxy.client_trusting(proxy.handle.ca_certificate_pem().as_bytes());
    let url = upstream.url("/json");
    let first = client.get(&url).send().await.unwrap();
    let status = first.status();
    if status != 200 {
        panic!(
            "expected 200, got {status}: {}",
            first.text().await.unwrap()
        );
    }

    // Edit the stored response and read it back over HTTPS.
    proxy.handle.send(Command::ListResponses).unwrap();
    let Event::ResponsesListed(list) =
        proxy.wait_for(|e| matches!(e, Event::ResponsesListed(l) if !l.is_empty()))
    else {
        unreachable!()
    };
    proxy
        .handle
        .send(Command::GetResponse(list[0].key.clone()))
        .unwrap();
    let Event::ResponseDetail { recorded, .. } =
        proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }))
    else {
        unreachable!()
    };
    let mut edit = *recorded.unwrap();
    edit.response.body = "edited over https".into();
    proxy
        .handle
        .send(Command::SaveOverride {
            key: edit.key.clone(),
            response: Box::new(edit),
        })
        .unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponseDetail { .. }));

    proxy.set_mode(Mode::Passthrough);
    assert_eq!(
        client.get(&url).send().await.unwrap().text().await.unwrap(),
        "{\"items\":[1,2]}"
    );

    proxy.set_mode(Mode::CacheFallback);
    upstream.stop().await;
    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.headers()["x-proxy-cache"], "OVERRIDE");
    assert_eq!(response.text().await.unwrap(), "edited over https");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_does_not_trust_the_ca_gets_a_warning_not_a_crash() {
    let (upstream, upstream_ca) = spawn_tls_upstream().await;
    let proxy = start(Mode::Record, &upstream_ca);
    let distrustful = proxy.client();

    let result = distrustful.get(upstream.url("/json")).send().await;
    assert!(
        result.is_err(),
        "the client must refuse the proxy certificate"
    );

    let Event::Warning { kind, message } = proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CaRejectedByClient,
                ..
            }
        )
    }) else {
        unreachable!()
    };
    assert_eq!(kind, WarningKind::CaRejectedByClient);
    assert!(message.contains("127.0.0.1"), "{message}");
    assert!(proxy.stored_files().is_empty());
}
