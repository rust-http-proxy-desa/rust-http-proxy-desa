//! The top bar: the mode list and the screen tabs, which are not named like a
//! panel of the left column.

mod common;

use common::{position_in, text_of};
use eframe::egui;
use proxy_core::api::Command;
use proxy_core::Mode;
use proxy_gui::state::AppState;
use proxy_gui::views::mode_bar;

const MODES: [&str; 6] = [
    "Grabar",
    "Solo caché",
    "Caché si falla la red",
    "Red y actualizar caché",
    "Selectivo",
    "Pasar",
];

struct Bar {
    ctx: egui::Context,
    state: AppState,
    width: f32,
    commands: Vec<Command>,
    last: egui::FullOutput,
}

impl Bar {
    fn new(mode: Mode, width: f32) -> Self {
        let ctx = egui::Context::default();
        // The window uses the theme of the app, which changes the widths.
        proxy_gui::theme::apply(&ctx);
        let mut bar = Self {
            ctx,
            state: AppState::new(mode),
            width,
            commands: Vec::new(),
            last: egui::FullOutput::default(),
        };
        bar.frame(Vec::new());
        bar.frame(Vec::new());
        bar
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(self.width, 400.0),
            )),
            events,
            ..Default::default()
        };
        let (state, commands) = (&mut self.state, &mut self.commands);
        let mut output = self.ctx.run_ui(input, |ui| {
            commands.extend(mode_bar::show(ui, state));
        });
        // Nothing paints these frames, so the texture changes are dropped.
        output.textures_delta.clear();
        self.last = output;
    }

    /// Whether some text of the last frame is exactly `wanted`.
    fn shows(&self, wanted: &str) -> bool {
        text_of(&self.last).lines().any(|line| line == wanted)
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
        self.frame(Vec::new());
    }

    /// The rectangle of a text painted in the last frame.
    fn rect_of(&self, wanted: &str) -> egui::Rect {
        self.last
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == wanted => {
                    Some(text.galley.rect.translate(text.pos.to_vec2()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{wanted} is not drawn: {}", text_of(&self.last)))
    }
}

#[test]
fn the_main_screen_tab_is_not_called_like_a_panel() {
    let bar = Bar::new(Mode::Passthrough, 1100.0);
    assert!(bar.shows("Caché"));
    assert!(bar.shows("Back-end simulado"));
    assert!(!bar.shows("Principal"));
    assert!(bar.shows("Configuración"));
    assert!(!bar.shows("Tráfico"));
}

#[test]
fn only_the_current_mode_is_shown_until_the_list_is_opened() {
    let mut bar = Bar::new(Mode::Passthrough, 1100.0);
    for mode in MODES {
        assert_eq!(bar.shows(mode), mode == "Pasar", "{mode}");
    }
    bar.click("Pasar");
    for mode in MODES {
        assert!(bar.shows(mode), "{mode}");
    }
}

#[test]
fn picking_a_mode_of_the_list_asks_for_it() {
    let mut bar = Bar::new(Mode::Passthrough, 1100.0);
    bar.click("Pasar");
    bar.click("Red y actualizar caché");
    assert!(
        matches!(bar.commands.as_slice(), [Command::SetMode(Mode::Refresh)]),
        "{:?}",
        bar.commands
    );
}

#[test]
fn the_longest_mode_fits_the_smallest_window() {
    let width = 860.0;
    let bar = Bar::new(Mode::Refresh, width);
    let drawn = [
        "HTTP cache proxy",
        "Red y actualizar caché",
        "Caché",
        "Back-end simulado",
        "Configuración",
    ]
    .map(|name| (name, bar.rect_of(name)));
    for (i, (name, a)) in drawn.iter().enumerate() {
        assert!(a.right() <= width, "{name} is cut: {a:?}");
        for (other, b) in &drawn[i + 1..] {
            assert!(!a.intersects(*b), "{name} over {other}");
        }
    }
}
