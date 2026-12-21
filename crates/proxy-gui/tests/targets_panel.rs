//! The list of targets in Configuración, drawn without a window: a long address
//! must never run under the buttons of its row.

use eframe::egui;
use eframe::egui::epaint::Shape;
use proxy_core::api::Event;
use proxy_core::targets::Target;
use proxy_core::Mode;
use proxy_gui::state::AppState;
use proxy_gui::views::targets::TargetsPanel;

const LONG: &str =
    "https://default-webapp-endpoint-8582a68a-g8dfgffag4e2dpba.z01.azurefd.net/api/v1";

fn state_with(targets: Vec<Target>) -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::SetsListed {
        sets: vec!["main".into()],
        active: "main".into(),
    });
    state.apply(Event::TargetsListed {
        set: "main".into(),
        targets,
    });
    state
}

fn target(prefix: &str, address: &str, verify_tls: bool) -> Target {
    Target {
        prefix: prefix.into(),
        address: address.into(),
        verify_tls,
    }
}

/// `(text, rect)` of every text painted in a frame of `width` points.
fn painted(state: &AppState, width: f32) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            Shape::Text(text) => out.push((
                text.galley.text().to_string(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let mut panel = TargetsPanel::default();
    let mut out = Vec::new();
    // The first frame only sizes things up, as in the real window.
    for _ in 0..2 {
        out.clear();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 900.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            panel.show(ui, state);
        });
        output.textures_delta.clear();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
    }
    out
}

fn rect_of(texts: &[(String, egui::Rect)], pick: impl Fn(&str) -> bool) -> egui::Rect {
    texts
        .iter()
        .filter(|(text, _)| pick(text))
        .map(|(_, rect)| *rect)
        .reduce(|a, b| a.union(b))
        .unwrap_or_else(|| panic!("text not painted in:\n{texts:#?}"))
}

#[test]
fn a_long_address_wraps_instead_of_running_under_the_buttons() {
    let state = state_with(vec![target("/", LONG, false)]);
    for width in [480.0, 640.0, 820.0, 1100.0] {
        let texts = painted(&state, width);
        // The address may take several lines: take all the pieces of it.
        let address = rect_of(&texts, |t| LONG.contains(t) && t.len() > 4 && t != "https");
        let edit = rect_of(&texts, |t| t == "Editar");
        let delete = rect_of(&texts, |t| t == "Borrar");
        let badge = rect_of(&texts, |t| t.contains("verificar certificado"));

        for (name, one, other) in [
            ("address / Editar", address, edit),
            ("address / Borrar", address, delete),
            ("address / badge", address, badge),
            ("badge / Editar", badge, edit),
            ("badge / Borrar", badge, delete),
            ("Editar / Borrar", edit, delete),
        ] {
            assert!(
                !one.intersects(other),
                "{name} overlap at width {width}: {one:?} vs {other:?}"
            );
        }
        // It is the address that gives way, whole and not cut: narrow means
        // several lines, wide means one.
        let lines = (address.height() / 15.0).round();
        if width <= 480.0 {
            assert!(lines >= 2.0, "it should wrap at {width}: {address:?}");
        }
        if width >= 1100.0 {
            assert!(lines <= 1.0, "it fits in one line at {width}: {address:?}");
        }
        // Nothing sticks out of the window on the right.
        for rect in [address, edit, delete, badge] {
            assert!(rect.right() <= width, "{rect:?} is outside {width}");
        }
    }
}

#[test]
fn a_short_address_stays_on_one_line() {
    let state = state_with(vec![target("/api", "https://api.example.com", true)]);
    let texts = painted(&state, 820.0);
    let address = rect_of(&texts, |t| t == "https://api.example.com");
    assert!(address.height() < 30.0, "{address:?}");
    let edit = rect_of(&texts, |t| t == "Editar");
    assert!(!address.intersects(edit));
}
