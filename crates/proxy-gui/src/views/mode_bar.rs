//! Mode selector, always visible at the top.

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::Mode;

use crate::state::AppState;

fn label(mode: Mode) -> &'static str {
    match mode {
        Mode::Record => "Grabar",
        Mode::ReplayOnly => "Solo caché",
        Mode::CacheFallback => "Caché si falla la red",
        Mode::Passthrough => "Pasar",
    }
}

/// Draws the mode selector; returns a command when the user picks a mode.
pub fn show(ui: &mut egui::Ui, state: &AppState) -> Option<Command> {
    let mut command = None;
    ui.horizontal(|ui| {
        ui.heading("HTTP cache proxy");
        ui.separator();
        ui.label("Modo:");
        for mode in Mode::ALL {
            if ui
                .selectable_label(state.mode == mode, label(mode))
                .clicked()
                && state.mode != mode
            {
                command = Some(Command::SetMode(mode));
            }
        }
    });
    command
}
