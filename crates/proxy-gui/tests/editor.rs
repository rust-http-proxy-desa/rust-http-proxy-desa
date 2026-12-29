use std::io::Write;

use proxy_core::store::{BodyEncoding, RequestInfo, ResponseData, StoredResponse};
use proxy_gui::body_edit::{BodyEdit, Preserved};
use proxy_gui::body_text::RICH_BODY_BYTES;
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
        refresh_failure: None,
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
    assert_eq!(editor.body_edit, BodyEdit::Preserved(Preserved::NotUtf8));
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
    assert_eq!(
        editor.body_edit,
        BodyEdit::Preserved(Preserved::TooLarge(big.len()))
    );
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
    let limit = RICH_BODY_BYTES;
    editor.sync(Some(&detail(
        Some(stored("y".repeat(limit).as_bytes(), "t1")),
        None,
    )));
    assert!(editor.body_editable());

    editor.sync(Some(&detail(Some(stored(&[0xff, 0x00], "t2")), None)));
    assert_eq!(editor.body_edit, BodyEdit::Preserved(Preserved::Binary));
    assert!(!editor.body_editable());

    editor.sync(Some(&detail(Some(stored(b"text", "t3")), None)));
    assert_eq!(
        editor.body_edit,
        BodyEdit::Editable,
        "the reason does not outlive the response"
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

fn gzip_with(body: &[u8], level: flate2::Compression) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), level);
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

fn gzip(body: &str) -> Vec<u8> {
    gzip_with(body.as_bytes(), flate2::Compression::default())
}

/// A stored response with these headers, as a server that compresses sends it.
fn stored_with(headers: &[(&str, &str)], body: &[u8]) -> StoredResponse {
    let mut response = stored(b"", "t1");
    let headers = headers
        .iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    response.response = ResponseData::from_parts(200, headers, body);
    response
}

fn gzipped(content_type: &str, body: &str) -> StoredResponse {
    stored_with(
        &[("content-type", content_type), ("content-encoding", "gzip")],
        &gzip(body),
    )
}

fn loaded(recorded: StoredResponse) -> EditorState {
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(recorded), None)));
    editor
}

#[test]
fn a_compressed_json_opens_readable_and_can_be_edited() {
    let mut editor = loaded(gzipped("application/json", r#"{"a":1}"#));
    assert_eq!(editor.body_edit, BodyEdit::Editable);
    assert_eq!(editor.body, "{\n  \"a\": 1\n}");
    assert!(!editor.is_dirty(), "opening is not a change");

    editor.body = r#"{"a":2}"#.into();
    assert!(editor.is_dirty());
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.body_encoding, BodyEncoding::Utf8);
    assert_eq!(edit.body, r#"{"a":2}"#);
    assert_eq!(
        edit.headers,
        vec![("content-type".to_string(), "application/json".to_string())]
    );
}

#[test]
fn a_compressed_text_and_a_compressed_edition_are_editable_too() {
    let editor = loaded(gzipped("text/html", "<p>hi</p>"));
    assert_eq!(editor.body_edit, BodyEdit::Editable);
    assert_eq!(editor.body, "<p>hi</p>");

    let mut edited = gzipped("text/plain", "edited");
    edited.edited_at = Some("t2".into());
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(b"recorded", "t1")), Some(edited))));
    assert_eq!(editor.body_edit, BodyEdit::Editable);
    assert_eq!(editor.body, "edited");
}

#[test]
fn a_minified_json_is_not_a_change_until_it_is_touched() {
    let recorded = stored(br#"{"a":[1,2]}"#, "t1");
    let mut editor = loaded(recorded.clone());
    assert!(!editor.is_dirty());
    assert!(editor.body.contains('\n'), "shown indented");
    editor.status = "201".into();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.body, recorded.response.body, "saved as it was");
}

#[test]
fn changing_only_the_status_keeps_the_compressed_bytes() {
    let recorded = gzipped("application/json", r#"{"a":1}"#);
    let mut editor = loaded(recorded.clone());
    editor.status = "500".into();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.status, 500);
    assert_eq!(edit.body, recorded.response.body);
    assert_eq!(edit.body_encoding, recorded.response.body_encoding);
    assert_eq!(edit.headers, recorded.response.headers);
}

#[test]
fn a_stored_body_above_the_inspector_limit_is_kept_whole() {
    let bytes = gzip_with(&vec![b'x'; 9 * 1024 * 1024], flate2::Compression::none());
    assert!(bytes.len() > 8 * 1024 * 1024);
    let recorded = stored_with(&[("content-encoding", "gzip")], &bytes);
    let mut editor = loaded(recorded.clone());
    editor.status = "201".into();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.body_bytes().unwrap(), bytes);
}

#[test]
fn a_json_that_only_passes_the_limit_when_indented_stays_editable() {
    let compact = format!("[{}1]", "1,".repeat(200_000));
    assert!(compact.len() < RICH_BODY_BYTES);
    let editor = loaded(gzipped("application/json", &compact));
    assert_eq!(editor.body_edit, BodyEdit::Editable);
    assert_eq!(editor.body, compact);
}

#[test]
fn clearing_a_compressed_body_saves_an_empty_one_without_compression() {
    let mut editor = loaded(gzipped("text/plain", "hello"));
    editor.body.clear();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.body, "");
    assert!(edit.headers.iter().all(|(n, _)| n != "content-encoding"));
}

const ENCODING_ERROR: &str = "La cabecera «content-encoding» indica cómo está comprimido el cuerpo guardado: déjala como estaba";

/// The header lines a person could leave that no longer say what the bytes are.
const WRONG_ENCODINGS: [&str; 3] = [
    "content-type: text/plain",
    "content-type: text/plain\ncontent-encoding: br",
    "content-type: text/plain\ncontent-encoding: gzip\ncontent-encoding: br",
];

#[test]
fn an_untouched_body_does_not_allow_its_encoding_to_change() {
    let mut editor = loaded(gzipped("text/plain", "hello"));
    for typed in WRONG_ENCODINGS {
        editor.headers = typed.into();
        assert_eq!(
            editor.build().unwrap_err(),
            format!("{ENCODING_ERROR} o modifica el cuerpo."),
            "{typed}"
        );
        assert_eq!(editor.headers, typed, "what was typed stays");
    }

    let mut plain = loaded(stored(b"hello", "t2"));
    plain.headers.push_str("\ncontent-encoding: gzip");
    assert!(plain.build().is_err(), "it cannot be added either");
}

#[test]
fn a_body_that_cannot_be_edited_only_asks_to_leave_the_encoding() {
    let mut editor = loaded(stored_with(
        &[("content-encoding", "gzip")],
        &gzip_with(&[0xff, 0x00, 0x01], flate2::Compression::default()),
    ));
    editor.headers.clear();
    assert_eq!(editor.build().unwrap_err(), format!("{ENCODING_ERROR}."));
}

#[test]
fn writing_the_same_encoding_differently_is_not_a_change() {
    let recorded = gzipped("text/plain", "hello");
    let mut editor = loaded(recorded.clone());
    editor.headers = "content-type: text/plain\nContent-Encoding:  GZip , identity".into();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.body, recorded.response.body);
}

#[test]
fn a_changed_body_drops_whatever_encoding_was_written() {
    let mut editor = loaded(gzipped("text/plain", "hello"));
    editor.body = "bye".into();
    editor.headers = "content-encoding: br".into();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.body, "bye");
    assert!(edit.headers.is_empty());
}

#[test]
fn reverting_brings_back_the_readable_text_and_forgets_the_error() {
    let mut editor = loaded(gzipped("application/json", r#"{"a":1}"#));
    let (status, headers, body) = (
        editor.status.clone(),
        editor.headers.clone(),
        editor.body.clone(),
    );
    editor.status = "500".into();
    editor.headers = "x: 1".into();
    editor.body = "typed".into();
    editor.error = Some("e".into());
    editor.revert();
    assert_eq!(
        (&editor.status, &editor.headers, &editor.body),
        (&status, &headers, &body)
    );
    assert!(editor.error.is_none());
    assert!(!editor.is_dirty());
}

/// Loads a response that cannot be edited, checks why, and that the status and
/// another header can still be saved with the body untouched.
fn preserved(headers: &[(&str, &str)], body: &[u8], why: Preserved, message: &str) -> EditorState {
    let recorded = stored_with(headers, body);
    let mut editor = loaded(recorded.clone());
    assert_eq!(editor.body_edit, BodyEdit::Preserved(why.clone()));
    assert_eq!(why.describe(), message);

    let loaded_headers = editor.headers.clone();
    editor.status = "503".into();
    editor.headers = format!("{loaded_headers}\nx-new: 1")
        .trim_start()
        .to_string();
    let edit = editor.build().unwrap().response;
    assert_eq!(edit.status, 503);
    assert_eq!(edit.body, recorded.response.body);
    assert_eq!(edit.body_encoding, recorded.response.body_encoding);
    assert!(edit
        .headers
        .contains(&("x-new".to_string(), "1".to_string())));
    editor.revert();
    editor
}

#[test]
fn an_unknown_compression_is_named() {
    let editor = preserved(
        &[("content-encoding", "compress")],
        &[0x1f, 0x9d, 0x90],
        Preserved::UnsupportedEncoding("compress".into()),
        "El cuerpo viene comprimido con «compress», que no se sabe leer: se conserva tal cual y no se puede editar aquí.",
    );
    assert_eq!(editor.body, "");
}

#[test]
fn damaged_compression_is_never_called_binary() {
    for body in [&b"\x1f\x8b\x08\x00\x00\x00"[..], b"this is plain text"] {
        let editor = preserved(
            &[("content-encoding", "gzip")],
            body,
            Preserved::DecodeFailed("gzip".into()),
            "El cuerpo dice venir comprimido con «gzip», pero no se pudo leer entero: se conserva tal cual y no se puede editar aquí.",
        );
        assert_eq!(editor.body, "", "no partial text");
    }
}

#[test]
fn a_body_too_big_to_decompress_is_said_to_be_so() {
    let body = gzip_with(&vec![0u8; 17 * 1024 * 1024], flate2::Compression::fast());
    preserved(
        &[("content-encoding", "gzip")],
        &body,
        Preserved::DecodedTooLarge("gzip".into()),
        "El cuerpo, comprimido con «gzip», ocupa demasiado al descomprimirlo: se conserva tal cual y no se puede editar aquí.",
    );
}

#[test]
fn a_compressed_binary_body_is_binary_and_latin_1_is_shown() {
    preserved(
        &[("content-encoding", "gzip")],
        &gzip_with(&[0xff, 0x00, 0x01], flate2::Compression::default()),
        Preserved::Binary,
        "El cuerpo es binario: se conserva tal cual y no se puede editar aquí.",
    );
    let editor = preserved(
        &[],
        b"caf\xe9",
        Preserved::NotUtf8,
        "El texto no es UTF-8 válido: se conserva tal cual y no se puede editar aquí.",
    );
    assert_eq!(editor.body, "caf\u{fffd}");
}

#[test]
fn a_small_compressed_body_that_is_long_once_read_is_shown_whole() {
    let text = "y".repeat(600 * 1024);
    let body = gzip(&text);
    assert!(body.len() < RICH_BODY_BYTES);
    let editor = preserved(
        &[("content-encoding", "gzip")],
        &body,
        Preserved::TooLarge(text.len()),
        "El cuerpo ocupa 600.0 KB: se muestra completo pero no se edita; se conserva tal cual.",
    );
    assert_eq!(editor.body, text);
}

#[test]
fn a_newer_recording_reloads_an_untouched_editor() {
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(b"one", "t1")), None)));
    editor.sync(Some(&detail(Some(stored(b"two", "t2")), None)));
    assert_eq!(editor.body, "two");
}

#[test]
fn a_newer_recording_does_not_overwrite_what_is_being_typed() {
    for change in [
        (|e: &mut EditorState| e.status = "503".into()) as fn(&mut EditorState),
        |e| e.headers = "x: 1".into(),
        |e| e.body = "typing".into(),
    ] {
        let mut editor = EditorState::default();
        editor.sync(Some(&detail(Some(stored(b"one", "t1")), None)));
        change(&mut editor);
        let typed = (
            editor.status.clone(),
            editor.headers.clone(),
            editor.body.clone(),
        );
        let newer = detail(Some(stored(b"two", "t2")), None);
        editor.expect_refresh(&newer.key);
        editor.sync(Some(&newer));
        assert_eq!(
            (&editor.status, &editor.headers, &editor.body),
            (&typed.0, &typed.1, &typed.2)
        );
        editor.revert();
        editor.sync(Some(&newer));
        assert_eq!(editor.body, "two");
    }
}

#[test]
fn another_edit_reloads_even_over_unsaved_changes() {
    let mut editor = EditorState::default();
    editor.sync(Some(&detail(Some(stored(b"one", "t1")), None)));
    editor.body = "typing".into();
    editor.expect_refresh(&"a".repeat(64));
    let mut edited = stored(b"edited", "t1");
    edited.recorded_at = None;
    edited.edited_at = Some("t3".into());
    editor.sync(Some(&detail(Some(stored(b"one", "t1")), Some(edited))));
    assert_eq!(editor.body, "edited");
}
