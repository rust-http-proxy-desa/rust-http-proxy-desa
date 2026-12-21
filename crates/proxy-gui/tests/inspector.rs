//! The inspector in the interface: clicking a traffic entry opens its request
//! and response (state transitions, texts and the click itself).

use bytes::Bytes;
use eframe::egui;
use proxy_core::api::{Command, Event, ResponseSummary, Source, TrafficEntry};
use proxy_core::inspector::{BodyNote, Exchange, Message, REDACTED};
use proxy_core::Mode;
use proxy_gui::exchange_edit::Drafts;
use proxy_gui::state::{AppState, Inspected};
use proxy_gui::views::{exchange, traffic};

fn entry(id: u64) -> TrafficEntry {
    TrafficEntry {
        id,
        method: "GET".into(),
        url: format!("http://h/{id}"),
        status: Some(200),
        source: Source::Network,
        mode: Mode::Passthrough,
        key: None,
        url_warning: false,
        at: "2026-12-21T10:00:00Z".into(),
    }
}

fn exchange_of(id: u64, body: &str) -> Exchange {
    Exchange {
        id,
        method: "GET".into(),
        url: format!("http://h/{id}"),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: None,
        at: "2026-12-21T10:00:00Z".into(),
        status: 200,
        request: Message::default(),
        response: Message::from_response(
            &[("content-type".to_string(), "application/json".to_string())],
            &Bytes::from(body.to_string()),
        ),
        request_sha256: String::new(),
        verify_tls: true,
        via_target: false,
    }
}

fn summary(key: &str) -> ResponseSummary {
    ResponseSummary {
        key: key.into(),
        method: "GET".into(),
        url: format!("http://h/{key}"),
        status: 200,
        has_override: false,
        url_warning: false,
        recorded_at: None,
    }
}

#[test]
fn opening_an_entry_asks_the_core_and_replaces_the_selected_response() {
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::ResponsesListed(vec![summary("a")]));
    state.select("a");

    let command = state.inspect(7);
    assert!(matches!(command, Command::GetExchange(7)));
    assert_eq!(state.inspected, Inspected::Loading(7));
    assert_eq!(state.inspected_id(), Some(7));
    assert_eq!(state.selected, None, "the stored response is deselected");
    assert!(state.detail.is_none());
}

#[test]
fn selecting_a_stored_response_closes_the_inspector() {
    let mut state = AppState::new(Mode::Passthrough);
    state.inspect(7);
    state.select("a");
    assert_eq!(state.inspected, Inspected::Nothing);
    assert_eq!(state.inspected_id(), None);
    assert_eq!(state.selected.as_deref(), Some("a"));
}

#[test]
fn the_answer_turns_the_bodies_into_text_once() {
    let mut state = AppState::new(Mode::Passthrough);
    state.inspect(7);
    let follow_up = state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(exchange_of(7, r#"{"a":[1]}"#))),
    });
    assert!(follow_up.is_empty());
    let Inspected::Ready(view) = &state.inspected else {
        panic!("expected a loaded exchange, got {:?}", state.inspected);
    };
    assert_eq!(view.exchange.id, 7);
    assert_eq!(
        view.response_body.text.as_deref(),
        Some("{\n  \"a\": [\n    1\n  ]\n}")
    );
    assert_eq!(state.inspected_id(), Some(7));
}

#[test]
fn an_answer_for_an_entry_the_user_left_is_ignored() {
    let mut state = AppState::new(Mode::Passthrough);
    state.inspect(7);
    state.inspect(8);
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(exchange_of(7, "late"))),
    });
    assert_eq!(state.inspected, Inspected::Loading(8));

    state.select("a");
    state.apply(Event::ExchangeDetail {
        id: 8,
        exchange: Some(Box::new(exchange_of(8, "later"))),
    });
    assert_eq!(state.inspected, Inspected::Nothing);
}

#[test]
fn an_exchange_the_core_forgot_is_shown_as_gone() {
    let mut state = AppState::new(Mode::Passthrough);
    state.inspect(7);
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: None,
    });
    assert_eq!(state.inspected, Inspected::Gone(7));
    assert_eq!(state.inspected_id(), Some(7));
}

#[test]
fn refreshing_the_stored_responses_keeps_the_inspector_open() {
    let mut state = AppState::new(Mode::Record);
    state.inspect(7);
    state.apply(Event::ResponsesListed(vec![summary("a")]));
    assert_eq!(state.inspected, Inspected::Loading(7));
}

#[test]
fn hidden_header_values_are_labelled_and_the_rest_is_untouched() {
    let text = exchange::headers_text(&[
        ("authorization".to_string(), REDACTED.to_string()),
        ("accept".to_string(), "application/json".to_string()),
    ]);
    assert_eq!(text, "authorization: «oculto»\naccept: application/json");
    assert_eq!(exchange::headers_text(&[]), "");
}

#[test]
fn sizes_are_short_and_readable() {
    assert_eq!(exchange::size_text(0), "0 B");
    assert_eq!(exchange::size_text(1023), "1023 B");
    assert_eq!(exchange::size_text(1536), "1.5 KB");
    assert_eq!(exchange::size_text(3 * 1024 * 1024), "3.0 MB");
}

#[test]
fn every_note_about_a_body_has_a_spanish_text() {
    let notes = [
        BodyNote::Decompressed("gzip".into()),
        BodyNote::UnsupportedEncoding("zstd".into()),
        BodyNote::DecodeFailed("br".into()),
        BodyNote::DecodedTooLarge,
        BodyNote::Binary,
        BodyNote::NotUtf8,
        BodyNote::CutAtCapture {
            kept: 1024,
            total: 2048,
        },
    ];
    for note in &notes {
        assert!(
            !exchange::describe_note(note).is_empty(),
            "{note:?} has no text"
        );
    }
    let text = exchange::describe_note(&BodyNote::UnsupportedEncoding("zstd".into()));
    assert!(text.contains("zstd"), "{text}");
    let text = exchange::describe_note(&BodyNote::CutAtCapture {
        kept: 1024,
        total: 2048,
    });
    assert!(text.contains("1.0 KB") && text.contains("2.0 KB"), "{text}");
}

/// Runs one frame of the traffic list and returns the commands it triggered.
fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<Command> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 600.0),
        )),
        events,
        ..Default::default()
    };
    let mut commands = Vec::new();
    let mut output = ctx.run_ui(input, |ui| commands.extend(traffic::show(ui, state)));
    // Nothing paints these frames, so the texture changes are dropped on purpose.
    output.textures_delta.clear();
    commands
}

/// A full click at `pos`: the pointer arrives, goes down and comes up.
fn click(ctx: &egui::Context, state: &mut AppState, pos: egui::Pos2) -> Vec<Command> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut commands = frame(ctx, state, vec![egui::Event::PointerMoved(pos)]);
    commands.extend(frame(ctx, state, vec![button(true)]));
    commands.extend(frame(ctx, state, vec![button(false)]));
    commands
}

#[test]
fn clicking_a_traffic_entry_opens_it_in_the_inspector() {
    let ctx = egui::Context::default();
    let mut state = AppState::new(Mode::Passthrough);
    state.apply(Event::Traffic(entry(7)));
    // Two frames so the list is laid out before the pointer arrives.
    frame(&ctx, &mut state, Vec::new());
    frame(&ctx, &mut state, Vec::new());

    // The entry sits below the filter box; walk down the column until it answers.
    let mut found = Vec::new();
    for y in (0..300).step_by(4) {
        found = click(&ctx, &mut state, egui::pos2(120.0, y as f32));
        if !found.is_empty() {
            break;
        }
    }
    assert!(
        matches!(found.as_slice(), [Command::GetExchange(7)]),
        "clicking the entry must ask for its exchange, got {found:?}"
    );
    assert_eq!(state.inspected, Inspected::Loading(7));
}

#[test]
fn an_empty_list_triggers_nothing() {
    let ctx = egui::Context::default();
    let mut state = AppState::new(Mode::Passthrough);
    frame(&ctx, &mut state, Vec::new());
    frame(&ctx, &mut state, Vec::new());
    for y in (0..300).step_by(8) {
        assert!(click(&ctx, &mut state, egui::pos2(120.0, y as f32)).is_empty());
    }
    assert_eq!(state.inspected, Inspected::Nothing);
}

/// Draws the detail panel once in the given state.
fn draw_detail(state: &mut AppState) -> Vec<Command> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 800.0),
        )),
        ..Default::default()
    };
    let mut commands = Vec::new();
    let mut drafts = Drafts::default();
    for _ in 0..2 {
        let mut output = ctx.run_ui(input.clone(), |ui| {
            commands.extend(exchange::show(ui, state, &mut drafts));
        });
        output.textures_delta.clear();
    }
    commands
}

#[test]
fn the_detail_panel_draws_in_every_state_without_triggering_anything() {
    let mut state = AppState::new(Mode::Passthrough);
    assert!(draw_detail(&mut state).is_empty(), "nothing selected");

    state.inspect(7);
    assert!(draw_detail(&mut state).is_empty(), "loading");

    let mut full = exchange_of(7, r#"{"a":1}"#);
    full.request = Message::from_response(
        &[("authorization".to_string(), "Bearer x".to_string())],
        &Bytes::from_static(b"{\"q\":1}"),
    );
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(full)),
    });
    assert!(draw_detail(&mut state).is_empty(), "loaded");

    state.inspect(8);
    state.apply(Event::ExchangeDetail {
        id: 8,
        exchange: None,
    });
    assert!(draw_detail(&mut state).is_empty(), "gone");
}

#[test]
fn long_bodies_are_drawn_whole_without_a_box_of_their_own() {
    let lines: String = (0..5000).map(|n| format!("line {n}\n")).collect();
    let huge: String = (0..400_000).map(|n| format!("line {n}\n")).collect();
    for (id, body) in [(11, lines), (12, huge)] {
        let mut state = AppState::new(Mode::Passthrough);
        state.inspect(id);
        let mut exchange = exchange_of(id, "");
        exchange.response = Message::from_response(&[], &Bytes::from(body));
        state.apply(Event::ExchangeDetail {
            id,
            exchange: Some(Box::new(exchange)),
        });
        assert!(draw_detail(&mut state).is_empty());
    }
}
