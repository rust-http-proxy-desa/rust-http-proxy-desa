//! The store under the refresh mode: the failure mark and atomic updates
//! (specs/010-refresh-cache-mode, contracts/cache-format.md).

use std::sync::Arc;
use std::thread;

use proxy_core::key::{sha256_hex, RequestKey};
use proxy_core::store::{Kind, RefreshFailure, RequestInfo, ResponseData, Store, StoredResponse};
use proxy_core::CoreError;

fn entry(url: &str, body: &[u8]) -> StoredResponse {
    StoredResponse {
        schema_version: 1,
        key: RequestKey::compute("GET", url, b"").to_string(),
        request: RequestInfo {
            method: "GET".into(),
            url: url.into(),
            body_sha256: sha256_hex(b""),
        },
        response: ResponseData::from_parts(200, Vec::new(), body),
        recorded_at: Some("2026-12-18T10:00:00Z".into()),
        edited_at: None,
        url_warning: false,
        refresh_failure: None,
    }
}

fn mark() -> RefreshFailure {
    RefreshFailure {
        status: 500,
        at: "2026-12-29T10:15:00Z".into(),
    }
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), None).unwrap();
    (dir, store)
}

fn key_of(entry: &StoredResponse) -> RequestKey {
    RequestKey::parse(&entry.key).unwrap()
}

fn file_of(dir: &tempfile::TempDir, key: &RequestKey) -> std::path::PathBuf {
    dir.path()
        .join("sets/default/responses")
        .join(format!("{key}.json"))
}

#[test]
fn a_file_without_a_mark_is_rewritten_identically() {
    let (dir, store) = open();
    let stored = entry("http://a/x", b"one");
    store.write("default", Kind::Recorded, &stored).unwrap();
    let path = file_of(&dir, &key_of(&stored));
    let before = std::fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&before).contains("refresh_failure"));

    let read = store
        .read("default", Kind::Recorded, &key_of(&stored))
        .unwrap()
        .unwrap();
    store.write("default", Kind::Recorded, &read).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn the_mark_survives_reopening_the_store() {
    let (dir, store) = open();
    let mut stored = entry("http://a/x", b"one");
    stored.refresh_failure = Some(mark());
    store.write("default", Kind::Recorded, &stored).unwrap();
    drop(store);

    let store = Store::open(dir.path(), None).unwrap();
    let read = store
        .read("default", Kind::Recorded, &key_of(&stored))
        .unwrap()
        .unwrap();
    assert_eq!(read.refresh_failure, Some(mark()));
    assert_eq!(read.schema_version, 1);
}

#[test]
fn update_sees_what_is_stored_and_writes_only_what_it_is_given() {
    let (dir, store) = open();
    let stored = entry("http://a/x", b"one");
    let key = key_of(&stored);

    let absent = store
        .update("default", &key, |current| {
            (None, matches!(current, Ok(None)))
        })
        .unwrap();
    assert!(absent);
    assert!(!file_of(&dir, &key).exists());

    store
        .update("default", &key, |_| (Some(stored.clone()), ()))
        .unwrap();
    let present = store
        .update("default", &key, |current| {
            (None, matches!(current, Ok(Some(_))))
        })
        .unwrap();
    assert!(present);

    std::fs::write(file_of(&dir, &key), "not json").unwrap();
    let corrupt = store
        .update("default", &key, |current| {
            (None, matches!(current, Err(CoreError::Corrupt { .. })))
        })
        .unwrap();
    assert!(corrupt);
}

#[test]
fn update_in_a_set_that_does_not_exist_creates_nothing() {
    let (dir, store) = open();
    let stored = entry("http://a/x", b"one");
    let result = store.update("gone", &key_of(&stored), |_| (Some(stored.clone()), ()));
    assert!(matches!(result, Err(CoreError::SetNotFound(_))));
    assert!(!dir.path().join("sets/gone").exists());
}

#[test]
fn simultaneous_writes_of_one_key_never_mix() {
    let (_dir, store) = open();
    let store = Arc::new(store);
    let key = key_of(&entry("http://a/x", b""));
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let store = store.clone();
            let key = key.clone();
            thread::spawn(move || {
                let stored = entry("http://a/x", &vec![b'a' + n; 100 + usize::from(n) * 5000]);
                for turn in 0..50 {
                    if turn % 2 == 0 {
                        store.write("default", Kind::Recorded, &stored).unwrap();
                    } else {
                        store
                            .update("default", &key, |current| {
                                current.expect("a whole entry");
                                (Some(stored.clone()), ())
                            })
                            .unwrap();
                    }
                    store
                        .read("default", Kind::Recorded, &key)
                        .expect("a whole entry")
                        .expect("present");
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn a_deleted_entry_does_not_come_back_when_it_is_being_marked() {
    let (_dir, store) = open();
    let store = Arc::new(store);
    let stored = entry("http://a/x", &vec![b'x'; 20_000]);
    let key = key_of(&stored);
    for turn in 0..100 {
        store.write("default", Kind::Recorded, &stored).unwrap();
        let marker = {
            let store = store.clone();
            let key = key.clone();
            thread::spawn(move || {
                store
                    .update("default", &key, |current| {
                        let marked = current.unwrap().map(|mut entry| {
                            entry.refresh_failure = Some(mark());
                            entry
                        });
                        (marked, ())
                    })
                    .unwrap();
            })
        };
        if turn % 2 == 0 {
            store.delete("default", Kind::Recorded, &key).unwrap();
        } else {
            store.clear_responses("default").unwrap();
        }
        marker.join().unwrap();
        assert!(
            store
                .read("default", Kind::Recorded, &key)
                .unwrap()
                .is_none(),
            "turn {turn}"
        );
    }
}
