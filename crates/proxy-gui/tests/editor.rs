use proxy_core::store::{BodyEncoding, RequestInfo, ResponseData, StoredResponse};
use proxy_gui::editor::{format_headers, parse_header_lines, parse_headers, EditorState};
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

#[test]
fn a_text_above_the_limit_is_loaded_whole_but_kept_untouched() {
    let big = "x".repeat(600 * 1024);
    let recorded = stored(big.as_bytes(), "t1");
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(recorded.clone()), None)));
    assert_eq!(editor.body.len(), big.len(), "it is shown whole");
    assert!(editor.body_too_large);
    assert!(!editor.body_is_binary);
    assert!(!editor.body_editable());

    editor.status = "201".into();
    editor.headers = "x-new: 1".into();
    editor.body.push_str("changed anyway");
    let built = editor.build().unwrap();
    assert_eq!(built.response.status, 201);
    assert!(built
        .response
        .headers
        .contains(&("x-new".to_string(), "1".to_string())));
    assert_eq!(built.response.body, recorded.response.body);
    assert_eq!(
        built.response.body_encoding,
        recorded.response.body_encoding
    );
}

#[test]
fn a_text_at_the_limit_and_a_binary_one_decide_if_the_body_is_editable() {
    let mut editor = EditorState::default();
    let limit = proxy_gui::body_text::RICH_BODY_BYTES;
    editor.sync(Some(&detail(
        Some(stored("y".repeat(limit).as_bytes(), "t1")),
        None,
    )));
    assert!(editor.body_editable());
    assert!(!editor.body_too_large);

    editor.sync(Some(&detail(Some(stored(&[0xff, 0xfe], "t2")), None)));
    assert!(editor.body_is_binary);
    assert!(!editor.body_editable());

    editor.sync(Some(&detail(Some(stored(b"text", "t3")), None)));
    assert!(editor.body_editable());
    assert!(
        !editor.body_too_large,
        "the flag does not outlive the response"
    );
}

#[test]
fn the_editor_knows_whether_there_are_unsaved_changes() {
    let mut editor = EditorState::default();
    assert!(!editor.is_dirty(), "nothing loaded");

    let d = detail(Some(stored(b"hello", "t1")), None);
    editor.sync(Some(&d));
    assert!(!editor.is_dirty());

    editor.status = "500".into();
    assert!(editor.is_dirty());
    editor.status = "200".into();
    assert!(!editor.is_dirty(), "putting it back is not a change");

    editor.headers.push_str("\nx-new: 1");
    assert!(editor.is_dirty());
    editor.revert();
    assert!(!editor.is_dirty());

    editor.body.push('!');
    assert!(editor.is_dirty());
    editor.revert();
    assert!(!editor.is_dirty());

    editor.body.push('!');
    editor.sync(Some(&detail(Some(stored(b"newer", "t9")), None)));
    assert!(
        !editor.is_dirty(),
        "a newer version replaces what was typed"
    );
}

#[test]
fn the_body_that_cannot_be_edited_never_counts_as_a_change() {
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(&[0xff, 0xfe], "t1")), None)));
    editor.body.push('x');
    assert!(!editor.is_dirty());

    let big = "x".repeat(600 * 1024);
    editor.sync(Some(&detail(Some(stored(big.as_bytes(), "t2")), None)));
    editor.body.push('x');
    assert!(!editor.is_dirty());
    editor.status = "404".into();
    assert!(editor.is_dirty());
}

#[test]
fn a_request_may_carry_secret_headers_but_a_response_may_not() {
    let text = "Authorization: Bearer x\ncookie: a=b\nx-ok: 1";
    let lines = parse_header_lines(text).unwrap();
    assert_eq!(
        lines,
        vec![
            ("Authorization".to_string(), "Bearer x".to_string()),
            ("cookie".to_string(), "a=b".to_string()),
            ("x-ok".to_string(), "1".to_string()),
        ]
    );
    assert!(parse_headers(text)
        .unwrap_err()
        .contains("no se puede guardar"));

    // The rest of the rules are the same.
    assert!(parse_header_lines("no colon")
        .unwrap_err()
        .contains("Línea 1"));
    assert!(parse_header_lines(": v").unwrap_err().contains("nombre"));
    assert_eq!(parse_header_lines("\n  \nx: 1\n").unwrap().len(), 1);
}
