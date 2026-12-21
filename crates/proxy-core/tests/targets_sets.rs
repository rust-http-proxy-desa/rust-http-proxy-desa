//! Targets live inside their cache set
//! (specs/002-upstream-targets, user story 3, FR-008).

mod common;

use common::{spawn_upstream, targets_json, TestProxy};
use proxy_core::api::{Command, Event};
use proxy_core::targets::Target;
use proxy_core::Mode;

fn target(prefix: &str, address: &str) -> Target {
    Target {
        prefix: prefix.to_string(),
        address: address.to_string(),
        verify_tls: true,
    }
}

fn send_and_wait_sets(proxy: &TestProxy, command: Command) {
    proxy.handle.send(command).unwrap();
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
}

fn listed(proxy: &TestProxy) -> (String, Vec<Target>) {
    proxy.handle.send(Command::ListTargets).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. })) {
        Event::TargetsListed { set, targets } => (set, targets),
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn selecting_another_set_changes_the_targets_from_the_next_request() {
    let first = spawn_upstream().await;
    let second = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets(
        "default",
        &targets_json(&[("/", &format!("http://{}", first.addr))]),
    );
    send_and_wait_sets(&proxy, Command::CreateSet("other".into()));
    proxy.write_targets(
        "other",
        &targets_json(&[("/", &format!("http://{}", second.addr))]),
    );
    let client = proxy.plain_client();
    let url = format!("{}/json", proxy.base_url());

    client.get(&url).send().await.unwrap();
    assert_eq!((first.hits(), second.hits()), (1, 0));

    send_and_wait_sets(&proxy, Command::SelectSet("other".into()));
    client.get(&url).send().await.unwrap();
    assert_eq!((first.hits(), second.hits()), (1, 1));

    send_and_wait_sets(&proxy, Command::SelectSet("default".into()));
    client.get(&url).send().await.unwrap();
    assert_eq!((first.hits(), second.hits()), (2, 1));
}

#[test]
fn listing_shows_the_targets_of_the_active_set() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", &targets_json(&[("/a", "https://a.example")]));
    send_and_wait_sets(&proxy, Command::CreateSet("other".into()));
    proxy.write_targets("other", &targets_json(&[("/b", "https://b.example")]));

    let (set, targets) = listed(&proxy);
    assert_eq!(set, "default");
    assert_eq!(targets, vec![target("/a", "https://a.example")]);

    send_and_wait_sets(&proxy, Command::SelectSet("other".into()));
    let (set, targets) = listed(&proxy);
    assert_eq!(set, "other");
    assert_eq!(targets, vec![target("/b", "https://b.example")]);
}

#[test]
fn renaming_a_set_keeps_its_targets() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", &targets_json(&[("/a", "https://a.example")]));
    send_and_wait_sets(
        &proxy,
        Command::RenameSet {
            from: "default".into(),
            to: "renamed".into(),
        },
    );
    let (set, targets) = listed(&proxy);
    assert_eq!(set, "renamed");
    assert_eq!(targets, vec![target("/a", "https://a.example")]);
}

#[test]
fn deleting_a_set_deletes_its_targets_file() {
    let proxy = TestProxy::start(Mode::Passthrough);
    send_and_wait_sets(&proxy, Command::CreateSet("gone".into()));
    proxy.write_targets("gone", &targets_json(&[("/a", "https://a.example")]));
    let file = proxy
        .data_dir()
        .join("sets")
        .join("gone")
        .join("targets.json");
    assert!(file.exists());

    send_and_wait_sets(&proxy, Command::DeleteSet("gone".into()));
    assert!(!file.exists());
    assert!(!file.parent().unwrap().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_set_without_a_targets_file_keeps_working_as_a_classic_proxy() {
    let upstream = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    assert!(!proxy
        .data_dir()
        .join("sets")
        .join("default")
        .join("targets.json")
        .exists());

    // Classic request: unchanged.
    let classic = proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    assert_eq!(classic.status(), 200);

    // Relative request: a clear 404 that names the set.
    let relative = proxy
        .plain_client()
        .get(format!("{}/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(relative.status(), 404);
    assert_eq!(relative.headers()["x-proxy-cache"], "NO-TARGET");
    assert!(relative.text().await.unwrap().contains("default"));
}
