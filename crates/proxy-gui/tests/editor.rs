use proxy_core::store::{BodyEncoding, RequestInfo, ResponseData, StoredResponse};
use proxy_gui::editor::{format_headers, parse_headers, EditorState};
use proxy_gui::state::Detail;

fn stored(body: &[u8], recorded_at: &str) -> StoredResponse {
    StoredResponse {
        schema_version: 1,
        key: "a".repeat(64),
        request: RequestInfo {
            method: "GET".into(),
            url: "http://h/x".into(),
            body_sha256: "0".repeat(64),
        },
        response: ResponseData::from_parts(
            200,
            vec![("content-type".into(), "text/plain".into())],
            body,
        ),
        recorded_at: Some(recorded_at.into()),
        edited_at: None,
        url_warning: false,
    }
}

fn detail(recorded: Option<StoredResponse>, edited: Option<StoredResponse>) -> Detail {
    let key = "a".repeat(64);
    Detail {
        key,
        recorded,
        edited,
    }
}

#[test]
fn headers_round_trip_and_blank_lines_are_ignored() {
    let headers = vec![
        ("a".to_string(), "1".to_string()),
        ("b".to_string(), "x: y".to_string()),
    ];
    assert_eq!(parse_headers(&format_headers(&headers)).unwrap(), headers);
    assert_eq!(parse_headers("\n  \nx: 1\n").unwrap().len(), 1);
}

#[test]
fn malformed_and_forbidden_headers_are_rejected_with_a_clear_message() {
    assert!(parse_headers("no colon here")
        .unwrap_err()
        .contains("Línea 1"));
    assert!(parse_headers(": value").unwrap_err().contains("nombre"));
    for name in [
        "Set-Cookie",
        "cookie",
        "Authorization",
        "proxy-authorization",
    ] {
        let error = parse_headers(&format!("{name}: x")).unwrap_err();
        assert!(error.contains("no se puede guardar"), "{error}");
    }
}

#[test]
fn the_editor_loads_the_recorded_response_and_builds_an_edit() {
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(b"hello", "t1")), None)));
    assert_eq!(editor.status, "200");
    assert_eq!(editor.body, "hello");
    editor.body = "changed".into();
    editor.status = "503".into();
    editor.headers = "content-type: text/html\nx-extra: 1".into();
    let edit = editor.build().unwrap();
    assert_eq!(edit.response.status, 503);
    assert_eq!(edit.response.body, "changed");
    assert_eq!(edit.response.headers.len(), 2);
    assert_eq!(edit.key, "a".repeat(64));
}

#[test]
fn an_existing_edit_is_shown_instead_of_the_recording() {
    let mut edited = stored(b"edited", "t1");
    edited.recorded_at = None;
    edited.edited_at = Some("t2".into());
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(b"recorded", "t1")), Some(edited))));
    assert_eq!(editor.body, "edited");
}

#[test]
fn typing_is_kept_until_the_response_changes_and_revert_restores_it() {
    let mut editor = EditorState::default();
    let d = detail(Some(stored(b"hello", "t1")), None);
    editor.sync(Some(&d));
    editor.body = "typing…".into();
    editor.sync(Some(&d));
    assert_eq!(editor.body, "typing…", "same version: do not overwrite");
    editor.revert();
    assert_eq!(editor.body, "hello");

    editor.body = "typing again".into();
    editor.sync(Some(&detail(Some(stored(b"newer", "t9")), None)));
    assert_eq!(editor.body, "newer", "a newer version replaces the text");

    editor.sync(None);
    assert!(editor.key().is_none());
}

#[test]
fn invalid_fields_give_a_message_and_no_response() {
    let mut editor = EditorState::default();
    assert!(editor.build().is_err());
    editor.sync(Some(&detail(Some(stored(b"x", "t1")), None)));
    for bad in ["", "abc", "99", "600", "-1"] {
        editor.status = bad.into();
        assert!(editor.build().unwrap_err().contains("100 y 599"), "{bad}");
    }
    editor.status = "200".into();
    editor.headers = "broken".into();
    assert!(editor.build().is_err());
}

#[test]
fn binary_bodies_are_kept_untouched() {
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(&[0xff, 0xfe], "t1")), None)));
    assert!(editor.body_is_binary);
    editor.status = "201".into();
    let edit = editor.build().unwrap();
    assert_eq!(edit.response.status, 201);
    assert_eq!(edit.response.body_encoding, BodyEncoding::Base64);
    assert_eq!(edit.response.body_bytes().unwrap(), vec![0xff, 0xfe]);
}
