use proxy_core::key::{sha256_hex, RequestKey};
use proxy_core::store::{BodyEncoding, Kind, RequestInfo, ResponseData, Store, StoredResponse};
use proxy_core::CoreError;

fn entry(url: &str, body: &[u8]) -> StoredResponse {
    let key = RequestKey::compute("GET", url, b"");
    StoredResponse {
        schema_version: 1,
        key: key.to_string(),
        request: RequestInfo {
            method: "GET".into(),
            url: url.into(),
            body_sha256: sha256_hex(b""),
        },
        response: ResponseData::from_parts(
            200,
            vec![("content-type".into(), "text/plain".into())],
            body,
        ),
        recorded_at: Some("2026-12-18T10:00:00Z".into()),
        edited_at: None,
        url_warning: false,
        refresh_failure: None,
    }
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), None).unwrap();
    (dir, store)
}

#[test]
fn opening_an_empty_store_creates_the_default_set() {
    let (_dir, store) = open();
    assert_eq!(store.active_set(), "default");
    assert_eq!(store.list_sets().unwrap(), vec!["default".to_string()]);
}

#[test]
fn write_then_read_round_trips() {
    let (_dir, store) = open();
    let e = entry("http://example.com/a", b"hello");
    store.write("default", Kind::Recorded, &e).unwrap();
    let key = RequestKey::parse(&e.key).unwrap();
    assert_eq!(
        store.read("default", Kind::Recorded, &key).unwrap(),
        Some(e)
    );
    assert_eq!(store.read("default", Kind::Edited, &key).unwrap(), None);
}

#[test]
fn binary_bodies_are_stored_as_base64() {
    let (_dir, store) = open();
    let e = entry("http://example.com/bin", &[0xff, 0xfe, 0x00]);
    assert_eq!(e.response.body_encoding, BodyEncoding::Base64);
    store.write("default", Kind::Recorded, &e).unwrap();
    let key = RequestKey::parse(&e.key).unwrap();
    let back = store
        .read("default", Kind::Recorded, &key)
        .unwrap()
        .unwrap();
    assert_eq!(back.response.body_bytes().unwrap(), vec![0xff, 0xfe, 0x00]);
}

#[test]
fn forbidden_headers_are_rejected_on_write() {
    let (_dir, store) = open();
    for name in [
        "Set-Cookie",
        "cookie",
        "Authorization",
        "proxy-authorization",
    ] {
        let mut e = entry("http://example.com/s", b"x");
        e.response.headers.push((name.into(), "secret".into()));
        let err = store.write("default", Kind::Recorded, &e).unwrap_err();
        assert!(matches!(err, CoreError::InvalidResponse(_)), "{name}");
    }
}

#[test]
fn invalid_status_schema_and_key_are_rejected() {
    let (_dir, store) = open();
    let mut e = entry("http://example.com/a", b"x");
    e.response.status = 99;
    assert!(store.write("default", Kind::Recorded, &e).is_err());
    e.response.status = 600;
    assert!(store.write("default", Kind::Recorded, &e).is_err());

    let mut e = entry("http://example.com/a", b"x");
    e.schema_version = 2;
    assert!(store.write("default", Kind::Recorded, &e).is_err());

    let mut e = entry("http://example.com/a", b"x");
    e.key = "nope".into();
    assert!(store.write("default", Kind::Recorded, &e).is_err());
}

#[test]
fn a_forbidden_header_added_by_hand_makes_the_file_corrupt() {
    let (dir, store) = open();
    let e = entry("http://example.com/a", b"x");
    store.write("default", Kind::Recorded, &e).unwrap();
    let path = dir
        .path()
        .join("sets/default/responses")
        .join(format!("{}.json", e.key));
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\"content-type\"", "\"set-cookie\"");
    std::fs::write(&path, text).unwrap();
    let key = RequestKey::parse(&e.key).unwrap();
    assert!(matches!(
        store.read("default", Kind::Recorded, &key),
        Err(CoreError::Corrupt { .. })
    ));
}

#[test]
fn corrupt_files_are_reported_not_fatal() {
    let (dir, store) = open();
    let key = RequestKey::compute("GET", "http://example.com/x", b"");
    let path = dir
        .path()
        .join("sets/default/responses")
        .join(format!("{key}.json"));
    std::fs::write(&path, "{ not json").unwrap();
    assert!(matches!(
        store.read("default", Kind::Recorded, &key),
        Err(CoreError::Corrupt { .. })
    ));
    // Other entries keep working.
    let e = entry("http://example.com/ok", b"fine");
    store.write("default", Kind::Recorded, &e).unwrap();
}

#[test]
fn writes_leave_no_temporary_files() {
    let (dir, store) = open();
    let e = entry("http://example.com/a", b"x");
    store.write("default", Kind::Recorded, &e).unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path().join("sets/default/responses"))
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec![format!("{}.json", e.key)]);
}

#[test]
fn keys_lists_recorded_and_edited_entries_once() {
    let (_dir, store) = open();
    let a = entry("http://example.com/a", b"1");
    let b = entry("http://example.com/b", b"2");
    store.write("default", Kind::Recorded, &a).unwrap();
    store.write("default", Kind::Recorded, &b).unwrap();
    let mut edited = a.clone();
    edited.recorded_at = None;
    edited.edited_at = Some("2026-12-18T11:00:00Z".into());
    store.write("default", Kind::Edited, &edited).unwrap();
    assert_eq!(store.keys("default").unwrap().len(), 2);
}
