//! The file of simulated endpoints, the remembered port and their commands
//! (specs/012-mock-backend, contracts/files-format.md).

mod common;

use std::fs;

use common::TestProxy;
use proxy_core::api::{Command, Event, WarningKind};
use proxy_core::location::save_preference;
use proxy_core::mock::{
    read_port, write_port, MockEndpoint, MockError, MockId, MockMethod, DEFAULT_MOCK_PORT,
};
use proxy_core::store::Store;
use proxy_core::{CoreError, Mode};

fn endpoint(path: &str, body: &str) -> MockEndpoint {
    MockEndpoint {
        method: MockMethod::Get,
        path: path.to_string(),
        status: 200,
        body: body.to_string(),
    }
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), None).unwrap();
    (dir, store)
}

fn file(dir: &tempfile::TempDir) -> std::path::PathBuf {
    dir.path().join("sets/default/mock-endpoints.json")
}

#[test]
fn a_missing_file_means_no_endpoints_and_the_body_survives_as_written() {
    let (_dir, store) = store();
    assert!(store.read_mock_endpoints("default").unwrap().is_empty());
    let body = "{\r\n  \"á\": \"\\\"x\\\"\"\n}\n";
    let list = [endpoint("/b", body), endpoint("/a", "")];
    store.write_mock_endpoints("default", &list).unwrap();
    let read = store.read_mock_endpoints("default").unwrap();
    assert_eq!(read, [list[1].clone(), list[0].clone()]);
}

#[test]
fn a_damaged_file_is_reported_and_never_overwritten() {
    let (dir, store) = store();
    let one = r#"{"method":"GET","path":"/a","status":200,"body":""}"#;
    let cases = [
        "{".to_string(),
        r#"{"schema_version":2,"endpoints":[]}"#.to_string(),
        r#"{"schema_version":1,"endpoints":[{"method":"HEAD","path":"/a","status":200,"body":""}]}"#
            .to_string(),
        r#"{"schema_version":1,"endpoints":[{"method":"GET","path":"a","status":200,"body":""}]}"#
            .to_string(),
        format!(r#"{{"schema_version":1,"endpoints":[{one},{one}]}}"#),
    ];
    for text in cases {
        fs::write(file(&dir), &text).unwrap();
        assert!(
            matches!(
                store.read_mock_endpoints("default"),
                Err(CoreError::Corrupt { .. })
            ),
            "{text}"
        );
        assert!(store.write_mock_endpoints("default", &[]).is_err());
        assert_eq!(fs::read_to_string(file(&dir)).unwrap(), text);
    }
}

#[test]
fn the_endpoints_follow_their_set() {
    let (dir, store) = store();
    store.create_set("a").unwrap();
    store
        .write_mock_endpoints("a", &[endpoint("/x", "")])
        .unwrap();
    store.clear_responses("a").unwrap();
    store.rename_set("a", "b").unwrap();
    assert_eq!(store.read_mock_endpoints("b").unwrap().len(), 1);
    store.delete_set("b").unwrap();
    assert!(matches!(
        store.read_mock_endpoints("b"),
        Err(CoreError::SetNotFound(_))
    ));
    assert!(store.write_mock_endpoints("nope", &[]).is_err());
    assert!(!dir.path().join("sets/nope").exists());
}

#[test]
fn the_port_is_remembered_in_the_configuration_folder() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_port(dir.path()), DEFAULT_MOCK_PORT);
    for bad in ["x", r#"{"port":80}"#, r#"{"port":99999}"#] {
        fs::write(dir.path().join("mock.json"), bad).unwrap();
        assert_eq!(read_port(dir.path()), 3001, "{bad}");
    }
    write_port(dir.path(), 4000).unwrap();
    save_preference(dir.path(), None).unwrap();
    assert_eq!(read_port(dir.path()), 4000);
}

fn listed(proxy: &TestProxy) -> Vec<MockEndpoint> {
    match proxy.wait_for(|e| matches!(e, Event::MockEndpointsListed { .. })) {
        Event::MockEndpointsListed { endpoints, .. } => endpoints,
        _ => unreachable!(),
    }
}

fn send(proxy: &TestProxy, command: Command) {
    proxy.handle.send(command).unwrap();
}

fn save(proxy: &TestProxy, original: Option<MockId>, endpoint: MockEndpoint) {
    send(proxy, Command::SaveMockEndpoint { original, endpoint });
}

fn rejected(proxy: &TestProxy) -> MockError {
    match proxy.wait_for(|e| matches!(e, Event::MockEndpointRejected { .. })) {
        Event::MockEndpointRejected { error, .. } => error,
        _ => unreachable!(),
    }
}

#[test]
fn commands_create_replace_and_delete() {
    let proxy = TestProxy::start(Mode::Passthrough);
    send(&proxy, Command::ListMockEndpoints);
    assert!(listed(&proxy).is_empty());
    save(&proxy, None, endpoint("/a/", "1"));
    match proxy.wait_for(|e| matches!(e, Event::MockEndpointSaved { .. })) {
        Event::MockEndpointSaved { endpoint } => assert_eq!(endpoint.path, "/a"),
        _ => unreachable!(),
    }
    listed(&proxy);
    // Saving without changing the identity is not a repeat.
    let first = endpoint("/a", "2").id();
    save(&proxy, Some(first.clone()), endpoint("/a", "2"));
    assert_eq!(listed(&proxy)[0].body, "2");
    save(&proxy, Some(first), endpoint("/b", "3"));
    assert_eq!(listed(&proxy)[0].path, "/b");

    save(&proxy, None, endpoint("/b", "4"));
    assert_eq!(rejected(&proxy), MockError::Duplicated);
    let gone = endpoint("/a", "").id();
    save(&proxy, Some(gone.clone()), endpoint("/z", ""));
    assert_eq!(rejected(&proxy), MockError::NotFound);
    send(&proxy, Command::DeleteMockEndpoint(gone));
    assert_eq!(rejected(&proxy), MockError::NotFound);
    send(&proxy, Command::ListMockEndpoints);
    let left = listed(&proxy);
    assert_eq!(left, [endpoint("/b", "3")]);
    send(&proxy, Command::DeleteMockEndpoint(left[0].id()));
    assert!(listed(&proxy).is_empty());
}

#[test]
fn a_damaged_file_warns_and_nothing_is_written() {
    let proxy = TestProxy::start(Mode::Passthrough);
    let path = proxy.data_dir().join("sets/default/mock-endpoints.json");
    fs::write(&path, "{").unwrap();
    save(&proxy, None, endpoint("/a", ""));
    proxy.wait_for(
        |e| matches!(e, Event::Warning { kind, .. } if *kind == WarningKind::CorruptMockEndpoints),
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
}
