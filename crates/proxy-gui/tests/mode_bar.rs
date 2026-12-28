//! The top bar: the screen tabs are not named like a panel of the left column.

mod common;

use common::text_of;
use eframe::egui;
use proxy_core::Mode;
use proxy_gui::state::AppState;
use proxy_gui::views::mode_bar;

fn bar_text() -> String {
    let ctx = egui::Context::default();
    let mut state = AppState::new(Mode::Passthrough);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1100.0, 80.0),
        )),
        ..Default::default()
    };
    let mut text = String::new();
    for _ in 0..2 {
        let mut output = ctx.run_ui(input.clone(), |ui| {
            mode_bar::show(ui, &mut state);
        });
        // Nothing paints these frames, so the texture changes are dropped.
        output.textures_delta.clear();
        text = text_of(&output);
    }
    text
}

#[test]
fn the_main_screen_tab_is_not_called_like_a_panel() {
    let text = bar_text();
    let has = |wanted: &str| text.lines().any(|line| line == wanted);
    assert!(has("Principal"), "{text}");
    assert!(has("Configuración"), "{text}");
    assert!(!has("Tráfico"), "{text}");
    for mode in ["Grabar", "Solo caché", "Caché si falla la red", "Pasar"] {
        assert!(has(mode), "{mode}: {text}");
    }
}
