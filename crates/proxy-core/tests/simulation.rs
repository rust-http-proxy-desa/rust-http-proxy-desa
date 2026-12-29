//! Simulated latency and faults of a target (spec 007).

mod common;

use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use common::{
    next_entry, simulate, simulations, spawn_upstream, targets_json, FakeUpstream, TestProxy,
};
use proxy_core::api::{Command, Event, SaveOutcome, Source};
use proxy_core::simulation::{Fault, Simulation, SimulationError};
use proxy_core::Mode;

const LATENCY: u32 = 250;

/// A proxy with `/` and `/other` pointing to the same fake server.
async fn proxy_with_targets(mode: Mode) -> (TestProxy, FakeUpstream) {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(mode);
    let (root, other) = (upstream.url(""), upstream.url("/o"));
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &root), ("/other", &other)]),
    );
    (proxy, upstream)
}

/// Status, headers but the date, body and how long it took.
async fn get(proxy: &TestProxy, path: &str) -> (u16, Vec<(String, String)>, String, Duration) {
    let start = Instant::now();
    let response = proxy
        .plain_client()
        .get(format!("{}{path}", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter(|(name, _)| *name != "date")
        .map(|(n, v)| (n.to_string(), v.to_str().unwrap().to_string()))
        .collect();
    let body = response.text().await.unwrap();
    (status, headers, body, start.elapsed())
}

async fn median(proxy: &TestProxy, path: &str, times: &mut Vec<Duration>) -> Duration {
    times.clear();
    for _ in 0..5 {
        times.push(get(proxy, path).await.3);
    }
    times.sort();
    times[2]
}

/// The stored responses and edits (not `targets.json`), with their text.
fn recordings(proxy: &TestProxy) -> Vec<(std::path::PathBuf, String)> {
    let mut files = proxy.stored_files();
    files.retain(|(path, _)| !path.ends_with("targets.json"));
    files.sort();
    files
}

fn latency() -> Duration {
    Duration::from_millis(u64::from(LATENCY))
}

#[tokio::test(flavor = "multi_thread")]
async fn latency_applies_in_every_mode_without_changing_the_answer() {
    let (proxy, upstream) = proxy_with_targets(Mode::Record).await;
    get(&proxy, "/json").await;
    for mode in Mode::ALL {
        proxy.set_mode(mode);
        simulate(&proxy, "/", 0, None);
        let plain = get(&proxy, "/json").await;
        simulate(&proxy, "/", LATENCY, None);
        let slow = get(&proxy, "/json").await;
        assert!(slow.3 >= latency(), "{mode:?}: {:?}", slow.3);
        assert_eq!((plain.0, &plain.1, &plain.2), (slow.0, &slow.1, &slow.2));
    }

    // An edit is delayed too.
    let set = proxy.data_dir().join("sets").join("default");
    for file in std::fs::read_dir(set.join("responses")).unwrap().flatten() {
        std::fs::create_dir_all(set.join("overrides")).unwrap();
        std::fs::copy(file.path(), set.join("overrides").join(file.file_name())).unwrap();
    }
    proxy.set_mode(Mode::ReplayOnly);
    let hits = upstream.hits();
    let edited = get(&proxy, "/json").await;
    assert!(edited.3 >= latency());
    assert!(edited
        .1
        .contains(&("x-proxy-cache".into(), "OVERRIDE".into())));
    assert_eq!(upstream.hits(), hits);
}

#[tokio::test(flavor = "multi_thread")]
async fn latency_is_exact_enough_and_only_for_its_target() {
    let (proxy, _upstream) = proxy_with_targets(Mode::Passthrough).await;
    let mut times = Vec::new();
    let base = median(&proxy, "/json", &mut times).await;
    let other_base = median(&proxy, "/other", &mut times).await;

    simulate(&proxy, "/", LATENCY, None);
    let slow = median(&proxy, "/json", &mut times).await;
    assert!(times.iter().all(|t| *t >= latency()), "{times:?}");
    assert!(
        slow <= latency() + base + Duration::from_millis(100),
        "{slow:?} over {base:?}"
    );
    let other = median(&proxy, "/other", &mut times).await;
    assert!(
        other <= other_base + Duration::from_millis(50),
        "{other:?} over {other_base:?}"
    );

    let start = Instant::now();
    tokio::join!(get(&proxy, "/json"), get(&proxy, "/json"));
    assert!(start.elapsed() < latency() * 2, "{:?}", start.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_apply_to_new_requests_only() {
    let (proxy, _upstream) = proxy_with_targets(Mode::Passthrough).await;
    simulate(&proxy, "/", LATENCY, None);
    let url = format!("{}/json", proxy.base_url());
    let client = proxy.plain_client();
    let start = Instant::now();
    let waiting = tokio::spawn(async move { client.get(url).send().await.unwrap() });
    tokio::time::sleep(Duration::from_millis(80)).await;
    simulate(&proxy, "/", 0, None);
    assert!(get(&proxy, "/json").await.3 < latency());
    waiting.await.unwrap();
    assert!(start.elapsed() >= latency());
}

#[tokio::test(flavor = "multi_thread")]
async fn classic_requests_and_preflights_are_not_delayed() {
    let (proxy, upstream) = proxy_with_targets(Mode::Passthrough).await;
    simulate(&proxy, "/", 1000, None);

    let start = Instant::now();
    let response = proxy.client().get(upstream.url("/json")).send().await;
    assert_eq!(response.unwrap().status(), 200);
    assert!(start.elapsed() < Duration::from_millis(500));

    let start = Instant::now();
    let preflight = proxy
        .plain_client()
        .request(
            reqwest::Method::OPTIONS,
            format!("{}/json", proxy.base_url()),
        )
        .header("origin", "http://localhost:3000")
        .header("access-control-request-method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 204);
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_given_up_while_waiting_is_shown_and_never_sent() {
    let (proxy, upstream) = proxy_with_targets(Mode::Record).await;
    simulate(&proxy, "/", 400, None);
    let result = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .timeout(Duration::from_millis(100))
        .send()
        .await;
    assert!(result.is_err());

    let entry = next_entry(&proxy);
    assert_eq!(entry.status, None);
    assert!(entry.simulated.expect("simulated").cancelled);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(upstream.hits(), 0);
    assert!(recordings(&proxy).is_empty());
    let exchange = proxy.exchange(entry.id).expect("kept");
    assert_eq!(exchange.status, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_latency_too_long_is_refused_and_the_previous_one_stays() {
    let (proxy, _upstream) = proxy_with_targets(Mode::Passthrough).await;
    simulate(&proxy, "/", LATENCY, None);
    proxy
        .handle
        .send(Command::SetSimulation {
            prefix: "/".into(),
            simulation: Simulation {
                latency_ms: 60_001,
                fault: None,
            },
        })
        .unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::SimulationRejected {
                error: SimulationError::LatencyTooLong,
                ..
            }
        )
    });
    assert_eq!(simulations(&proxy)[0].1.latency_ms, LATENCY);
}

#[tokio::test(flavor = "multi_thread")]
async fn entries_say_what_was_simulated() {
    let (proxy, _upstream) = proxy_with_targets(Mode::Passthrough).await;
    get(&proxy, "/json").await;
    assert_eq!(next_entry(&proxy).simulated, None);
    simulate(&proxy, "/", 30, None);
    get(&proxy, "/json").await;
    let entry = next_entry(&proxy);
    let simulated = entry.simulated.expect("simulated");
    assert_eq!(simulated.simulation.latency_ms, 30);
    assert!(!simulated.cancelled);
    assert_eq!(entry.status, Some(200));
}

const TIMEOUT: Fault = Fault::Timeout { wait_secs: 1 };

/// Every byte the app receives for `GET /json`, and how long until the
/// connection closed.
async fn raw_get(proxy: &TestProxy) -> (Vec<u8>, Duration) {
    let start = Instant::now();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    stream
        .write_all(b"GET /json HTTP/1.1\r\nhost: x\r\n\r\n")
        .await
        .unwrap();
    let mut received = Vec::new();
    // A reset counts as closed too: what matters is that nothing was said.
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut received))
        .await
        .expect("the connection closes");
    (received, start.elapsed())
}

/// A proxy that already has `/json` stored, set to `mode`.
async fn with_stored(mode: Mode) -> (TestProxy, FakeUpstream) {
    let (proxy, upstream) = proxy_with_targets(Mode::Record).await;
    get(&proxy, "/json").await;
    next_entry(&proxy);
    proxy.set_mode(mode);
    (proxy, upstream)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_simulated_500_answers_in_every_mode_even_with_something_stored() {
    let (proxy, upstream) = with_stored(Mode::Record).await;
    simulate(&proxy, "/", 0, Some(Fault::ServerError));
    let (hits, files) = (upstream.hits(), recordings(&proxy));
    for mode in Mode::ALL {
        proxy.set_mode(mode);
        let (status, headers, body, _) = get(&proxy, "/json").await;
        assert_eq!(status, 500, "{mode:?}");
        assert!(headers.contains(&("x-proxy-cache".into(), "SIMULATED".into())));
        assert!(body.contains("simulated"), "{body}");
        let entry = next_entry(&proxy);
        assert_eq!(
            (entry.status, entry.source, entry.save),
            (Some(500), Source::Error, SaveOutcome::NotRecording)
        );
        assert!(entry.simulated.is_some());
    }
    assert_eq!(upstream.hits(), hits);
    assert_eq!(recordings(&proxy), files);

    let response = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .header("origin", "http://localhost:3000")
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "http://localhost:3000"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_network_and_timeout_say_nothing() {
    let (proxy, upstream) = with_stored(Mode::Record).await;
    let (hits, files) = (upstream.hits(), recordings(&proxy));
    for (fault, at_least) in [(Fault::NoNetwork, 0), (TIMEOUT, 1000)] {
        simulate(&proxy, "/", 0, Some(fault));
        for mode in [Mode::Record, Mode::ReplayOnly, Mode::Passthrough] {
            proxy.set_mode(mode);
            let (received, took) = raw_get(&proxy).await;
            assert!(received.is_empty(), "{fault:?} {mode:?}: {received:?}");
            assert!(took >= Duration::from_millis(at_least), "{took:?}");
            let entry = next_entry(&proxy);
            assert_eq!(
                (entry.status, entry.source, entry.save),
                (None, Source::Error, SaveOutcome::NotRecording)
            );
            assert!(!entry.simulated.expect("simulated").cancelled);
        }
    }
    assert_eq!(upstream.hits(), hits);
    assert_eq!(recordings(&proxy), files);
}

#[tokio::test(flavor = "multi_thread")]
async fn cache_fallback_treats_them_as_a_real_network_failure() {
    let (proxy, upstream) = with_stored(Mode::CacheFallback).await;
    let hits = upstream.hits();
    for fault in [Fault::NoNetwork, TIMEOUT] {
        // The latency does not count with a timeout, however long it is.
        let latency_ms = if fault == TIMEOUT { 3000 } else { 0 };
        simulate(&proxy, "/", latency_ms, Some(fault));
        let (status, headers, _, took) = get(&proxy, "/json").await;
        assert_eq!(status, 200, "{fault:?}");
        assert!(headers.contains(&("x-proxy-cache".into(), "HIT".into())));
        assert!(took < Duration::from_millis(2500), "{took:?}");
        let entry = next_entry(&proxy);
        assert_eq!(
            (entry.source, entry.save),
            (Source::Cache, SaveOutcome::NotRecording)
        );
        assert!(entry.simulated.is_some());

        // Nothing stored for this one: the connection is dropped.
        let result = proxy
            .plain_client()
            .get(format!("{}/missing", proxy.base_url()))
            .send()
            .await;
        assert!(result.is_err(), "{fault:?}");
        assert_eq!(next_entry(&proxy).status, None);
    }

    // An edit wins here too.
    let set = proxy.data_dir().join("sets").join("default");
    for file in std::fs::read_dir(set.join("responses")).unwrap().flatten() {
        std::fs::create_dir_all(set.join("overrides")).unwrap();
        std::fs::copy(file.path(), set.join("overrides").join(file.file_name())).unwrap();
    }
    simulate(&proxy, "/", 0, Some(Fault::NoNetwork));
    let headers = get(&proxy, "/json").await.1;
    assert!(headers.contains(&("x-proxy-cache".into(), "OVERRIDE".into())));
    assert_eq!(upstream.hits(), hits);
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_serves_what_is_stored_and_writes_nothing_under_a_fault() {
    let (proxy, upstream) = with_stored(Mode::Refresh).await;
    let (hits, files) = (upstream.hits(), recordings(&proxy));
    for fault in [Fault::NoNetwork, TIMEOUT] {
        simulate(&proxy, "/", 0, Some(fault));
        let (status, headers, _, _) = get(&proxy, "/json").await;
        assert_eq!(status, 200, "{fault:?}");
        assert!(headers.contains(&("x-proxy-cache".into(), "HIT".into())));
        let entry = next_entry(&proxy);
        assert_eq!(
            (entry.source, entry.save),
            (Source::Cache, SaveOutcome::ServedAfterFailure)
        );

        let result = proxy
            .plain_client()
            .get(format!("{}/missing", proxy.base_url()))
            .send()
            .await;
        assert!(result.is_err(), "{fault:?}");
        assert_eq!(next_entry(&proxy).save, SaveOutcome::NotRecording);
    }
    simulate(&proxy, "/", 0, Some(Fault::ServerError));
    assert_eq!(get(&proxy, "/json").await.0, 500);
    assert_eq!(next_entry(&proxy).save, SaveOutcome::NotRecording);
    assert_eq!(upstream.hits(), hits);
    assert_eq!(recordings(&proxy), files);

    // Latency alone records as usual.
    simulate(&proxy, "/", 50, None);
    get(&proxy, "/json").await;
    assert_eq!(next_entry(&proxy).save, SaveOutcome::Updated);
}

#[tokio::test(flavor = "multi_thread")]
async fn latency_adds_up_and_a_retry_works_once_the_fault_is_off() {
    let (proxy, upstream) = proxy_with_targets(Mode::Passthrough).await;
    simulate(&proxy, "/", LATENCY, Some(Fault::ServerError));
    assert!(get(&proxy, "/json").await.3 >= latency());
    simulate(&proxy, "/", LATENCY, Some(Fault::NoNetwork));
    assert!(raw_get(&proxy).await.1 >= latency());
    assert_eq!(upstream.hits(), 0);

    simulate(&proxy, "/", 0, None);
    assert_eq!(get(&proxy, "/json").await.0, 200);
    assert_eq!(upstream.hits(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_timeout_out_of_range_is_refused() {
    let (proxy, _upstream) = proxy_with_targets(Mode::Passthrough).await;
    for wait_secs in [0, 301] {
        proxy
            .handle
            .send(Command::SetSimulation {
                prefix: "/".into(),
                simulation: Simulation {
                    latency_ms: 0,
                    fault: Some(Fault::Timeout { wait_secs }),
                },
            })
            .unwrap();
        proxy.wait_for(|e| {
            matches!(
                e,
                Event::SimulationRejected {
                    error: SimulationError::TimeoutOutOfRange,
                    ..
                }
            )
        });
    }
    assert!(simulations(&proxy).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_of_a_simulated_request_are_kept_nowhere() {
    let (proxy, _upstream) = proxy_with_targets(Mode::Record).await;
    simulate(&proxy, "/", 0, Some(Fault::ServerError));
    proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .header("authorization", "Bearer SECRET-TOKEN")
        .header("cookie", "sid=SECRET-SESSION")
        .send()
        .await
        .unwrap();
    let entry = next_entry(&proxy);
    let exchange = proxy.exchange(entry.id).expect("kept");
    let seen = format!("{entry:?}{exchange:?}{:?}", proxy.stored_files());
    assert!(!seen.contains("SECRET"), "{seen}");
}
