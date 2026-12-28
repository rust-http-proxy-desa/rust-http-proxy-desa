//! The draft of an edited request: where it starts, what it validates and
//! what it sends (FR-019 to FR-024).

use std::io::Write;

use bytes::Bytes;
use proxy_core::api::{Command, Event, SaveOutcome, Source};
use proxy_core::inspector::{Exchange, Message, RETAINED_BODY_BYTES};
use proxy_core::resend::ResendBody;
use proxy_core::Mode;
use proxy_gui::body_text::RICH_BODY_BYTES;
use proxy_gui::exchange_edit::{
    finish_resend, request_blocked, Blocked, BodyEdit, Drafts, Preserved, RequestDraft,
};
use proxy_gui::state::{AppState, ExchangeView, Inspected, Navigation};

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

fn gzip(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

fn exchange(id: u64, key: Option<&str>, headers: &[(&str, &str)], body: &[u8]) -> Exchange {
    let headers: Vec<(String, String)> = headers.iter().map(|(n, v)| pair(n, v)).collect();
    Exchange {
        id,
        method: "POST".into(),
        url: "http://h/items?x=1".into(),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: key.map(str::to_string),
        at: "2026-12-21T10:00:00Z".into(),
        status: Some(200),
        request: Message::from_response(&headers, &Bytes::copy_from_slice(body)),
        response: Message::default(),
        request_sha256: "0".repeat(64),
        verify_tls: true,
        via_target: false,
        save: SaveOutcome::NotRecording,
        simulated: None,
        target: None,
    }
}

fn view(headers: &[(&str, &str)], body: &[u8]) -> ExchangeView {
    ExchangeView::new(exchange(7, Some(&"a".repeat(64)), headers, body))
}

fn json_view() -> ExchangeView {
    view(
        &[
            ("content-type", "application/json"),
            ("authorization", "Bearer topsecret"),
            ("cookie", "sid=topsecret"),
            ("x-id", "7"),
        ],
        br#"{"qty":1}"#,
    )
}

fn draft(view: &ExchangeView) -> RequestDraft {
    RequestDraft::from_exchange(view).expect("not blocked")
}

// --- where it starts ---

#[test]
fn it_starts_from_the_request_of_the_entry() {
    let view = json_view();
    let draft = draft(&view);
    assert_eq!(draft.method, "POST");
    assert_eq!(draft.url, "http://h/items?x=1");
    assert_eq!(draft.headers, "content-type: application/json\nx-id: 7");
    assert_eq!(draft.body, "{\n  \"qty\": 1\n}", "shown indented");
    assert_eq!(draft.body_edit, BodyEdit::Editable);
    assert_eq!(draft.omitted, vec!["authorization", "cookie"]);
    assert!(!draft.headers.contains("topsecret"));
    assert!(!draft.is_dirty());
}

#[test]
fn an_entry_without_key_can_be_resent() {
    let view = ExchangeView::new(exchange(7, None, &[], b""));
    assert_eq!(request_blocked(&view), None);
    assert!(RequestDraft::from_exchange(&view).is_ok());
}

// --- when it is not offered ---

#[test]
fn a_body_that_is_incomplete_or_unreadable_blocks_the_resend() {
    let cut = view(&[], &vec![b'x'; RETAINED_BODY_BYTES + 10]);
    assert!(matches!(
        request_blocked(&cut),
        Some(Blocked::CutAtCapture { .. })
    ));
    assert!(RequestDraft::from_exchange(&cut).is_err());

    let unknown = view(&[("content-encoding", "compress")], b"\x1f\x9d\x90");
    assert_eq!(
        request_blocked(&unknown),
        Some(Blocked::UnsupportedEncoding("compress".into()))
    );
    let broken = view(&[("content-encoding", "gzip")], b"this is not gzip");
    assert_eq!(
        request_blocked(&broken),
        Some(Blocked::DecodeFailed("gzip".into()))
    );
    let mut bomb = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let zeros = vec![0u8; 1024 * 1024];
    for _ in 0..17 {
        bomb.write_all(&zeros).unwrap();
    }
    let big = view(&[("content-encoding", "gzip")], &bomb.finish().unwrap());
    assert_eq!(
        request_blocked(&big),
        Some(Blocked::DecodedTooLarge("gzip".into()))
    );

    assert_eq!(request_blocked(&json_view()), None);
    assert_eq!(
        request_blocked(&view(&[("content-encoding", "gzip")], &gzip("{}"))),
        None
    );
}

#[test]
fn a_body_that_cannot_be_edited_is_kept_and_still_resent() {
    let binary = view(&[], &[0xff, 0xfe, 0x00]);
    assert_eq!(
        draft(&binary).body_edit,
        BodyEdit::Preserved(Preserved::Binary)
    );
    let latin = view(&[], b"caf\xe9");
    assert_eq!(
        draft(&latin).body_edit,
        BodyEdit::Preserved(Preserved::NotUtf8)
    );
    let len = RICH_BODY_BYTES + 1;
    let big = view(&[], "x".repeat(len).as_bytes());
    assert_eq!(
        draft(&big).body_edit,
        BodyEdit::Preserved(Preserved::TooLarge(len))
    );

    for (view, bytes) in [
        (&binary, vec![0xff, 0xfe, 0x00]),
        (&latin, b"caf\xe9".to_vec()),
    ] {
        let mut draft = draft(view);
        draft.method = "PUT".into();
        let request = draft.build(7).unwrap();
        assert_eq!(request.method, "PUT");
        let ResendBody::Original(sent) = request.body else {
            panic!("a kept body goes as it was");
        };
        assert_eq!(sent.to_vec(), bytes);
    }
}

// --- building the request (FR-021) ---

#[test]
fn the_method_and_address_lose_their_extra_blanks() {
    let mut draft = draft(&json_view());
    draft.method = "  PUT ".into();
    draft.url = "\thttp://h/other  ".into();
    let request = draft.build(7).unwrap();
    assert_eq!(request.method, "PUT");
    assert_eq!(request.url, "http://h/other");
    assert_eq!(request.from, 7);
}

#[test]
fn a_malformed_header_line_says_which_one() {
    let mut draft = draft(&json_view());
    draft.headers = "x-a: 1\nno colon here".into();
    assert_eq!(
        draft.build(7).unwrap_err(),
        "Línea 2 sin «:» (usa «nombre: valor»)"
    );
    draft.headers = "x-a: 1\n\n: value".into();
    assert_eq!(
        draft.build(7).unwrap_err(),
        "Línea 3: falta el nombre de la cabecera"
    );
    assert_eq!(draft.headers, "x-a: 1\n\n: value", "what was typed stays");
}

#[test]
fn secret_headers_are_allowed_in_a_request() {
    let mut draft = draft(&json_view());
    draft.headers = "Authorization: Bearer abc\ncookie: sid=1\nProxy-Authorization: Basic x".into();
    let request = draft.build(7).unwrap();
    assert_eq!(
        request.headers,
        vec![
            pair("Authorization", "Bearer abc"),
            pair("cookie", "sid=1"),
            pair("Proxy-Authorization", "Basic x"),
        ]
    );
}

#[test]
fn headers_keep_their_order_and_repetitions() {
    let mut draft = draft(&json_view());
    draft.headers = "x-m: 1\nx-o: a\nx-m: 2".into();
    let request = draft.build(7).unwrap();
    assert_eq!(
        request.headers,
        vec![pair("x-m", "1"), pair("x-o", "a"), pair("x-m", "2")]
    );
}

#[test]
fn an_untouched_body_goes_as_it_was_and_a_changed_one_as_typed() {
    let bytes = gzip(r#"{"qty":1}"#);
    let compressed = view(
        &[
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
        ],
        &bytes,
    );
    let mut draft = draft(&compressed);
    draft.url.push_str("&more=1");
    let request = draft.build(7).unwrap();
    let ResendBody::Original(sent) = request.body else {
        panic!("untouched, so original");
    };
    assert_eq!(sent.to_vec(), bytes);

    draft.body = r#"{"qty":2}"#.into();
    let request = draft.build(7).unwrap();
    let ResendBody::Edited(text) = request.body else {
        panic!("changed, so edited");
    };
    assert_eq!(text, r#"{"qty":2}"#);
    assert!(
        request
            .headers
            .iter()
            .any(|(n, v)| n == "content-encoding" && v == "gzip"),
        "the draft keeps the line; the core drops it when it sends the text"
    );
}

// --- changes, cancelling, notices ---

#[test]
fn it_knows_when_something_changed() {
    let view = json_view();
    let mut draft = draft(&view);
    for change in [
        |d: &mut RequestDraft| d.method = "PUT".into(),
        |d: &mut RequestDraft| d.url.push('x'),
        |d: &mut RequestDraft| d.headers.push_str("\nx-new: 1"),
        |d: &mut RequestDraft| d.body.push(' '),
    ] {
        let mut changed = self::draft(&view);
        change(&mut changed);
        assert!(changed.is_dirty());
    }
    draft.method = "PUT".into();
    draft.method = "POST".into();
    assert!(!draft.is_dirty(), "putting it back is not a change");
}

#[test]
fn cancelling_asks_first_only_when_there_is_something_to_lose() {
    let view = json_view();
    let mut clean = draft(&view);
    assert!(clean.request_cancel());
    let mut dirty = draft(&view);
    dirty.url.push('x');
    assert!(!dirty.request_cancel());
    assert!(dirty.confirm_cancel);
}

#[test]
fn the_hidden_headers_are_announced_in_spanish() {
    let notice = draft(&view(&[("authorization", "x")], b"")).omitted_notice();
    assert_eq!(
        notice.as_deref(),
        Some("Se omite 1 cabecera con valor oculto por ser secreta: authorization. Si la necesitas, escríbela.")
    );
    let notice = draft(&json_view()).omitted_notice();
    assert_eq!(
        notice.as_deref(),
        Some("Se omiten 2 cabeceras con valor oculto por ser secretas: authorization, cookie. Si las necesitas, escríbelas.")
    );
    assert_eq!(draft(&view(&[], b"")).omitted_notice(), None);
}

// --- the drafts of an entry ---

#[test]
fn both_sides_have_a_draft_of_their_own() {
    let view = json_view();
    let mut drafts = Drafts::default();
    drafts.open_request(&view).unwrap();
    assert_eq!(drafts.exchange, Some(7));
    assert!(drafts.request.is_some() && drafts.response.is_none());
    assert!(!drafts.is_dirty());
    drafts.request.as_mut().unwrap().url.push('x');
    assert!(drafts.is_dirty());

    drafts.sync_with(Some(8));
    assert!(drafts.request.is_none() && drafts.exchange.is_none());
    assert!(!drafts.is_dirty());
}

// --- after the resend (FR-014, SC-010) ---

/// A state with the entry 7 open, and drafts for it.
fn open_entry() -> (AppState, Drafts) {
    let mut state = AppState::new(Mode::Passthrough);
    state.inspect(7);
    let view = json_view();
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(view.exchange.clone())),
    });
    let mut drafts = Drafts::default();
    drafts.open_request(&view).unwrap();
    (state, drafts)
}

#[test]
fn without_changes_in_the_response_the_result_opens_at_once() {
    let (mut state, mut drafts) = open_entry();
    state.dirty = true;
    let commands = finish_resend(&mut state, &mut drafts, 9);
    assert!(
        matches!(commands.as_slice(), [Command::GetExchange(9)]),
        "{commands:?}"
    );
    assert_eq!(state.inspected, Inspected::Loading(9));
    assert!(drafts.request.is_none());
    assert!(!state.dirty);
    assert_eq!(state.pending, None);
}

#[test]
fn with_a_changed_response_draft_it_asks_before_opening_the_result() {
    let (mut state, mut drafts) = open_entry();
    let view = json_view();
    // The response draft needs a response; the helper entry has none, so
    // give it the one of a body.
    let mut with_response = view.exchange.clone();
    with_response.key = Some("a".repeat(64));
    with_response.response = Message::from_response(&[], &Bytes::from_static(b"{}"));
    let with_response = ExchangeView::new(with_response);
    drafts.open_response(&with_response, None).unwrap();
    drafts.response.as_mut().unwrap().status = "500".into();

    let commands = finish_resend(&mut state, &mut drafts, 9);
    assert!(commands.is_empty(), "{commands:?}");
    assert_eq!(state.pending, Some(Navigation::Inspect(9)));
    assert!(
        matches!(state.inspected, Inspected::Ready(_)),
        "still there"
    );
    assert!(drafts.response.is_some(), "the response draft is kept");
    assert!(drafts.request.is_none(), "the request draft is done");
    assert!(state.dirty);

    // Keeping the changes stays where it was.
    state.cancel_pending();
    assert!(matches!(state.inspected, Inspected::Ready(_)));

    // Discarding opens the result.
    state.navigate(Navigation::Inspect(9));
    let commands = state.confirm_pending();
    assert!(matches!(commands.as_slice(), [Command::GetExchange(9)]));
    assert_eq!(state.inspected, Inspected::Loading(9));
}
