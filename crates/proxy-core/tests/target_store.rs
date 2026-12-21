//! `targets.json` of a set (specs/002-upstream-targets/contracts/targets-format.md).

use proxy_core::store::Store;
use proxy_core::targets::{Target, TargetError};
use proxy_core::CoreError;

fn target(prefix: &str, address: &str) -> Target {
    Target {
        prefix: prefix.to_string(),
        address: address.to_string(),
        verify_tls: true,
    }
}

/// A store with one set called `p`.
fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data"), Some("p")).unwrap();
    (dir, store)
}

fn write_raw(store: &Store, text: &str) {
    std::fs::write(store.targets_path("p"), text).unwrap();
}

#[test]
fn a_set_without_a_targets_file_has_no_targets() {
    let (_dir, store) = store();
    assert!(!store.targets_path("p").exists());
    assert_eq!(store.read_targets("p").unwrap(), vec![]);
}

#[test]
fn targets_survive_a_round_trip() {
    let (_dir, store) = store();
    let mut insecure = target("/dev", "https://localhost:5001");
    insecure.verify_tls = false;
    let list = vec![target("/api", "https://api.ejemplo.com"), insecure];
    store.write_targets("p", &list).unwrap();
    assert_eq!(store.read_targets("p").unwrap(), list);
}

#[test]
fn targets_are_written_sorted_by_prefix() {
    let (_dir, store) = store();
    store
        .write_targets(
            "p",
            &[
                target("/b", "https://b.example"),
                target("/", "https://root.example"),
                target("/a", "https://a.example"),
            ],
        )
        .unwrap();
    let prefixes: Vec<String> = store
        .read_targets("p")
        .unwrap()
        .into_iter()
        .map(|t| t.prefix)
        .collect();
    assert_eq!(prefixes, ["/", "/a", "/b"]);
}

#[test]
fn the_file_has_a_schema_version_and_the_documented_fields() {
    let (_dir, store) = store();
    store
        .write_targets("p", &[target("/api", "https://api.ejemplo.com")])
        .unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(store.targets_path("p")).unwrap()).unwrap();
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["targets"][0]["prefix"], "/api");
    assert_eq!(json["targets"][0]["address"], "https://api.ejemplo.com");
    assert_eq!(json["targets"][0]["verify_tls"], true);
}

#[test]
fn a_missing_verify_tls_means_true() {
    let (_dir, store) = store();
    write_raw(
        &store,
        r#"{"schema_version":1,"targets":[{"prefix":"/","address":"https://h"}]}"#,
    );
    assert!(store.read_targets("p").unwrap()[0].verify_tls);
}

#[test]
fn writing_normalizes_and_validates_each_target() {
    let (_dir, store) = store();
    store
        .write_targets("p", &[target("/api/", "HTTPS://Host:443/")])
        .unwrap();
    assert_eq!(
        store.read_targets("p").unwrap(),
        vec![target("/api", "https://host")]
    );
    let err = store
        .write_targets("p", &[target("/", "ftp://host")])
        .unwrap_err();
    assert!(matches!(
        err,
        CoreError::Target(TargetError::AddressNotHttp)
    ));
}

#[test]
fn writing_rejects_a_repeated_prefix_and_keeps_the_old_file() {
    let (_dir, store) = store();
    store
        .write_targets("p", &[target("/api", "https://one.example")])
        .unwrap();
    let err = store
        .write_targets(
            "p",
            &[
                target("/api", "https://a.example"),
                target("/api/", "https://b.example"),
            ],
        )
        .unwrap_err();
    assert!(matches!(
        err,
        CoreError::Target(TargetError::PrefixDuplicated(_))
    ));
    assert_eq!(
        store.read_targets("p").unwrap(),
        vec![target("/api", "https://one.example")]
    );
}

#[test]
fn writing_leaves_no_temporary_file_behind() {
    let (_dir, store) = store();
    store
        .write_targets("p", &[target("/", "https://h.example")])
        .unwrap();
    let dir = store.targets_path("p").parent().unwrap().to_path_buf();
    let names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    assert!(names.contains(&"targets.json".to_string()));
}

#[test]
fn another_schema_version_is_corrupt() {
    let (_dir, store) = store();
    write_raw(&store, r#"{"schema_version":2,"targets":[]}"#);
    assert!(matches!(
        store.read_targets("p"),
        Err(CoreError::Corrupt { .. })
    ));
}

#[test]
fn a_missing_schema_version_is_corrupt() {
    let (_dir, store) = store();
    write_raw(&store, r#"{"targets":[]}"#);
    assert!(matches!(
        store.read_targets("p"),
        Err(CoreError::Corrupt { .. })
    ));
}

#[test]
fn unreadable_json_is_corrupt() {
    let (_dir, store) = store();
    write_raw(&store, "{ not json");
    assert!(matches!(
        store.read_targets("p"),
        Err(CoreError::Corrupt { .. })
    ));
}

#[test]
fn a_repeated_prefix_in_the_file_is_corrupt() {
    let (_dir, store) = store();
    write_raw(
        &store,
        r#"{"schema_version":1,"targets":[
            {"prefix":"/a","address":"https://one.example"},
            {"prefix":"/a","address":"https://two.example"}]}"#,
    );
    assert!(matches!(
        store.read_targets("p"),
        Err(CoreError::Corrupt { .. })
    ));
}

#[test]
fn a_target_that_breaks_the_rules_makes_the_file_corrupt() {
    for bad in [
        r#"{"prefix":"/","address":"ftp://h"}"#,
        r#"{"prefix":"/","address":"https://user:pass@h"}"#,
        r#"{"prefix":"/","address":"https://h?a=1"}"#,
        r#"{"prefix":"api","address":"https://h"}"#,
        r#"{"prefix":"/","address":"not an address"}"#,
    ] {
        let (_dir, store) = store();
        write_raw(
            &store,
            &format!(r#"{{"schema_version":1,"targets":[{bad}]}}"#),
        );
        assert!(
            matches!(store.read_targets("p"), Err(CoreError::Corrupt { .. })),
            "{bad}"
        );
    }
}

#[test]
fn a_set_that_does_not_exist_is_an_error() {
    let (_dir, store) = store();
    assert!(matches!(
        store.read_targets("missing"),
        Err(CoreError::SetNotFound(_))
    ));
    assert!(matches!(
        store.write_targets("missing", &[]),
        Err(CoreError::SetNotFound(_))
    ));
}

#[test]
fn a_set_name_cannot_escape_the_sets_directory() {
    let (_dir, store) = store();
    assert!(store.read_targets("../p").is_err());
    assert!(store.write_targets("../p", &[]).is_err());
}
