//! The left column: picks between the traffic and the stored responses, and
//! draws only the one picked, as tall as the column.

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::Mode;

use super::{responses, traffic};
use crate::state::{AppState, Panel};
use crate::theme;

/// Draws the selector and the visible list; returns the commands triggered.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let tabs = [
        (Panel::Traffic, format!("Tráfico ({})", state.traffic.len())),
        (
            Panel::Responses,
            format!("Respuestas guardadas ({})", state.responses.len()),
        ),
    ];
    theme::segmented(ui, |ui| {
        for (panel, name) in tabs {
            // Picking a panel leaves nothing, so it needs no confirmation.
            if ui.selectable_label(state.panel == panel, name).clicked() {
                state.panel = panel;
            }
        }
    });
    ui.add_space(4.0);
    if state.mode == Mode::Selective && state.endpoints.is_empty() {
        ui.label(
            egui::RichText::new("No hay end-points marcados: todo va al servidor.")
                .small()
                .color(theme::WARNING),
        );
    }
    match state.panel {
        Panel::Traffic => traffic::show(ui, state),
        Panel::Responses => responses::show_list(ui, state),
    }
}
