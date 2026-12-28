//! The warning kept in sight while the network is being simulated (spec 007).

use eframe::egui;
use proxy_core::api::Command;

use crate::state::AppState;
use crate::theme;

/// Draws nothing when no target of the active set simulates anything.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let count = state.simulations.len();
    if count == 0 {
        return Vec::new();
    }
    let mut commands = Vec::new();
    ui.horizontal(|ui| {
        ui.colored_label(
            theme::WARNING,
            format!("⚠ Simulando la red en {count} destino(s)"),
        );
        if ui
            .button("Apagar todas")
            .on_hover_text("Apaga las simulaciones de todos los conjuntos")
            .clicked()
        {
            commands.push(Command::ClearSimulations);
        }
    });
    commands
}
