//! Format, compact and the validity notice of the JSON tools (FR-004, FR-005).

use bytes::Bytes;
use eframe::egui;
use proxy_core::api::{SaveOutcome, Source};
use proxy_core::inspector::{Exchange, Message};
use proxy_core::jsontext::{self, tokens, TokenKind};
use proxy_core::Mode;
use proxy_gui::body_text::BodyKind;
use proxy_gui::exchange_edit::{RequestDraft, ResponseDraft};
use proxy_gui::json_style::{
    describe_status, json_status, reformat, tools_enabled, Format, JsonAnalysis, JsonStatus,
};
use proxy_gui::state::ExchangeView;

const MESSY: &str = "{\"b\":  [2,\n3],\n\n \"a\":{\"x\":\"1,2\" ,\"y\":1.50e2},\"e\":{},\"l\":[ ]}";

#[test]
fn a_text_is_valid_or_says_where_it_stops_being() {
    assert_eq!(json_status(MESSY), JsonStatus::Valid);
    assert_eq!(json_status("[1, 2]"), JsonStatus::Valid);

    // The comma that was removed leaves two numbers together on line 3.
    let broken = "{\n  \"a\": 1\n  \"b\": 2\n}";
    let JsonStatus::Invalid {
        line,
        column,
        message,
    } = json_status(broken)
    else {
        panic!("it is not valid");
    };
    assert_eq!(line, 3, "positions start at 1");
    assert!(column >= 3, "{column}");
    assert!(!message.is_empty());

    assert!(matches!(
        json_status(""),
        JsonStatus::Invalid {
            line: 1,
            column: 1,
            ..
        }
    ));
    assert!(matches!(json_status("hola"), JsonStatus::Invalid { .. }));
}

#[test]
fn the_notice_is_in_spanish_with_the_position() {
    assert_eq!(describe_status(&JsonStatus::Valid), "JSON válido");
    assert_eq!(
        describe_status(&JsonStatus::Invalid {
            line: 3,
            column: 7,
            message: "expected `,` or `}`".into()
        }),
        "JSON no válido: línea 3, columna 7 — expected `,` or `}`"
    );
}

fn keys(text: &str) -> Vec<String> {
    tokens(text)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Key)
        .map(|t| text[t.start..t.end].to_string())
        .collect()
}

#[test]
fn formatting_and_compacting_change_the_layout_and_nothing_else() {
    let pretty = reformat(MESSY, Format::Pretty).expect("valid");
    assert_eq!(Some(pretty.clone()), jsontext::pretty(MESSY));
    assert!(pretty.lines().count() > 5);

    let compact = reformat(MESSY, Format::Compact).expect("valid");
    assert!(!compact.contains('\n'));
    assert!(!compact.contains(": "), "no blanks left: {compact}");

    let original: serde_json::Value = serde_json::from_str(MESSY).unwrap();
    for result in [&pretty, &compact] {
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(result).unwrap(),
            original
        );
        assert_eq!(keys(result), keys(MESSY), "the order of the keys is kept");
        assert!(result.contains("1.50e2"), "numbers are copied as they were");
    }
    // Each one can go back to the other.
    assert_eq!(reformat(&compact, Format::Pretty), Some(pretty.clone()));
    assert_eq!(reformat(&pretty, Format::Compact), Some(compact));
}

#[test]
fn a_text_that_is_not_json_is_not_touched() {
    for text in ["{\"a\":1,}", "hola", "", "{\"a\": "] {
        assert_eq!(reformat(text, Format::Pretty), None, "{text:?}");
        assert_eq!(reformat(text, Format::Compact), None, "{text:?}");
    }
}

#[test]
fn the_tools_are_offered_only_for_a_valid_json() {
    let invalid = json_status("{");
    assert!(tools_enabled(BodyKind::Json, &JsonStatus::Valid));
    assert!(!tools_enabled(BodyKind::Json, &invalid));
    assert!(!tools_enabled(BodyKind::Plain, &JsonStatus::Valid));
    assert!(!tools_enabled(BodyKind::Plain, &invalid));
}

// --- they never stop saving or sending ---

fn exchange(response_body: &[u8], request_body: &[u8]) -> ExchangeView {
    let headers = vec![("content-type".to_string(), "application/json".to_string())];
    ExchangeView::new(Exchange {
        id: 7,
        method: "POST".into(),
        url: "http://h/items".into(),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: Some("a".repeat(64)),
        at: "2026-12-21T10:00:00Z".into(),
        status: Some(200),
        request: Message::from_response(&headers, &Bytes::copy_from_slice(request_body)),
        response: Message::from_response(&headers, &Bytes::copy_from_slice(response_body)),
        request_sha256: "0".repeat(64),
        verify_tls: true,
        via_target: false,
        save: SaveOutcome::NotRecording,
        simulated: None,
        target: None,
    })
}

#[test]
fn a_broken_json_can_still_be_saved_and_sent() {
    let view = exchange(br#"{"a":1,"b":2}"#, br#"{"qty":1}"#);
    let broken = "{\n  \"a\": 1\n  \"b\": 2\n}";

    let mut response = ResponseDraft::from_exchange(&view, None).unwrap();
    response.body = broken.into();
    assert!(matches!(
        json_status(&response.body),
        JsonStatus::Invalid { .. }
    ));
    let stored = response.build().expect("saving is not prevented");
    assert_eq!(stored.response.body_bytes().unwrap(), broken.as_bytes());

    let mut request = RequestDraft::from_exchange(&view).unwrap();
    request.body = broken.into();
    let resend = request.build(7).expect("sending is not prevented");
    assert!(matches!(
        resend.body,
        proxy_core::resend::ResendBody::Edited(ref text) if text == broken
    ));
}

// --- the analysis is made once per change of the text ---

fn in_frame<R>(ctx: &egui::Context, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut body = Some(body);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        ..Default::default()
    };
    let mut result = None;
    let mut output = ctx.run_ui(input, |ui| {
        result = Some((body.take().expect("one frame"))(ui));
    });
    output.textures_delta.clear();
    result.unwrap()
}

#[test]
fn the_analysis_is_not_repeated_while_the_text_does_not_change() {
    let ctx = egui::Context::default();
    let first = in_frame(&ctx, |ui| JsonAnalysis::get(ui, "body", MESSY));
    assert_eq!(first.status, JsonStatus::Valid);
    assert_eq!(first.computations, 1);

    // The same text, in the same frame and in the next one.
    let (again, other_body) = in_frame(&ctx, |ui| {
        (
            JsonAnalysis::get(ui, "body", MESSY),
            JsonAnalysis::get(ui, "other", "{"),
        )
    });
    assert_eq!(again.computations, 1, "it came from the cache");
    assert_eq!(other_body.computations, 1, "each body has its own");
    assert!(matches!(other_body.status, JsonStatus::Invalid { .. }));

    // Typing changes the text: one more analysis.
    let typed = in_frame(&ctx, |ui| JsonAnalysis::get(ui, "body", "{\"a\": 1,}"));
    assert_eq!(typed.computations, 2);
    assert!(matches!(typed.status, JsonStatus::Invalid { .. }));
    let stays = in_frame(&ctx, |ui| JsonAnalysis::get(ui, "body", "{\"a\": 1,}"));
    assert_eq!(stays.computations, 2);
}
