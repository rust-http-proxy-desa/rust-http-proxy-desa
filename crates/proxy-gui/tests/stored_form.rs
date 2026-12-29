//! The detail of a stored response, drawn without a window.

mod common;

use std::io::Write;

use common::{position_in, text_of, KEY};
use eframe::egui;
use proxy_core::api::Command;
use proxy_core::store::{RequestInfo, ResponseData, StoredResponse};
use proxy_core::Mode;
use proxy_gui::editor::EditorState;
use proxy_gui::state::{AppState, Detail};
use proxy_gui::views::responses;

struct StoredScreen {
    ctx: egui::Context,
    state: AppState,
    editor: EditorState,
    commands: Vec<Command>,
    last: egui::FullOutput,
}

impl StoredScreen {
    fn new(headers: &[(&str, &str)], body: &[u8]) -> Self {
        let headers = headers
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect();
        let recorded = StoredResponse {
            schema_version: 1,
            key: KEY.into(),
            request: RequestInfo {
                method: "GET".into(),
                url: "http://h/x".into(),
                body_sha256: "0".repeat(64),
            },
            response: ResponseData::from_parts(200, headers, body),
            recorded_at: Some("t1".into()),
            edited_at: None,
            url_warning: false,
            refresh_failure: None,
        };
        let mut state = AppState::new(Mode::Passthrough);
        state.selected = Some(KEY.into());
        state.detail = Some(Detail {
            key: KEY.into(),
            recorded: Some(recorded),
            edited: None,
        });
        let mut screen = Self {
            ctx: egui::Context::default(),
            state,
            editor: EditorState::default(),
            commands: Vec::new(),
            last: egui::FullOutput::default(),
        };
        screen.editor.sync(screen.state.detail.as_ref());
        screen.frame(Vec::new());
        screen.frame(Vec::new());
        screen
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let (state, editor, commands) = (&mut self.state, &mut self.editor, &mut self.commands);
        let mut output = self.ctx.run_ui(input, |ui| {
            commands.extend(responses::show_detail(ui, state, editor))
        });
        output.textures_delta.clear();
        self.last = output;
    }

    fn text(&self) -> String {
        text_of(&self.last)
    }

    fn click(&mut self, needle: &str) {
        let pos = position_in(&self.last, needle).unwrap_or_else(|| panic!("no {needle:?}"));
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
    }
}

fn gzip(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn a_compressed_json_is_shown_with_its_tools_and_can_be_saved() {
    let mut screen = StoredScreen::new(
        &[
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
        ],
        &gzip(r#"{"name":"Foo"}"#),
    );
    let text = screen.text();
    for expected in ["\"name\": \"Foo\"", "Dar formato", "Compactar"] {
        assert!(text.contains(expected), "{expected:?} missing in:\n{text}");
    }
    assert!(!text.contains("El cuerpo es binario"), "{text}");

    screen.editor.body = r#"{"name":"Bar"}"#.into();
    screen.frame(Vec::new());
    screen.click("Guardar edición");
    let [Command::SaveOverride { response, .. }] = screen.commands.as_slice() else {
        panic!("{:?}", screen.commands);
    };
    assert_eq!(response.response.body, r#"{"name":"Bar"}"#);
}

fn gzip_bytes(body: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn each_reason_is_on_screen_and_names_the_compression() {
    let cases: [(&str, Vec<u8>, &str); 3] = [
        (
            "compress",
            vec![0x1f, 0x9d],
            "comprimido con «compress», que no se sabe leer",
        ),
        (
            "gzip",
            b"not gzip".to_vec(),
            "comprimido con «gzip», pero no se pudo leer entero",
        ),
        ("gzip", gzip_bytes(&[0xff, 0x00]), "El cuerpo es binario"),
    ];
    for (encoding, body, expected) in cases {
        let screen = StoredScreen::new(&[("content-encoding", encoding)], &body);
        let text = screen.text();
        assert!(text.contains(expected), "{expected:?} missing in:\n{text}");
        assert!(!text.contains("Dar formato"), "{text}");
        assert!(!text.contains("not gzip"), "no partial text:\n{text}");
    }
}

#[test]
fn a_text_that_cannot_be_edited_is_still_shown() {
    let screen = StoredScreen::new(&[], b"caf\xe9 solo");
    let text = screen.text();
    assert!(text.contains("no es UTF-8"), "{text}");
    assert!(text.contains("caf\u{fffd} solo"), "{text}");

    let long = "palabra ".repeat(80 * 1024);
    let screen = StoredScreen::new(&[("content-encoding", "gzip")], &gzip(&long));
    let text = screen.text();
    assert!(
        text.contains("se muestra completo pero no se edita"),
        "{text}"
    );
    assert!(text.contains("palabra palabra"), "{text}");
}

#[test]
fn a_stale_copy_says_when_the_last_attempt_failed() {
    let mark = |at: &str| {
        Some(proxy_core::store::RefreshFailure {
            status: 500,
            at: at.into(),
        })
    };
    let mut screen = StoredScreen::new(&[("content-type", "text/plain")], b"ok");
    assert!(!screen.text().contains("desfasada"));
    let detail = screen.state.detail.as_mut().unwrap();
    detail.recorded.as_mut().unwrap().refresh_failure = mark("2026-12-29T10:15:42.5Z");
    screen.frame(Vec::new());
    let expected = "⚠ Puede estar desfasada: el último intento de actualizarla recibió un \
                    error 500 (2026-12-29 10:15 UTC).";
    assert!(screen.text().contains(expected), "{}", screen.text());

    // Also with an edit open: the mark belongs to the recording.
    let detail = screen.state.detail.as_mut().unwrap();
    let mut edit = detail.recorded.clone().unwrap();
    edit.refresh_failure = None;
    detail.edited = Some(edit);
    screen.frame(Vec::new());
    assert!(screen.text().contains(expected), "{}", screen.text());

    // A date in another shape is shown as it is.
    let detail = screen.state.detail.as_mut().unwrap();
    detail.recorded.as_mut().unwrap().refresh_failure = mark("ayer ñandú");
    screen.frame(Vec::new());
    assert!(screen.text().contains("(ayer ñandú)"), "{}", screen.text());
}
