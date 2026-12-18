//! Live traffic list.

use eframe::egui;

use super::{source_color, source_label};
use crate::state::AppState;

/// Draws the filter box and the traffic list.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.add(egui::TextEdit::singleline(&mut state.filter).hint_text("Filtrar…"));
    ui.separator();
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for entry in state.visible_traffic() {
                ui.horizontal(|ui| {
                    ui.colored_label(source_color(entry.source), "■");
                    let status = entry
                        .status
                        .map_or_else(|| "—".to_string(), |s| s.to_string());
                    ui.label(format!("{} {} {}", entry.method, entry.url, status));
                    ui.weak(source_label(entry.source));
                    if entry.url_warning {
                        ui.colored_label(egui::Color32::from_rgb(239, 159, 39), "⚠")
                            .on_hover_text("La dirección tiene parámetros que parecen secretos");
                    }
                });
            }
        });
}
