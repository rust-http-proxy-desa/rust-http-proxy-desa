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
use proxy_gui::views::settings::{self, SettingsPanels};
use proxy_gui::views::{
    clear_cache, data_dir, exchange, left_column, responses, simulation, status, traffic,
};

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

/// Where the text that is **exactly** `label` was painted: «Instalar» is
/// contained in «Instalar certificado en el sistema», so a button is found by
/// its whole text.
pub fn position_exact(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    positions_where(output, |text| text == label)
        .into_iter()
        .next()
}

/// Where every text that contains `needle` was painted, in paint order.
pub fn positions_of(output: &egui::FullOutput, needle: &str) -> Vec<egui::Pos2> {
    positions_where(output, |text| text.contains(needle))
}

fn positions_where(output: &egui::FullOutput, keep: impl Fn(&str) -> bool) -> Vec<egui::Pos2> {
    fn walk(shape: &egui::epaint::Shape, keep: &dyn Fn(&str) -> bool, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::epaint::Shape::Text(text) if keep(text.galley.text()) => {
                out.push(text.pos + text.galley.size() / 2.0);
            }
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, keep, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &keep, &mut out);
    }
    out
}

/// A list of the left column (traffic or stored responses) drawn without a
/// window, so a test can read what it paints and click on it.
pub struct ListScreen {
    ctx: egui::Context,
    pub state: AppState,
    draw: fn(&mut egui::Ui, &mut AppState) -> Vec<Command>,
    width: f32,
    pub commands: Vec<Command>,
    last: egui::FullOutput,
}

impl ListScreen {
    pub fn traffic(state: AppState) -> Self {
        Self::new(state, traffic::show, 400.0)
    }

    pub fn responses(state: AppState) -> Self {
        Self::new(state, responses::show_list, 400.0)
    }

    /// The whole left column: the panel selector and the visible list.
    pub fn left_column(state: AppState) -> Self {
        Self::new(state, left_column::show, 400.0)
    }

    /// Where the first text that contains `needle` was painted.
    pub fn position_of(&self, needle: &str) -> Option<egui::Pos2> {
        position_in(&self.last, needle)
    }

    /// Like [`Self::position_of`], but only for text that can be seen: what a
    /// scroll area cuts off does not count.
    pub fn visible_position_of(&self, needle: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::epaint::Shape, needle: &str) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(text) if text.galley.text().contains(needle) => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, needle)),
                _ => None,
            }
        }
        self.last.shapes.iter().find_map(|clipped| {
            find(&clipped.shape, needle).filter(|pos| clipped.clip_rect.contains(*pos))
        })
    }

    /// The warning shown while something is simulated.
    pub fn simulation_banner(state: AppState) -> Self {
        Self::new(state, simulation::show, 500.0)
    }

    /// The detail of the open traffic entry.
    pub fn exchange_detail(state: AppState) -> Self {
        fn draw(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
            exchange::show(ui, state, &mut Drafts::default())
        }
        Self::new(state, draw, 700.0)
    }

    /// The window that confirms emptying the cache.
    pub fn clear_dialog(state: AppState) -> Self {
        Self::new(state, clear_cache::show, 400.0)
    }

    /// The settings card of the data folder.
    pub fn data_dir_card(state: AppState) -> Self {
        Self::new(state, data_dir::show, 700.0)
    }

    /// The window that confirms changing the data folder.
    pub fn data_dir_confirm(state: AppState) -> Self {
        Self::new(state, data_dir::show_confirm, 600.0)
    }

    /// The warning shown while the chosen data folder is missing.
    pub fn data_dir_banner(state: AppState) -> Self {
        Self::new(state, data_dir::show_banner, 900.0)
    }

    /// Clicks at a point of the screen.
    pub fn click_at(&mut self, pos: egui::Pos2) {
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
    }

    /// Clicks the text that is exactly `label`; returns whether it was there.
    pub fn click_exact(&mut self, label: &str) -> bool {
        let pos = position_exact(&self.last, label);
        if let Some(pos) = pos {
            self.click_at(pos);
        }
        pos.is_some()
    }

    /// The status bar, as wide as the window it lives in.
    pub fn status_bar(state: AppState) -> Self {
        Self::new(state, status::show_bar, 1100.0)
    }

    fn new(
        state: AppState,
        draw: fn(&mut egui::Ui, &mut AppState) -> Vec<Command>,
        width: f32,
    ) -> Self {
        let mut screen = Self {
            ctx: egui::Context::default(),
            state,
            draw,
            width,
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
                egui::vec2(self.width, 600.0),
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

/// The settings page in a window of a given width.
pub struct SettingsScreen {
    ctx: egui::Context,
    pub state: AppState,
    pub panels: SettingsPanels,
    width: f32,
    height: f32,
    pub commands: Vec<Command>,
    /// Every text the page asked the system to copy, in order.
    pub copied: Vec<String>,
    last: egui::FullOutput,
}

impl SettingsScreen {
    pub fn new(state: AppState, width: f32) -> Self {
        Self::with_height(state, width, 900.0)
    }

    /// A taller window: the page scrolls, and what is below the visible part
    /// is not painted, so a test that reads the end of a long card needs room.
    pub fn with_height(state: AppState, width: f32, height: f32) -> Self {
        let mut screen = Self {
            ctx: egui::Context::default(),
            state,
            panels: SettingsPanels::default(),
            width,
            height,
            commands: Vec::new(),
            copied: Vec::new(),
            last: egui::FullOutput::default(),
        };
        screen.frames(3);
        screen
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(self.width, self.height),
            )),
            events,
            ..Default::default()
        };
        let (state, panels, commands) = (&mut self.state, &mut self.panels, &mut self.commands);
        let mut output = self.ctx.run_ui(input, |ui| {
            commands.extend(settings::show(ui, panels, state))
        });
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        output.textures_delta.clear();
        self.last = output;
    }

    pub fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    pub fn text(&self) -> String {
        text_of(&self.last)
    }

    /// Where (the middle of) the text that contains `needle` was painted.
    pub fn at(&self, needle: &str) -> egui::Pos2 {
        position_in(&self.last, needle)
            .unwrap_or_else(|| panic!("no {needle:?} in:\n{}", self.text()))
    }

    /// How far down the cards reach (the page is as tall as this).
    pub fn bottom_edge(&self) -> f32 {
        self.last
            .shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect().max.y)
            .fold(0.0, f32::max)
    }

    /// How far to the right anything was painted.
    pub fn right_edge(&self) -> f32 {
        self.last
            .shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect().max.x)
            .fold(0.0, f32::max)
    }

    pub fn click(&mut self, needle: &str) -> bool {
        let Some(pos) = position_in(&self.last, needle) else {
            return false;
        };
        self.click_at(pos);
        true
    }

    /// Clicks the text that is exactly `label` (not one that only contains it).
    pub fn click_exact(&mut self, label: &str) -> bool {
        let Some(pos) = position_exact(&self.last, label) else {
            return false;
        };
        self.click_at(pos);
        true
    }

    /// Clicks the `n`-th (from 0, in paint order) text that contains `needle`.
    pub fn click_nth(&mut self, needle: &str, n: usize) -> bool {
        let Some(pos) = positions_of(&self.last, needle).get(n).copied() else {
            return false;
        };
        self.click_at(pos);
        true
    }

    /// How many painted texts contain `needle`.
    pub fn count(&self, needle: &str) -> usize {
        self.text().matches(needle).count()
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    /// Presses and releases Escape, and lets the page settle.
    pub fn press_escape(&mut self) {
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![key(true)]);
        self.frame(vec![key(false)]);
        self.frames(3);
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.frames(3);
    }
}
