//! What choosing a folder would do (data-model.md, «Plan»).

use std::fs;
use std::path::{Path, PathBuf};

use proxy_core::location::{inspect, Plan, Refusal};

struct Tree {
    tmp: tempfile::TempDir,
    current: PathBuf,
    config: PathBuf,
}

fn tree() -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let current = root.join("home/data");
    let config = root.join("home/config");
    with_data(&current);
    fs::create_dir_all(&config).unwrap();
    Tree {
        tmp,
        current,
        config,
    }
}

fn with_data(dir: &Path) {
    fs::create_dir_all(dir.join("sets/default/responses")).unwrap();
    fs::write(dir.join("state.json"), r#"{"active_set":"default"}"#).unwrap();
}

impl Tree {
    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().canonicalize().unwrap().join(name)
    }

    fn plan(&self, candidate: &Path) -> Plan {
        inspect(candidate, &self.current, &self.config)
    }
}

/// Every file and folder under `root`.
fn listing(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for item in fs::read_dir(root).unwrap().flatten() {
        if item.file_type().unwrap().is_dir() {
            found.extend(listing(&item.path()));
        }
        found.push(item.path());
    }
    found.sort();
    found
}

#[test]
fn a_new_or_empty_folder_gets_a_copy() {
    let t = tree();
    assert_eq!(t.plan(&t.path("new/deeper")), Plan::Copy);
    fs::create_dir_all(t.path("empty")).unwrap();
    fs::write(t.path("empty/notes.txt"), "mine").unwrap();
    assert_eq!(t.plan(&t.path("empty")), Plan::Copy);
}

#[test]
fn a_folder_with_data_is_used_as_it_is() {
    let t = tree();
    with_data(&t.path("full"));
    assert_eq!(t.plan(&t.path("full")), Plan::UseExisting);
    // Without `state.json`, as a shared repository may leave it.
    fs::create_dir_all(t.path("shared/sets/team/overrides")).unwrap();
    assert_eq!(t.plan(&t.path("shared")), Plan::UseExisting);
    fs::create_dir_all(t.path("targets/sets/team")).unwrap();
    fs::write(t.path("targets/sets/team/targets.json"), "{}").unwrap();
    assert_eq!(t.plan(&t.path("targets")), Plan::UseExisting);
}

#[test]
fn somebody_elses_sets_or_state_are_not_mixed_with_ours() {
    let t = tree();
    fs::create_dir_all(t.path("a/sets")).unwrap();
    fs::create_dir_all(t.path("b/sets/photos")).unwrap();
    fs::create_dir_all(t.path("c")).unwrap();
    fs::write(t.path("c/state.json"), r#"{"other":1}"#).unwrap();
    for name in ["a", "b", "c"] {
        assert_eq!(
            t.plan(&t.path(name)),
            Plan::Refused(Refusal::Foreign),
            "{name}"
        );
    }
}

#[test]
fn the_folder_in_use_is_the_same_one_however_it_is_written() {
    let t = tree();
    assert_eq!(t.plan(&t.current), Plan::Same);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&t.current, t.path("link")).unwrap();
        assert_eq!(t.plan(&t.path("link")), Plan::Same);
        assert_eq!(
            t.plan(&t.path("link/inside")),
            Plan::Refused(Refusal::Nested)
        );
    }
}

#[test]
fn relative_nested_and_certificate_folders_are_refused() {
    let t = tree();
    let refused = |refusal| Plan::Refused(refusal);
    for relative in ["", "data", "./x"] {
        assert_eq!(t.plan(Path::new(relative)), refused(Refusal::NotAbsolute));
    }
    assert_eq!(
        // Not from `t.path`: on Windows joining onto a canonical path resolves `..`.
        t.plan(&t.tmp.path().join("new").join("..").join("x")),
        refused(Refusal::NotAbsolute),
        "`..` is not a full path"
    );
    assert_eq!(t.plan(&t.current.join("sets")), refused(Refusal::Nested));
    assert_eq!(t.plan(&t.path("home")), refused(Refusal::Nested));
    assert_eq!(t.plan(&t.config.join("x")), refused(Refusal::Config));
    assert_eq!(t.plan(&t.config), refused(Refusal::Config));
}

#[test]
fn a_folder_that_contains_the_certificate_is_refused() {
    let t = tree();
    // The data in use is elsewhere, so only the certificate is inside `home`.
    let current = t.path("elsewhere");
    with_data(&current);
    assert_eq!(
        inspect(&t.path("home"), &current, &t.config),
        Plan::Refused(Refusal::Config)
    );
}

#[test]
fn a_file_or_a_locked_folder_cannot_be_written() {
    let t = tree();
    fs::write(t.path("file"), "x").unwrap();
    assert!(matches!(
        t.plan(&t.path("file")),
        Plan::Refused(Refusal::NotWritable(_))
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = t.path("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let plans = [t.plan(&locked), t.plan(&locked.join("new"))];
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        for plan in plans {
            assert!(matches!(plan, Plan::Refused(Refusal::NotWritable(_))));
        }
    }
}

#[test]
fn inspecting_leaves_nothing_behind() {
    let t = tree();
    fs::create_dir_all(t.path("empty")).unwrap();
    let before = listing(&t.path(""));
    for candidate in [
        t.path("new"),
        t.path("empty"),
        t.path("home"),
        t.current.clone(),
    ] {
        t.plan(&candidate);
    }
    assert_eq!(listing(&t.path("")), before);
}
