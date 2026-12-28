//! Changing the data folder while the proxy runs (spec 009).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use proxy_core::api::{Command, Event};
use proxy_core::location::{Plan, SETTINGS_FILE};
use proxy_core::Mode;

fn send(proxy: &TestProxy, command: Command) {
    proxy.handle.send(command).unwrap();
}

/// `(path, is_default, unavailable)`.
fn data_dir(proxy: &TestProxy) -> (PathBuf, bool, Option<PathBuf>) {
    send(proxy, Command::GetDataDir);
    match proxy.wait_for(|e| matches!(e, Event::DataDir { .. })) {
        Event::DataDir {
            path,
            is_default,
            unavailable,
        } => (path, is_default, unavailable),
        _ => unreachable!(),
    }
}

fn plan(proxy: &TestProxy, path: &Path) -> Plan {
    send(proxy, Command::InspectDataDir { path: path.into() });
    match proxy.wait_for(|e| matches!(e, Event::DataDirPlan { .. })) {
        Event::DataDirPlan { plan, .. } => plan,
        _ => unreachable!(),
    }
}

fn change(proxy: &TestProxy, path: &Path, plan: Plan) {
    send(
        proxy,
        Command::ChangeDataDir {
            path: path.into(),
            plan,
        },
    );
}

/// Changes and waits until the last event of a change has arrived.
fn changed(proxy: &TestProxy, path: &Path, plan: Plan) {
    change(proxy, path, plan);
    proxy.wait_for(|e| matches!(e, Event::DataDirChanged));
    proxy.wait_for(|e| matches!(e, Event::DataDir { .. }));
    proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }));
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(_)));
    proxy.wait_for(|e| matches!(e, Event::StoreCounted { .. }));
    proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }));
    proxy.wait_for(|e| matches!(e, Event::SimulationsListed { .. }));
}

fn refused(proxy: &TestProxy) -> String {
    match proxy.wait_for(|e| matches!(e, Event::DataDirRefused { .. })) {
        Event::DataDirRefused { reason } => reason,
        _ => unreachable!(),
    }
}

fn recorded(data: &Path, set: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data.join("sets").join(set).join("responses"))
        .map(|dir| {
            dir.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn preference(proxy: &TestProxy) -> Option<PathBuf> {
    let text = fs::read(proxy.dir.path().join("config").join(SETTINGS_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&text).unwrap();
    Some(PathBuf::from(value["data_dir"].as_str().unwrap()))
}

async fn get(proxy: &TestProxy, url: String) {
    proxy.client().get(url).send().await.unwrap();
    next_entry(proxy);
}

#[tokio::test]
async fn an_empty_folder_gets_a_copy_and_the_new_recordings() {
    let proxy = TestProxy::start(Mode::Record);
    let upstream = spawn_upstream().await;
    let old = proxy.data_dir();
    let new = proxy.dir.path().join("mine");
    assert_eq!(data_dir(&proxy), (old.clone(), true, None));
    get(&proxy, upstream.url("/json")).await;

    assert_eq!(plan(&proxy, &new), Plan::Copy);
    changed(&proxy, &new, Plan::Copy);
    assert_eq!(data_dir(&proxy), (new.clone(), false, None));
    assert_eq!(preference(&proxy), Some(new.clone()));
    assert_eq!(recorded(&new, "default"), recorded(&old, "default"));
    assert_eq!(recorded(&new, "default").len(), 1);

    get(&proxy, upstream.url("/json?later=1")).await;
    assert_eq!(recorded(&new, "default").len(), 2);
    assert_eq!(recorded(&old, "default").len(), 1);

    // Back to the default: it has data, so it is used as it is.
    assert_eq!(plan(&proxy, &old), Plan::UseExisting);
    changed(&proxy, &old, Plan::UseExisting);
    assert_eq!(preference(&proxy), None);
    assert_eq!(data_dir(&proxy), (old, true, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_recorded_during_the_change_is_lost() {
    let proxy = TestProxy::start(Mode::Record);
    let upstream = spawn_upstream().await;
    let new = proxy.dir.path().join("mine");
    let client = proxy.client();
    let urls: Vec<String> = (0..60)
        .map(|n| upstream.url(&format!("/json?n={n}")))
        .collect();
    let traffic = tokio::spawn(async move {
        for url in urls {
            client.get(url).send().await.unwrap();
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    change(&proxy, &new, Plan::Copy);
    proxy.wait_for(|e| matches!(e, Event::DataDirChanged));
    traffic.await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let in_new = recorded(&new, "default");
    assert_eq!(in_new.len(), 60, "every response is in the new folder");
    assert!(in_new.iter().all(|name| name.ends_with(".json")));
    for name in recorded(&proxy.data_dir(), "default") {
        assert!(in_new.contains(&name), "{name}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_change_that_fails_leaves_everything_as_it_was() {
    use proxy_core::location::Refusal;
    use std::os::unix::fs::PermissionsExt;
    let proxy = TestProxy::start(Mode::Passthrough);
    send(&proxy, Command::CreateSet("team".into()));
    send(&proxy, Command::SelectSet("team".into()));
    proxy.wait_for(|e| matches!(e, Event::SetsListed { active, .. } if active == "team"));
    let new = proxy.dir.path().join("locked");
    fs::create_dir_all(&new).unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(matches!(
        plan(&proxy, &new),
        Plan::Refused(Refusal::NotWritable(_))
    ));
    change(&proxy, &new, Plan::Copy);
    refused(&proxy);
    fs::set_permissions(&new, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(data_dir(&proxy), (proxy.data_dir(), true, None));
    assert_eq!(preference(&proxy), None);
    send(&proxy, Command::ListSets);
    proxy.wait_for(|e| matches!(e, Event::SetsListed { active, .. } if active == "team"));
}

#[tokio::test]
async fn existing_data_is_used_as_it_is_and_turns_simulations_off() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", &targets_json(&[("/api", "http://127.0.0.1:1")]));
    let other = proxy.dir.path().join("other");
    fs::create_dir_all(other.join("sets/shared/responses")).unwrap();
    fs::write(other.join("state.json"), r#"{"active_set":"shared"}"#).unwrap();

    assert!(!simulate(&proxy, "/api", 100, None).is_empty());
    assert_eq!(plan(&proxy, &other), Plan::UseExisting);
    changed(&proxy, &other, Plan::UseExisting);
    assert!(!other.join("sets/default").exists(), "nothing was copied");
    assert!(simulations(&proxy).is_empty());
    send(&proxy, Command::ListSets);
    proxy.wait_for(|e| matches!(e, Event::SetsListed { active, .. } if active == "shared"));
}

#[tokio::test]
async fn a_copy_keeps_the_simulations() {
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets("default", &targets_json(&[("/api", "http://127.0.0.1:1")]));
    simulate(&proxy, "/api", 100, None);
    changed(&proxy, &proxy.dir.path().join("mine"), Plan::Copy);
    assert_eq!(simulations(&proxy).len(), 1);
}

#[tokio::test]
async fn a_plan_that_is_no_longer_true_is_refused() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let new = proxy.dir.path().join("mine");
    assert_eq!(plan(&proxy, &new), Plan::Copy);
    fs::create_dir_all(new.join("sets/late/responses")).unwrap();
    change(&proxy, &new, Plan::Copy);
    refused(&proxy);
    assert!(!new.join("state.json").exists());
    assert_eq!(preference(&proxy), None);
}

#[tokio::test]
async fn a_missing_folder_is_reported_until_another_is_chosen() {
    let gone = PathBuf::from("/nonexistent/http-proxy-data");
    let reported = gone.clone();
    let proxy = TestProxy::start_with(Mode::Passthrough, move |config| {
        proxy_core::location::save_preference(&config.config_dir, Some(&reported)).unwrap();
        config.unavailable_data_dir = Some(reported);
    });
    assert_eq!(
        data_dir(&proxy),
        (proxy.data_dir(), true, Some(gone.clone()))
    );
    assert_eq!(preference(&proxy), Some(gone));

    // Choosing the folder in use forgets the missing one.
    assert_eq!(plan(&proxy, &proxy.data_dir()), Plan::Same);
    change(&proxy, &proxy.data_dir(), Plan::Same);
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::DataDir {
                unavailable: None,
                ..
            }
        )
    });
    assert_eq!(preference(&proxy), None);
}

#[tokio::test]
async fn a_folder_that_disappears_is_not_created_again() {
    let proxy = TestProxy::start(Mode::Record);
    let upstream = spawn_upstream().await;
    let new = proxy.dir.path().join("mine");
    changed(&proxy, &new, Plan::Copy);
    fs::rename(&new, proxy.dir.path().join("unplugged")).unwrap();

    let response = proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    proxy.wait_for(|e| matches!(e, Event::Warning { .. }));
    assert!(!new.exists());
}
