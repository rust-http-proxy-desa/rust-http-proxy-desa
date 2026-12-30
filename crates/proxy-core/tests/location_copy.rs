//! Copying everything that is saved to another folder (research.md, R4).

use std::fs;
use std::path::Path;

use proxy_core::location::{copy_data, inspect, Plan};

const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn source(root: &Path) {
    write(&root.join("state.json"), r#"{"active_set":"team"}"#);
    write(&root.join("sets/team/targets.json"), "targets");
    write(&root.join("sets/team/endpoints.json"), "marks");
    write(&root.join("sets/team/mock-endpoints.json"), "mocks");
    write(
        &root.join(format!("sets/team/responses/{KEY}.json")),
        "damaged {",
    );
    write(
        &root.join(format!("sets/team/overrides/{KEY}.json")),
        "edit",
    );
    fs::create_dir_all(root.join("sets/empty/responses")).unwrap();
    write(&root.join("sets/team/responses/notes.txt"), "not ours");
    write(&root.join("config/ca/ca.key"), "secret");
}

#[test]
fn everything_saved_is_copied_as_it_is_and_nothing_else() {
    let tmp = tempfile::tempdir().unwrap();
    let (from, to) = (tmp.path().join("from"), tmp.path().join("to/deeper"));
    source(&from);
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        from.join("config/ca/ca.key"),
        from.join(format!("sets/team/overrides/{}.json", "b".repeat(64))),
    )
    .unwrap();
    copy_data(&from, &to).unwrap();

    for file in [
        "state.json".to_string(),
        "sets/team/targets.json".to_string(),
        "sets/team/mock-endpoints.json".to_string(),
        format!("sets/team/responses/{KEY}.json"),
        format!("sets/team/overrides/{KEY}.json"),
    ] {
        assert_eq!(
            fs::read(to.join(&file)).unwrap(),
            fs::read(from.join(&file)).unwrap(),
            "{file}"
        );
    }
    assert!(to.join("sets/empty").is_dir(), "an empty set is a set");
    assert!(!to.join("sets/team/responses/notes.txt").exists());
    assert!(!to.join("config").exists());
    assert_eq!(
        fs::read_dir(to.join("sets/team/overrides"))
            .unwrap()
            .count(),
        1
    );
    assert!(!to.join(".http-proxy-copy").exists());
    assert!(
        from.join("sets/team/responses/notes.txt").exists(),
        "untouched"
    );
}

#[cfg(unix)]
#[test]
fn a_copy_that_fails_leaves_nothing_in_the_destination() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
    source(&from);
    let locked = from.join(format!("sets/team/overrides/{KEY}.json"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let result = copy_data(&from, &to);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(result.is_err());
    assert!(!to.join("sets").exists());
    assert!(!to.join("state.json").exists());
    assert!(!to.join(".http-proxy-copy").exists());
}

#[test]
fn the_leftovers_of_an_interrupted_copy_are_not_data_and_are_discarded() {
    let tmp = tempfile::tempdir().unwrap();
    let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
    source(&from);
    write(&to.join(".http-proxy-copy/sets/half/targets.json"), "half");
    assert_eq!(inspect(&to, &from, &tmp.path().join("cfg")), Plan::Copy);
    copy_data(&from, &to).unwrap();
    assert!(!to.join("sets/half").exists());
    assert!(!to.join(".http-proxy-copy").exists());
}

#[test]
fn a_folder_with_only_simulated_endpoints_has_data() {
    let tmp = tempfile::tempdir().unwrap();
    let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
    source(&from);
    write(&to.join("sets/team/mock-endpoints.json"), "mocks");
    assert_eq!(
        inspect(&to, &from, &tmp.path().join("cfg")),
        Plan::UseExisting
    );
}
