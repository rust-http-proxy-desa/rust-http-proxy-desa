//! Where the data folder is remembered and which one is used at startup.

use std::fs;
use std::path::Path;

use proxy_core::location::{resolve, save_preference, SETTINGS_FILE};

/// Makes `dir` look like a data folder of the app.
fn with_data(dir: &Path) {
    fs::create_dir_all(dir.join("sets/default/responses")).unwrap();
    fs::write(dir.join("state.json"), r#"{"active_set":"default"}"#).unwrap();
}

#[test]
fn without_a_preference_the_default_is_used() {
    let tmp = tempfile::tempdir().unwrap();
    let default = tmp.path().join("data");
    let resolved = resolve(&tmp.path().join("config"), &default);
    assert_eq!(resolved.dir, default);
    assert_eq!(resolved.unavailable, None);
    assert!(!default.exists(), "resolving creates nothing");
}

#[test]
fn the_remembered_folder_is_used_and_forgetting_it_goes_back() {
    let tmp = tempfile::tempdir().unwrap();
    let (config, default, chosen) = (
        tmp.path().join("config"),
        tmp.path().join("data"),
        tmp.path().join("mine"),
    );
    with_data(&chosen);
    save_preference(&config, Some(&chosen)).unwrap();
    assert_eq!(resolve(&config, &default).dir, chosen);

    save_preference(&config, None).unwrap();
    assert!(!config.join(SETTINGS_FILE).exists());
    assert_eq!(resolve(&config, &default).dir, default);
}

#[test]
fn an_unreadable_or_relative_preference_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let (config, default) = (tmp.path().join("config"), tmp.path().join("data"));
    fs::create_dir_all(&config).unwrap();
    for text in ["not json", r#"{"data_dir":"relative/path"}"#, "{}"] {
        fs::write(config.join(SETTINGS_FILE), text).unwrap();
        let resolved = resolve(&config, &default);
        assert_eq!(
            (resolved.dir, resolved.unavailable),
            (default.clone(), None)
        );
    }
}

#[test]
fn a_folder_that_is_gone_or_empty_is_reported_and_not_created() {
    let tmp = tempfile::tempdir().unwrap();
    let (config, default) = (tmp.path().join("config"), tmp.path().join("data"));
    let gone = tmp.path().join("gone");
    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    for chosen in [&gone, &empty] {
        save_preference(&config, Some(chosen)).unwrap();
        let before = fs::read_to_string(config.join(SETTINGS_FILE)).unwrap();
        let resolved = resolve(&config, &default);
        assert_eq!(resolved.dir, default);
        assert_eq!(resolved.unavailable.as_ref(), Some(chosen));
        assert_eq!(
            fs::read_to_string(config.join(SETTINGS_FILE)).unwrap(),
            before,
            "the choice is kept"
        );
    }
    assert!(!gone.exists());
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_written_is_unavailable() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (config, default, chosen) = (
        tmp.path().join("config"),
        tmp.path().join("data"),
        tmp.path().join("locked"),
    );
    with_data(&chosen);
    save_preference(&config, Some(&chosen)).unwrap();
    fs::set_permissions(&chosen, fs::Permissions::from_mode(0o500)).unwrap();
    let resolved = resolve(&config, &default);
    fs::set_permissions(&chosen, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(resolved.unavailable, Some(chosen));
}
