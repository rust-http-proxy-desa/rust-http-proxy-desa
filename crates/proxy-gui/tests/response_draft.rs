//! The draft of an edited response: where it starts, what it validates and
//! which bytes it saves.

use std::io::Write;

use bytes::Bytes;
use proxy_core::api::{SaveOutcome, Source};
use proxy_core::inspector::{Exchange, Message, RETAINED_BODY_BYTES};
use proxy_core::store::{ResponseData, StoredResponse};
use proxy_core::Mode;
use proxy_gui::body_text::RICH_BODY_BYTES;
use proxy_gui::exchange_edit::{
    response_blocked, Blocked, BodyEdit, Drafts, Origin, Preserved, ResponseDraft,
};
use proxy_gui::state::{DraftEvent, ExchangeView};

const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

fn gzip(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

fn exchange(headers: &[(&str, &str)], body: &[u8], key: Option<&str>) -> Exchange {
    let headers: Vec<(String, String)> = headers.iter().map(|(n, v)| pair(n, v)).collect();
    Exchange {
        id: 7,
        method: "POST".into(),
        url: "http://h/items?x=1".into(),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: key.map(str::to_string),
        at: "2026-12-21T10:00:00Z".into(),
        status: Some(200),
        request: Message::default(),
        response: Message::from_response(&headers, &Bytes::copy_from_slice(body)),
        request_sha256: "0".repeat(64),
        verify_tls: true,
        via_target: false,
        save: SaveOutcome::NotRecording,
        simulated: None,
        target: None,
    }
}

fn view(headers: &[(&str, &str)], body: &[u8]) -> ExchangeView {
    ExchangeView::new(exchange(headers, body, Some(KEY)))
}

fn json_view() -> ExchangeView {
    view(
        &[("content-type", "application/json")],
        br#"{"a":1,"b":[2]}"#,
    )
}

fn edition_of(
    view: &ExchangeView,
    status: u16,
    headers: &[(&str, &str)],
    body: &[u8],
) -> StoredResponse {
    let headers = headers.iter().map(|(n, v)| pair(n, v)).collect();
    view.exchange
        .to_stored(ResponseData::from_parts(status, headers, body))
        .unwrap()
}

fn draft(view: &ExchangeView) -> ResponseDraft {
    ResponseDraft::from_exchange(view, None).expect("not blocked")
}

fn header<'a>(stored: &'a StoredResponse, name: &str) -> Option<&'a str> {
    stored
        .response
        .headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

// --- where the edition starts (FR-008) ---

#[test]
fn it_starts_from_the_response_of_the_entry() {
    let view = view(
        &[
            ("content-type", "application/json"),
            ("set-cookie", "sid=SECRET"),
            ("x-proxy-cache", "HIT"),
            ("etag", "\"abc\""),
        ],
        br#"{"a":1}"#,
    );
    let draft = draft(&view);
    assert_eq!(draft.origin, Origin::Exchange);
    assert_eq!(draft.status, "200");
    assert_eq!(
        draft.headers,
        "content-type: application/json\netag: \"abc\""
    );
    assert_eq!(draft.body, "{\n  \"a\": 1\n}", "JSON is shown indented");
    assert_eq!(draft.body_edit, BodyEdit::Editable);
    assert_eq!(draft.omitted, vec!["set-cookie", "x-proxy-cache"]);
    assert!(!draft.headers.contains("SECRET"));
    assert_eq!(draft.edition_notice, None);
    assert!(!draft.is_dirty());
}

#[test]
fn it_starts_from_the_current_edition_when_there_is_one() {
    let view = json_view();
    let edition = edition_of(&view, 418, &[("x-edit", "1")], b"teapot");
    let draft = ResponseDraft::from_exchange(&view, Some(&edition)).unwrap();
    assert_eq!(draft.origin, Origin::Edition);
    assert_eq!(draft.status, "418");
    assert_eq!(draft.headers, "x-edit: 1");
    assert_eq!(draft.body, "teapot");
    let notice = draft.edition_notice.as_deref().unwrap();
    assert!(notice.contains("ya tiene una edición guardada"), "{notice}");
    assert!(!draft.is_dirty());
}

#[test]
fn an_edition_with_compressed_bytes_is_edited_like_any_response() {
    let view = json_view();
    let bytes = gzip(r#"{"b":[2,3],"a":{"x":"1,2"}}"#);
    let edition = edition_of(
        &view,
        200,
        &[
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
        ],
        &bytes,
    );
    let mut draft = ResponseDraft::from_exchange(&view, Some(&edition)).unwrap();
    assert_eq!(draft.body_edit, BodyEdit::Editable);
    assert!(draft.body.contains("\"x\": \"1,2\""), "{}", draft.body);

    // Untouched, it is saved as it was: the same bytes and the same encoding.
    draft.status = "201".into();
    let stored = draft.build().unwrap();
    assert_eq!(stored.response.body_bytes().unwrap(), bytes);
    assert_eq!(header(&stored, "content-encoding"), Some("gzip"));
}

#[test]
fn a_late_edition_replaces_a_draft_nobody_touched() {
    let view = json_view();
    let edition = edition_of(&view, 418, &[], b"teapot");

    let mut untouched = draft(&view);
    assert!(untouched.adopt_edition(&view, &edition));
    assert_eq!(untouched.origin, Origin::Edition);
    assert_eq!(untouched.status, "418");
    assert!(untouched.edition_notice.is_some());

    let mut touched = draft(&view);
    touched.status = "503".into();
    assert!(!touched.adopt_edition(&view, &edition));
    assert_eq!(touched.origin, Origin::Exchange);
    assert_eq!(touched.status, "503", "what the user typed stays");
    assert_eq!(touched.edition_notice, None);

    // Once it comes from the edition there is nothing to adopt.
    assert!(!untouched.adopt_edition(&view, &edition));
}

// --- no edition is offered (FR-012) ---

#[test]
fn an_answer_of_the_proxy_has_nothing_to_attach_an_edition_to() {
    let view = ExchangeView::new(exchange(&[], b"", None));
    assert_eq!(response_blocked(&view), Some(Blocked::NoKey));
    assert_eq!(
        ResponseDraft::from_exchange(&view, None).unwrap_err(),
        Blocked::NoKey
    );
    let text = Blocked::NoKey.describe();
    assert_eq!(
        text,
        "Esta respuesta la dio el proxy sin procesar la petición (por ejemplo, no había destino); no hay una petición a la que asociar una edición."
    );
}

#[test]
fn an_incomplete_body_blocks_the_edition_and_says_why() {
    let body = vec![b'x'; RETAINED_BODY_BYTES + 10];
    let cut = view(&[], &body);
    let blocked = response_blocked(&cut).unwrap();
    assert_eq!(
        blocked,
        Blocked::CutAtCapture {
            kept: RETAINED_BODY_BYTES,
            total: RETAINED_BODY_BYTES + 10
        }
    );
    let text = blocked.describe();
    assert!(
        text.starts_with("El cuerpo está incompleto (solo se conservan 8.0 MB de 8.0 MB)"),
        "{text}"
    );
    assert!(
        text.ends_with("editarlo guardaría datos incompletos."),
        "{text}"
    );

    // With an edition in force the draft starts from it, not from the cut body.
    let edition = edition_of(&cut, 200, &[], b"whole");
    assert!(ResponseDraft::from_exchange(&cut, Some(&edition)).is_ok());
    assert!(ResponseDraft::from_exchange(&cut, None).is_err());
}

#[test]
fn a_compression_that_could_not_be_read_blocks_the_edition() {
    let unknown = view(&[("content-encoding", "compress")], b"\x1f\x9d\x90");
    assert_eq!(
        response_blocked(&unknown),
        Some(Blocked::UnsupportedEncoding("compress".into()))
    );
    let broken = view(&[("content-encoding", "gzip")], b"this is not gzip");
    assert_eq!(
        response_blocked(&broken),
        Some(Blocked::DecodeFailed("gzip".into()))
    );
    let mut bomb = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let zeros = vec![0u8; 1024 * 1024];
    for _ in 0..17 {
        bomb.write_all(&zeros).unwrap();
    }
    let big = view(&[("content-encoding", "gzip")], &bomb.finish().unwrap());
    assert_eq!(
        response_blocked(&big),
        Some(Blocked::DecodedTooLarge("gzip".into()))
    );

    for blocked in [
        Blocked::UnsupportedEncoding("compress".into()),
        Blocked::DecodeFailed("gzip".into()),
        Blocked::DecodedTooLarge("gzip".into()),
    ] {
        let text = blocked.describe();
        assert!(
            text.starts_with("El cuerpo viene comprimido con «"),
            "{text}"
        );
        assert!(
            text.ends_with("y no se pudo leer entero; editarlo guardaría datos incompletos."),
            "{text}"
        );
    }
    assert!(Blocked::UnsupportedEncoding("compress".into())
        .describe()
        .contains("«compress»"));
}

#[test]
fn a_complete_response_is_not_blocked() {
    assert_eq!(response_blocked(&json_view()), None);
    let compressed = view(&[("content-encoding", "gzip")], &gzip(r#"{"a":1}"#));
    assert_eq!(response_blocked(&compressed), None);
}

// --- the body that cannot be edited here ---

#[test]
fn a_body_that_is_not_text_is_kept_untouched() {
    let binary = view(&[], &[0xff, 0xfe, 0x00, 0x01]);
    let mut draft = draft(&binary);
    assert_eq!(draft.body_edit, BodyEdit::Preserved(Preserved::Binary));
    draft.status = "206".into();
    draft.headers = "x-new: 1".into();
    let stored = draft.build().unwrap();
    assert_eq!(stored.response.status, 206);
    assert_eq!(header(&stored, "x-new"), Some("1"));
    assert_eq!(
        stored.response.body_bytes().unwrap(),
        vec![0xff, 0xfe, 0x00, 0x01]
    );

    let latin = view(&[], b"caf\xe9");
    let draft = self::draft(&latin);
    assert_eq!(draft.body_edit, BodyEdit::Preserved(Preserved::NotUtf8));
    assert_eq!(
        draft.build().unwrap().response.body_bytes().unwrap(),
        b"caf\xe9"
    );
}

#[test]
fn a_text_above_the_rich_limit_is_shown_but_kept() {
    let len = RICH_BODY_BYTES + 1;
    let big = view(&[], "x".repeat(len).as_bytes());
    let draft = draft(&big);
    assert_eq!(
        draft.body_edit,
        BodyEdit::Preserved(Preserved::TooLarge(len))
    );
    assert_eq!(draft.body.len(), len, "it is shown whole");
    assert_eq!(draft.build().unwrap().response.body.len(), len);

    let at_the_limit = view(&[], "x".repeat(RICH_BODY_BYTES).as_bytes());
    assert_eq!(self::draft(&at_the_limit).body_edit, BodyEdit::Editable);
}

#[test]
fn a_body_kept_as_it_is_says_why_in_spanish() {
    assert_eq!(
        Preserved::Binary.describe(),
        "El cuerpo es binario: se conserva tal cual y no se puede editar aquí."
    );
    assert_eq!(
        Preserved::NotUtf8.describe(),
        "El texto no es UTF-8 válido: se conserva tal cual y no se puede editar aquí."
    );
    assert_eq!(
        Preserved::TooLarge(1024 * 1024).describe(),
        "El cuerpo ocupa 1.0 MB: se muestra completo pero no se edita; se conserva tal cual."
    );
}

// --- validation when saving (FR-009) ---

#[test]
fn what_cannot_be_saved_is_explained_and_nothing_is_lost() {
    let view = json_view();
    for status in ["700", "99", "abc", ""] {
        let mut draft = draft(&view);
        draft.status = status.into();
        assert_eq!(
            draft.build().unwrap_err(),
            "El estado debe ser un número entre 100 y 599",
            "{status:?}"
        );
        assert_eq!(draft.status, status, "what was typed is kept");
    }
    let cases = [
        ("no colon here", "Línea 1 sin «:» (usa «nombre: valor»)"),
        ("ok: 1\n: value", "Línea 2: falta el nombre de la cabecera"),
        (
            "Set-Cookie: sid=1",
            "La cabecera «Set-Cookie» no se puede guardar (contiene secretos de sesión)",
        ),
        (
            "x-a: 1\nauthorization: Bearer x",
            "La cabecera «authorization» no se puede guardar (contiene secretos de sesión)",
        ),
    ];
    for (text, message) in cases {
        let mut draft = draft(&view);
        draft.headers = text.into();
        assert_eq!(draft.build().unwrap_err(), message);
        assert_eq!(draft.headers, text);
    }
}

// --- which bytes are saved (FR-011, FR-013, FR-016) ---

#[test]
fn an_untouched_body_is_saved_byte_for_byte() {
    // Compact JSON is shown indented, but nobody touched it.
    let original = br#"{"b":1,"a":2}"#;
    let view = view(&[("content-type", "application/json")], original);
    let mut draft = draft(&view);
    assert_ne!(draft.body.as_bytes(), original);
    draft.status = "201".into();
    let stored = draft.build().unwrap();
    assert_eq!(stored.response.status, 201);
    assert_eq!(stored.response.body_bytes().unwrap(), original);

    // The same with a compressed body: same bytes, same encoding.
    let bytes = gzip(r#"{"b":[2,3]}"#);
    let compressed = view_of(
        &[
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
        ],
        &bytes,
    );
    let mut draft = self::draft(&compressed);
    draft.headers.push_str("\nx-extra: 1");
    let stored = draft.build().unwrap();
    assert_eq!(stored.response.body_bytes().unwrap(), bytes);
    assert_eq!(header(&stored, "content-encoding"), Some("gzip"));
    assert_eq!(header(&stored, "x-extra"), Some("1"));
}

fn view_of(headers: &[(&str, &str)], body: &[u8]) -> ExchangeView {
    view(headers, body)
}

#[test]
fn a_changed_body_is_saved_as_the_text_of_the_editor_without_compression() {
    let bytes = gzip(r#"{"b":[2,3]}"#);
    let view = view_of(
        &[
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
            ("content-length", &bytes.len().to_string()),
        ],
        &bytes,
    );
    let mut draft = draft(&view);
    assert!(draft.headers.contains("content-encoding: gzip"));
    draft.body = "{\"b\":[9]}".into();
    let stored = draft.build().unwrap();
    assert_eq!(stored.response.body_bytes().unwrap(), b"{\"b\":[9]}");
    assert_eq!(
        header(&stored, "content-encoding"),
        None,
        "the text is not compressed, so it must not say so"
    );
    assert_eq!(header(&stored, "content-length"), None, "the proxy sets it");
    assert_eq!(header(&stored, "content-type"), Some("application/json"));
}

#[test]
fn a_body_that_is_not_valid_json_can_still_be_saved() {
    let mut draft = draft(&json_view());
    draft.body = "{\"a\": 1,".into();
    let stored = draft.build().unwrap();
    assert_eq!(stored.response.body_bytes().unwrap(), b"{\"a\": 1,");
}

#[test]
fn the_edition_belongs_to_the_request_of_the_entry() {
    let view = json_view();
    let stored = draft(&view).build().unwrap();
    assert_eq!(stored.key, KEY);
    assert_eq!(stored.request.method, "POST");
    assert_eq!(stored.request.url, "http://h/items?x=1");
    assert_eq!(stored.recorded_at, None);
    assert_eq!(stored.edited_at, None);
}

// --- changes, notices and the set of drafts ---

#[test]
fn it_knows_when_something_changed() {
    let view = json_view();
    let mut draft = draft(&view);
    assert!(!draft.is_dirty());
    draft.status = "500".into();
    assert!(draft.is_dirty());
    draft.status = "200".into();
    assert!(!draft.is_dirty(), "putting it back is not a change");
    draft.headers.push_str("\nx-new: 1");
    assert!(draft.is_dirty());
    let mut draft = self::draft(&view);
    draft.body.push(' ');
    assert!(draft.is_dirty());
}

#[test]
fn cancelling_asks_first_only_when_there_is_something_to_lose() {
    let view = json_view();
    let mut clean = draft(&view);
    assert!(clean.request_cancel());
    assert!(!clean.confirm_cancel);

    let mut dirty = draft(&view);
    dirty.status = "500".into();
    assert!(!dirty.request_cancel());
    assert!(dirty.confirm_cancel);
}

#[test]
fn the_omitted_headers_are_announced_in_spanish() {
    let one = view(&[("set-cookie", "a=b")], b"x");
    assert_eq!(
        draft(&one).omitted_notice().as_deref(),
        Some("Se omite 1 cabecera que no se puede editar: set-cookie.")
    );
    let two = view(&[("set-cookie", "a=b"), ("x-proxy-cache", "HIT")], b"x");
    assert_eq!(
        draft(&two).omitted_notice().as_deref(),
        Some("Se omiten 2 cabeceras que no se pueden editar: set-cookie, x-proxy-cache.")
    );
    assert_eq!(draft(&json_view()).omitted_notice(), None);
}

#[test]
fn the_drafts_belong_to_the_entry_that_is_open() {
    let view = json_view();
    let mut drafts = Drafts::default();
    assert!(!drafts.is_dirty());
    drafts.open_response(&view, None).unwrap();
    assert_eq!(drafts.exchange, Some(7));
    assert!(!drafts.is_dirty());
    drafts.response.as_mut().unwrap().status = "500".into();
    assert!(drafts.is_dirty());

    drafts.sync_with(Some(7));
    assert!(drafts.response.is_some(), "the same entry keeps its draft");
    drafts.sync_with(Some(8));
    assert!(drafts.response.is_none(), "another entry drops it");
    assert!(!drafts.is_dirty());

    drafts.open_response(&view, None).unwrap();
    drafts.sync_with(None);
    assert!(drafts.response.is_none());
    drafts.open_response(&view, None).unwrap();
    drafts.clear();
    assert!(drafts.response.is_none() && drafts.exchange.is_none());
}

#[test]
fn opening_a_blocked_response_leaves_the_drafts_alone() {
    let blocked = ExchangeView::new(exchange(&[], b"", None));
    let mut drafts = Drafts::default();
    assert_eq!(drafts.open_response(&blocked, None), Err(Blocked::NoKey));
    assert!(drafts.response.is_none());
}

#[test]
fn a_saved_edition_closes_its_draft_and_a_refused_one_keeps_it_open() {
    let view = json_view();
    let mut drafts = Drafts::default();
    drafts.open_response(&view, None).unwrap();
    drafts.response.as_mut().unwrap().status = "500".into();

    // Another key does not concern this draft.
    let other = "b".repeat(64);
    drafts.apply_events(
        vec![DraftEvent::EditSaved { key: other.clone() }],
        Some(KEY),
    );
    assert!(drafts.response.is_some());

    drafts.apply_events(
        vec![DraftEvent::EditRejected {
            key: KEY.into(),
            reason: "disk full".into(),
        }],
        Some(KEY),
    );
    let draft = drafts.response.as_ref().expect("still open");
    assert_eq!(draft.error.as_deref(), Some("Edición rechazada: disk full"));
    assert_eq!(draft.status, "500", "what was typed stays");

    drafts.apply_events(vec![DraftEvent::EditSaved { key: KEY.into() }], Some(KEY));
    assert!(drafts.response.is_none());
}

#[test]
fn an_entry_without_an_answer_has_nothing_to_edit() {
    let mut exchange = exchange(&[], b"", Some(&"a".repeat(64)));
    exchange.status = None;
    let view = ExchangeView::new(exchange);
    assert_eq!(response_blocked(&view), Some(Blocked::NoResponse));
    assert_eq!(
        ResponseDraft::from_exchange(&view, None).err(),
        Some(Blocked::NoResponse)
    );
}

#[test]
fn a_json_that_only_passes_the_limit_when_indented_is_edited_compact() {
    let compact = format!("[{}1]", "1,".repeat(200_000));
    let view = view(&[("content-type", "application/json")], compact.as_bytes());
    let draft = draft(&view);
    assert_eq!(draft.body_edit, BodyEdit::Editable);
    assert_eq!(draft.body, compact);
    assert!(!draft.is_dirty());
}

#[test]
fn the_encoding_of_an_untouched_body_cannot_change() {
    let compressed = view(
        &[("content-type", "text/plain"), ("content-encoding", "gzip")],
        &gzip("hello"),
    );
    let mut edited = draft(&compressed);
    for typed in ["content-type: text/plain", "content-encoding: br"] {
        edited.headers = typed.into();
        let error = edited.build().unwrap_err();
        assert!(
            error.ends_with("déjala como estaba o modifica el cuerpo."),
            "{error}"
        );
        assert_eq!(edited.headers, typed);
    }
    edited.headers = "content-encoding: GZIP".into();
    assert!(edited.build().is_ok());

    edited.body = "bye".into();
    edited.headers = "content-encoding: br".into();
    let stored = edited.build().unwrap();
    assert_eq!(header(&stored, "content-encoding"), None);
}
