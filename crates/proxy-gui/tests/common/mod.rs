//! Helpers shared by the tests that draw the inspector without a window.
// Each test file uses a different part of these helpers.
#![allow(dead_code)]

use bytes::Bytes;
use eframe::egui;
use proxy_core::api::{Command, Event, SaveOutcome, Source};
use proxy_core::inspector::{Exchange, Message};
use proxy_core::Mode;
use proxy_gui::exchange_edit::Drafts;
use proxy_gui::state::AppState;
use proxy_gui::views::{exchange, responses, traffic};

pub const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// An exchange whose response has these headers and body; its request is empty.
pub fn exchange_of(key: Option<&str>, headers: &[(&str, &str)], body: &[u8]) -> Exchange {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    Exchange {
        id: 7,
        method: "GET".into(),
        url: "http://h/items".into(),
        mode: Mode::Passthrough,
        source: Source::Network,
        key: key.map(str::to_string),
        at: "2026-12-21T10:00:00Z".into(),
        status: 200,
        request: Message::default(),
        response: Message::from_response(&headers, &Bytes::copy_from_slice(body)),
        request_sha256: "0".repeat(64),
        verify_tls: true,
        via_target: false,
        save: SaveOutcome::NotRecording,
    }
}

/// A window-less screen with the inspector in it.
/// Every text painted in one frame, one per line.
pub fn text_of(output: &egui::FullOutput) -> String {
    fn walk(shape: &egui::epaint::Shape, out: &mut String) {
        match shape {
            egui::epaint::Shape::Text(text) => {
                out.push_str(text.galley.text());
                out.push('\n');
            }
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

/// Where the first text that contains `needle` was painted in a frame.
pub fn position_in(output: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    fn find(shape: &egui::epaint::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::epaint::Shape::Text(text) if text.galley.text().contains(needle) => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, needle)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|clipped| find(&clipped.shape, needle))
}

/// A list of the left column (traffic or stored responses) drawn without a
/// window, so a test can read what it paints and click on it.
pub struct ListScreen {
    ctx: egui::Context,
    pub state: AppState,
    draw: fn(&mut egui::Ui, &mut AppState) -> Vec<Command>,
    pub commands: Vec<Command>,
    last: egui::FullOutput,
}

impl ListScreen {
    pub fn traffic(state: AppState) -> Self {
        Self::new(state, traffic::show)
    }

    pub fn responses(state: AppState) -> Self {
        Self::new(state, responses::show_list)
    }

    fn new(state: AppState, draw: fn(&mut egui::Ui, &mut AppState) -> Vec<Command>) -> Self {
        let mut screen = Self {
            ctx: egui::Context::default(),
            state,
            draw,
            commands: Vec::new(),
            last: egui::FullOutput::default(),
        };
        // The first frame lays the list out.
        screen.frames(2);
        screen
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let (state, draw, commands) = (&mut self.state, self.draw, &mut self.commands);
        let mut output = self
            .ctx
            .run_ui(input, |ui| commands.extend(draw(ui, state)));
        // Nothing paints these frames, so the texture changes are dropped.
        output.textures_delta.clear();
        self.last = output;
    }

    /// Runs `count` frames with no input (a fold takes a few to finish).
    pub fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    /// Every text of the last frame, one per line.
    pub fn text(&self) -> String {
        text_of(&self.last)
    }

    /// Clicks on the text that contains `needle`; returns whether it was there.
    pub fn click(&mut self, needle: &str) -> bool {
        let Some(pos) = position_in(&self.last, needle) else {
            return false;
        };
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.frames(10);
        true
    }
}

/// Draws the traffic list of `state` (twice, so it is laid out) and returns
/// every text of the last frame.
pub fn traffic_text(state: &mut AppState) -> String {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 600.0),
        )),
        ..Default::default()
    };
    let mut last = egui::FullOutput::default();
    for _ in 0..2 {
        let mut output = ctx.run_ui(input.clone(), |ui| {
            traffic::show(ui, state);
        });
        // Nothing paints these frames, so the texture changes are dropped.
        output.textures_delta.clear();
        last = output;
    }
    text_of(&last)
}

pub struct Screen {
    pub ctx: egui::Context,
    pub state: AppState,
    pub drafts: Drafts,
    pub commands: Vec<Command>,
    pub last: egui::FullOutput,
}

impl Screen {
    pub fn new(exchange: Exchange) -> Self {
        let mut state = AppState::new(Mode::Passthrough);
        state.inspect(exchange.id);
        state.apply(Event::ExchangeDetail {
            id: exchange.id,
            exchange: Some(Box::new(exchange)),
        });
        let mut screen = Self {
            ctx: egui::Context::default(),
            state,
            drafts: Drafts::default(),
            commands: Vec::new(),
            last: egui::FullOutput::default(),
        };
        screen.frame(Vec::new());
        screen.frame(Vec::new());
        screen
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 1200.0),
            )),
            events,
            ..Default::default()
        };
        let (state, drafts, commands) = (&mut self.state, &mut self.drafts, &mut self.commands);
        let mut output = self.ctx.run_ui(input, |ui| {
            commands.extend(exchange::show(ui, state, drafts));
        });
        output.textures_delta.clear();
        self.last = output;
    }

    /// Every text of the last frame.
    pub fn text(&self) -> String {
        text_of(&self.last)
    }

    /// Where the text that contains `needle` was painted.
    pub fn position_of(&self, needle: &str) -> Option<egui::Pos2> {
        position_in(&self.last, needle)
    }

    /// Clicks on the text that contains `needle`; returns whether it was there.
    pub fn click(&mut self, needle: &str) -> bool {
        let Some(pos) = self.position_of(needle) else {
            return false;
        };
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.frame(Vec::new());
        true
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    /// Opens the form of the side whose button says `button`.
    pub fn open_form_with(&mut self, button: &str) {
        assert!(self.click(button), "no button {button:?}:\n{}", self.text());
        self.take_commands();
        self.frame(Vec::new());
    }
}
