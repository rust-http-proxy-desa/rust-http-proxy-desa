//! Bounds of the inspector and how a body is turned into text.

use bytes::Bytes;
use proxy_core::api::{SaveOutcome, Source};
use proxy_core::inspector::{
    BodyNote, Exchange, Inspector, Message, DECODED_BODY_BYTES, REDACTED, RETAINED_BODY_BYTES,
};
use proxy_core::store::ResponseData;
use proxy_core::Mode;

fn exchange(id: u64, response_body: &'static str) -> Exchange {
    Exchange {
        id,
        method: "GET".into(),
        url: format!("http://h/{id}"),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: None,
        at: "2026-12-21T10:00:00Z".into(),
        status: Some(200),
        request: Message::default(),
        response: Message::from_response(&[], &Bytes::from_static(response_body.as_bytes())),
        request_sha256: String::new(),
        verify_tls: true,
        via_target: false,
        save: SaveOutcome::NotRecording,
        simulated: None,
        target: None,
    }
}

fn response(headers: &[(&str, &str)], body: &[u8]) -> Message {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    Message::from_response(&headers, &Bytes::copy_from_slice(body))
}

#[test]
fn the_oldest_exchanges_are_dropped_beyond_the_count_limit() {
    let inspector = Inspector::with_limits(3, usize::MAX);
    for id in 1..=5 {
        inspector.record(exchange(id, "x"));
    }
    assert_eq!(inspector.len(), 3);
    assert!(inspector.get(1).is_none());
    assert!(inspector.get(2).is_none());
    for id in 3..=5 {
        assert_eq!(inspector.get(id).unwrap().id, id);
    }
}

#[test]
fn the_oldest_exchanges_are_dropped_beyond_the_size_limit() {
    let inspector = Inspector::with_limits(100, 10);
    inspector.record(exchange(1, "123456"));
    inspector.record(exchange(2, "123456"));
    assert!(inspector.get(1).is_none(), "12 bytes do not fit in 10");
    assert!(inspector.get(2).is_some());

    inspector.record(exchange(3, "1234567890123"));
    assert_eq!(inspector.len(), 1, "an exchange alone over the limit stays");
    assert!(inspector.get(3).is_some());
}

#[test]
fn an_empty_inspector_knows_nothing() {
    let inspector = Inspector::default();
    assert!(inspector.is_empty());
    assert!(inspector.get(1).is_none());
}

#[test]
fn json_is_indented_without_reordering_keys_or_touching_strings() {
    let message = response(
        &[("content-type", "application/problem+json; charset=utf-8")],
        br#"{"b":[2,3],"a":{"x":"1,2"},"e":{},"l":[ ],"s":"a\"b,c:{"}"#,
    );
    let expected = "{\n  \"b\": [\n    2,\n    3\n  ],\n  \"a\": {\n    \"x\": \"1,2\"\n  },\n  \"e\": {},\n  \"l\": [],\n  \"s\": \"a\\\"b,c:{\"\n}";
    assert_eq!(message.view().text.as_deref(), Some(expected));
}

#[test]
fn text_that_only_looks_like_json_is_left_alone() {
    let broken = response(&[("content-type", "application/json")], br#"{"a":1,"#);
    assert_eq!(broken.view().text.as_deref(), Some(r#"{"a":1,"#));

    let plain = response(&[("content-type", "text/plain")], b"a, b: {c}");
    assert_eq!(plain.view().text.as_deref(), Some("a, b: {c}"));

    let empty = response(&[], b"");
    let view = empty.view();
    assert_eq!(view.text.as_deref(), Some(""));
    assert_eq!(view.size, 0);
    assert!(view.notes.is_empty());
}

#[test]
fn the_view_says_when_the_text_is_valid_json_treated_as_such() {
    let json = [("content-type", "application/json")];
    type Case<'a> = (&'a [(&'a str, &'a str)], &'a [u8], bool);
    let cases: [Case; 9] = [
        (&json, br#"{"a":1}"#, true),
        (&[], br#"{"a":1}"#, true),
        (&[], b"[1,2]", true),
        (&[("content-type", "text/plain")], br#"{"a":1}"#, true),
        (&json, b"42", true),
        (&json, br#"{"a":1,}"#, false),
        (&[], b"hola", false),
        (&[], b"<html></html>", false),
        (&[], &[0x00, 0x01, 0x02], false),
    ];
    for (headers, body, expected) in cases {
        let view = response(headers, body).view();
        assert_eq!(
            view.json,
            expected,
            "{:?} with {headers:?}",
            String::from_utf8_lossy(body)
        );
    }
    // A scalar is JSON only when the headers say so.
    assert!(!response(&[], b"42").view().json);
}

#[test]
fn the_text_of_a_json_is_what_the_formatter_gives_and_a_broken_one_is_kept() {
    let original = br#"{"b":[2,3],"a":{"x":"1,2"}}"#;
    let view = response(&[("content-type", "application/json")], original).view();
    assert!(view.json);
    assert_eq!(
        view.text.as_deref(),
        proxy_core::jsontext::pretty(std::str::from_utf8(original).unwrap()).as_deref()
    );

    let broken = response(&[("content-type", "application/json")], br#"{"a":1,}"#).view();
    assert!(!broken.json);
    assert_eq!(broken.text.as_deref(), Some(r#"{"a":1,}"#), "not repaired");
}

#[test]
fn a_broken_compressed_body_shows_what_could_be_read() {
    // The start of a gzip stream, cut short.
    let message = response(
        &[("content-encoding", "gzip")],
        &[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00],
    );
    let view = message.view();
    assert_eq!(view.text.as_deref(), Some(""));
    assert!(view
        .notes
        .contains(&BodyNote::DecodeFailed("gzip".to_string())));
}

#[test]
fn identity_is_not_a_compression() {
    let message = response(&[("content-encoding", "identity")], b"plain");
    let view = message.view();
    assert_eq!(view.text.as_deref(), Some("plain"));
    assert!(view.notes.is_empty());
}

#[test]
fn text_that_is_not_utf8_is_shown_with_a_note() {
    let message = response(&[], b"caf\xe9");
    let view = message.view();
    assert_eq!(view.text.as_deref(), Some("caf\u{fffd}"));
    assert_eq!(view.notes, vec![BodyNote::NotUtf8]);
}

#[test]
fn a_long_text_is_delivered_whole() {
    // Both are below the limit the inspector keeps, so nothing is cut: the
    // interface decides how to show a long text, not the core (FR-002).
    for body in ["é".repeat(1024 * 1024), "x".repeat(3 * 1024 * 1024)] {
        let message = response(&[], body.as_bytes());
        let view = message.view();
        assert_eq!(view.text.as_deref(), Some(body.as_str()));
        assert_eq!(view.size, body.len());
        assert!(view.notes.is_empty(), "{:?}", view.notes);
    }
}

#[test]
fn secret_headers_are_redacted_whatever_their_case() {
    let message = response(
        &[
            ("Set-Cookie", "a=1"),
            ("SET-COOKIE", "b=2"),
            ("Authorization", "Bearer x"),
            ("X-Fine", "ok"),
        ],
        b"",
    );
    let values: Vec<&str> = message.headers.iter().map(|(_, v)| v.as_str()).collect();
    assert_eq!(values, vec![REDACTED, REDACTED, REDACTED, "ok"]);
}

#[test]
fn a_stored_response_keeps_its_headers_and_its_bytes() {
    let headers = vec![
        ("content-type".to_string(), "image/png".to_string()),
        ("x-a".to_string(), "1".to_string()),
    ];
    let data = ResponseData::from_parts(200, headers.clone(), &[0xff, 0x00, 0x01]);
    let message = Message::from_stored(&data).unwrap();
    assert_eq!(message.headers, headers);
    assert_eq!(&message.body[..], &[0xff, 0x00, 0x01]);
    assert_eq!(message.body_len, 3);
}

#[test]
fn a_stored_response_is_never_cut() {
    let body = vec![b'x'; RETAINED_BODY_BYTES + 10];
    let data = ResponseData::from_parts(200, vec![], &body);
    let message = Message::from_stored(&data).unwrap();
    assert!(!message.is_cut());
    assert_eq!(message.body.len(), body.len());
}

#[test]
fn a_stored_response_with_broken_base64_is_an_error() {
    let mut data = ResponseData::from_parts(200, vec![], &[0xff]);
    data.body = "not base64!".into();
    assert!(Message::from_stored(&data).is_err());
}

/// `{"b":[2,3]}` as a zstd frame with its checksum.
const ZSTD_JSON: [u8; 24] = [
    0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x38, 0x59, 0x00, 0x00, 0x7b, 0x22, 0x62, 0x22, 0x3a, 0x5b, 0x32,
    0x2c, 0x33, 0x5d, 0x7d, 0x66, 0x5c, 0x25, 0x5d,
];

/// A zstd frame without checksum made of these blocks: `(type, size, data)`,
/// where type 0 is raw and 1 is a byte repeated `size` times.
fn zstd_frame(blocks: &[(u32, usize, &[u8])]) -> Vec<u8> {
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x38];
    for (index, (kind, size, data)) in blocks.iter().enumerate() {
        let last = u32::from(index + 1 == blocks.len());
        let header = ((*size as u32) << 3) | (kind << 1) | last;
        frame.extend_from_slice(&header.to_le_bytes()[..3]);
        frame.extend_from_slice(data);
    }
    frame
}

fn zstd_view(body: &[u8]) -> proxy_core::inspector::BodyView {
    response(&[("content-encoding", "zstd")], body).view()
}

fn failed_zstd() -> BodyNote {
    BodyNote::DecodeFailed("zstd".to_string())
}

#[test]
fn zstandard_is_read() {
    let view = zstd_view(&ZSTD_JSON);
    assert_eq!(view.notes, vec![BodyNote::Decompressed("zstd".into())]);
    assert_eq!(view.size, 11);
    assert!(view.json);
}

#[test]
fn zstandard_frames_follow_one_another_and_the_skippable_ones_are_ignored() {
    let two = [ZSTD_JSON, ZSTD_JSON].concat();
    assert_eq!(
        zstd_view(&two).text.as_deref(),
        Some(r#"{"b":[2,3]}{"b":[2,3]}"#)
    );
    let mut skipping = vec![0x50, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 1, 2, 3];
    skipping.extend_from_slice(&ZSTD_JSON);
    let view = zstd_view(&skipping);
    assert_eq!(view.size, 11);
    assert_eq!(view.notes, vec![BodyNote::Decompressed("zstd".into())]);
}

#[test]
fn damaged_zstandard_is_reported() {
    let mut wrong_checksum = ZSTD_JSON;
    wrong_checksum[23] ^= 0x55;
    let mut trailing = ZSTD_JSON.to_vec();
    trailing.extend_from_slice(b"junk");
    let cut_skip = [0x50, 0x2a, 0x4d, 0x18, 9, 0, 0, 0, 1];
    for bad in [
        &ZSTD_JSON[..12],
        &ZSTD_JSON[..20],
        &wrong_checksum[..],
        &trailing[..],
        &cut_skip[..],
        b"plain text",
    ] {
        let view = zstd_view(bad);
        assert!(view.notes.contains(&failed_zstd()), "{:?}", view.notes);
    }
}

#[test]
fn zstandard_can_be_chained_with_another_compression() {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"chained").unwrap();
    let gzip = encoder.finish().unwrap();
    let body = zstd_frame(&[(0, gzip.len(), &gzip)]);
    let view = response(&[("content-encoding", "gzip, zstd")], &body).view();
    assert_eq!(view.text.as_deref(), Some("chained"));
    assert_eq!(
        view.notes,
        vec![BodyNote::Decompressed("gzip, zstd".into())]
    );
}

#[test]
fn a_zstandard_bomb_stops_at_the_limit() {
    let block: (u32, usize, &[u8]) = (1, 128 * 1024, b"x");
    let body = zstd_frame(&vec![block; DECODED_BODY_BYTES / (128 * 1024) + 2]);
    let view = zstd_view(&body);
    assert!(
        view.notes.contains(&BodyNote::DecodedTooLarge),
        "{:?}",
        view.notes
    );
    assert!(view.size <= DECODED_BODY_BYTES);
}

#[test]
fn an_empty_body_is_not_a_broken_compression() {
    for encoding in ["gzip", "br", "deflate", "zstd"] {
        let view = response(&[("content-encoding", encoding)], b"").view();
        assert_eq!(view.text.as_deref(), Some(""), "{encoding}");
        assert!(view.notes.is_empty(), "{encoding}: {:?}", view.notes);
    }
}

#[test]
fn a_huge_json_is_not_indented() {
    let text = format!("[{}1]", "1,".repeat(RETAINED_BODY_BYTES / 2));
    let data = ResponseData::from_parts(200, vec![], text.as_bytes());
    let view = Message::from_stored(&data).unwrap().view();
    assert!(!view.json);
    assert_eq!(view.text.as_deref(), Some(text.as_str()));
}
