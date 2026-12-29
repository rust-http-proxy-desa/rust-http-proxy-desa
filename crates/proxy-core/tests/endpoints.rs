//! The marked endpoints of a set and the commands that change them
//! (specs/011-selective-cache-mode).

mod common;

use common::TestProxy;
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::endpoints::Endpoint;
use proxy_core::error::CoreError;
use proxy_core::store::Store;
use proxy_core::Mode;

fn endpoint(method: &str, url: &str) -> Endpoint {
    Endpoint::of(method, url).unwrap()
}

fn store() -> (tempfile::TempDir, Store, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), None).unwrap();
    let set = store.active_set();
    (dir, store, set)
}

#[test]
fn what_is_written_is_read_back_sorted_and_without_repeats() {
    let (_dir, store, set) = store();
    assert_eq!(store.read_endpoints(&set).unwrap(), Vec::new());

    let users = endpoint("GET", "http://b.test/users");
    let post = endpoint("POST", "http://a.test/users");
    let get = endpoint("GET", "http://a.test/users");
    let list = [users.clone(), post.clone(), get.clone(), users.clone()];
    store.write_endpoints(&set, &list).unwrap();

    assert_eq!(store.read_endpoints(&set).unwrap(), vec![get, post, users]);
}

#[test]
fn a_damaged_file_is_reported_and_never_overwritten() {
    let good = r#"{"method":"GET","origin":"http://a.test","path":"/x"}"#;
    let cases = [
        "not json".to_string(),
        r#"{"schema_version":2,"endpoints":[]}"#.to_string(),
        format!(r#"{{"schema_version":1,"endpoints":[{good},{good}]}}"#),
        r#"{"schema_version":1,"endpoints":[{"method":"GET","origin":"ftp://a","path":"/x"}]}"#
            .to_string(),
        r#"{"schema_version":1,"endpoints":[{"method":"GET","origin":"http://a","path":"x?q=1"}]}"#
            .to_string(),
    ];
    for text in cases {
        let (_dir, store, set) = store();
        let path = store.endpoints_path(&set);
        std::fs::write(&path, &text).unwrap();

        let read = store.read_endpoints(&set);
        assert!(matches!(read, Err(CoreError::Corrupt { .. })), "{text}");
        assert!(store.write_endpoints(&set, &[]).is_err(), "{text}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }
}

#[test]
fn the_marks_follow_the_set_and_survive_emptying_the_cache() {
    let (_dir, store, _) = store();
    store.create_set("one").unwrap();
    let marks = vec![endpoint("GET", "http://a.test/x")];
    store.write_endpoints("one", &marks).unwrap();

    store.clear_responses("one").unwrap();
    store.rename_set("one", "two").unwrap();

    assert_eq!(store.read_endpoints("two").unwrap(), marks);
    assert!(matches!(
        store.read_endpoints("one"),
        Err(CoreError::SetNotFound(_))
    ));
    assert!(store.write_endpoints("one", &marks).is_err());
    assert!(!store.list_sets().unwrap().contains(&"one".to_string()));
}

/// Sends `command` and returns the list that answers it.
fn listed(proxy: &TestProxy, command: Command) -> Vec<Endpoint> {
    proxy.handle.send(command).unwrap();
    match proxy.wait_for(|e| matches!(e, Event::EndpointsListed { .. })) {
        Event::EndpointsListed { endpoints, .. } => endpoints,
        _ => unreachable!(),
    }
}

fn mark(endpoint: &Endpoint, marked: bool) -> Command {
    Command::SetEndpoint {
        endpoint: endpoint.clone(),
        marked,
    }
}

#[test]
fn the_commands_mark_unmark_and_clear() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let a = endpoint("GET", "http://a.test/x");
    let b = endpoint("GET", "http://a.test/y");

    assert_eq!(listed(&proxy, Command::ListEndpoints), Vec::new());
    assert_eq!(listed(&proxy, mark(&b, true)), vec![b.clone()]);
    assert_eq!(listed(&proxy, mark(&a, true)), vec![a.clone(), b.clone()]);
    assert_eq!(listed(&proxy, mark(&a, true)), vec![a.clone(), b.clone()]);
    assert_eq!(listed(&proxy, mark(&b, false)), vec![a]);
    assert_eq!(listed(&proxy, Command::ClearEndpoints), Vec::new());
}

#[test]
fn an_invalid_endpoint_or_a_damaged_file_only_warns() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let invalid = Endpoint {
        method: "GET".into(),
        origin: "http://a.test".into(),
        path: "/x?token=1".into(),
    };
    proxy.handle.send(mark(&invalid, true)).unwrap();
    proxy.wait_for(|e| {
        matches!(
            e,
            Event::Warning {
                kind: WarningKind::CommandFailed,
                ..
            }
        )
    });

    let path = proxy.data_dir().join("sets/default/endpoints.json");
    std::fs::write(&path, "broken").unwrap();
    let a = endpoint("GET", "http://a.test/x");
    for command in [mark(&a, true), Command::ClearEndpoints] {
        proxy.handle.send(command).unwrap();
        proxy.wait_for(|e| {
            matches!(
                e,
                Event::Warning {
                    kind: WarningKind::CorruptEndpoints,
                    ..
                }
            )
        });
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
}
