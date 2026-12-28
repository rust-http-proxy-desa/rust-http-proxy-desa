//! The simulations follow their targets and sets, and only live in memory
//! (spec 007, data-model.md).

mod common;

use bytes::Bytes;
use common::{
    next_entry, simulate, simulations, spawn_upstream, targets_json, FakeUpstream, TestProxy,
};
use proxy_core::api::{Command, Event};
use proxy_core::resend::{ResendBody, ResendRequest};
use proxy_core::simulation::{Simulation, SimulationError};
use proxy_core::targets::Target;
use proxy_core::Mode;

async fn start() -> (TestProxy, FakeUpstream) {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", &targets_json(&[("/", &upstream.url(""))]));
    (proxy, upstream)
}

fn latency(prefix: &str) -> Vec<(String, Simulation)> {
    let simulation = Simulation {
        latency_ms: 20,
        fault: None,
    };
    vec![(prefix.to_string(), simulation)]
}

fn run(proxy: &TestProxy, command: Command) {
    proxy.handle.send(command).unwrap();
}

fn save(proxy: &TestProxy, original: &str, prefix: &str, address: &str) {
    run(
        proxy,
        Command::SaveTarget {
            original_prefix: Some(original.into()),
            target: Target {
                prefix: prefix.into(),
                address: address.into(),
                verify_tls: true,
            },
        },
    );
    proxy.wait_for(|e| matches!(e, Event::SimulationsListed { .. }));
}

fn select(proxy: &TestProxy, set: &str) {
    run(proxy, Command::SelectSet(set.into()));
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_follows_edits_and_removal_of_its_target() {
    let (proxy, upstream) = start().await;
    assert_eq!(simulate(&proxy, "/", 20, None), latency("/"));
    save(&proxy, "/", "/", &upstream.url("/base"));
    assert_eq!(simulations(&proxy), latency("/"));
    save(&proxy, "/", "/api", &upstream.url(""));
    assert_eq!(simulations(&proxy), latency("/api"));
    run(&proxy, Command::DeleteTarget("/api".into()));
    proxy.wait_for(
        |e| matches!(e, Event::SimulationsListed { simulations, .. } if simulations.is_empty()),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn it_follows_its_set_and_only_the_active_one_acts() {
    let (proxy, upstream) = start().await;
    simulate(&proxy, "/", 20, None);
    run(
        &proxy,
        Command::RenameSet {
            from: "default".into(),
            to: "renamed".into(),
        },
    );
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
    assert_eq!(simulations(&proxy), latency("/"));

    run(&proxy, Command::CreateSet("second".into()));
    proxy.write_targets("second", &targets_json(&[("/", &upstream.url(""))]));
    select(&proxy, "second");
    assert!(simulations(&proxy).is_empty());
    proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(next_entry(&proxy).simulated, None);

    select(&proxy, "renamed");
    assert_eq!(simulations(&proxy), latency("/"));
    run(&proxy, Command::DeleteSet("renamed".into()));
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
    run(&proxy, Command::CreateSet("renamed".into()));
    proxy.write_targets("renamed", &targets_json(&[("/", &upstream.url(""))]));
    select(&proxy, "renamed");
    assert!(simulations(&proxy).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn it_lives_only_in_memory_and_clearing_the_cache_leaves_it() {
    let (proxy, _upstream) = start().await;
    simulate(&proxy, "/", 20, None);
    run(
        &proxy,
        Command::ClearResponses {
            set: "default".into(),
        },
    );
    proxy.wait_for(|e| matches!(e, Event::ResponsesCleared { .. }));
    assert_eq!(simulations(&proxy), latency("/"));
    let file = proxy.data_dir().join("sets/default/targets.json");
    assert!(!std::fs::read_to_string(file).unwrap().contains("latency"));

    let TestProxy { handle, dir } = proxy;
    handle.shutdown();
    let data = dir.path().join("data");
    let again = TestProxy::start_with(Mode::Passthrough, |c| c.data_dir = data.clone());
    assert!(simulations(&again).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prefix_without_target_is_refused_and_all_can_be_turned_off() {
    let (proxy, _upstream) = start().await;
    run(
        &proxy,
        Command::SetSimulation {
            prefix: "/nope".into(),
            simulation: latency("/nope")[0].1,
        },
    );
    proxy.wait_for(|e| {
        matches!(e, Event::SimulationRejected { error: SimulationError::TargetNotFound(p), .. } if p == "/nope")
    });
    simulate(&proxy, "/", 20, None);
    run(&proxy, Command::ClearSimulations);
    proxy.wait_for(
        |e| matches!(e, Event::SimulationsListed { simulations, .. } if simulations.is_empty()),
    );
    assert!(simulations(&proxy).is_empty());
}

fn resend(from: u64, url: String) -> ResendRequest {
    ResendRequest {
        from,
        method: "GET".into(),
        url,
        headers: Vec::new(),
        body: ResendBody::Original(Bytes::new()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resend_is_simulated_like_the_original_only_to_the_same_server() {
    let (proxy, upstream) = start().await;
    let elsewhere = spawn_upstream().await;
    proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    let from = next_entry(&proxy).id;
    simulate(&proxy, "/", 20, None);

    let same = proxy.resend_and_collect(resend(from, upstream.url("/json")));
    assert!(same.entry.simulated.is_some());
    let other = proxy.resend_and_collect(resend(from, elsewhere.url("/json")));
    assert_eq!(other.entry.simulated, None);

    run(&proxy, Command::CreateSet("second".into()));
    select(&proxy, "second");
    let away = proxy.resend_and_collect(resend(from, upstream.url("/json")));
    assert_eq!(away.entry.simulated, None);
}
