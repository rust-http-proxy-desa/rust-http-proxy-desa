//! Live traffic list.

use eframe::egui;

use super::{source_color, source_label};
use crate::state::AppState;
use crate::theme;

/// Draws the filter box and the traffic list.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    ui.add(
        theme::field(&mut state.filter)
            .hint_text("Filtrar por método, dirección o estado…")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(2.0);
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.traffic.is_empty() {
                ui.label(egui::RichText::new("Aún no hay peticiones.").weak());
            }
            ui.spacing_mut().item_spacing.y = 4.0;
            for entry in state.visible_traffic() {
                ui.horizontal(|ui| {
                    ui.colored_label(source_color(entry.source), "●");
                    ui.label(egui::RichText::new(&entry.method).monospace().strong());
                    ui.add(egui::Label::new(&entry.url).truncate());
                });
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    let status = entry
                        .status
                        .map_or_else(|| "—".to_string(), |s| s.to_string());
                    ui.label(
                        egui::RichText::new(status)
                            .small()
                            .strong()
                            .color(theme::status_color(entry.status)),
                    );
                    ui.label(
                        egui::RichText::new(source_label(entry.source))
                            .small()
                            .weak(),
                    );
                    if entry.url_warning {
                        ui.colored_label(theme::WARNING, "⚠")
                            .on_hover_text("La dirección tiene parámetros que parecen secretos");
                    }
                });
                ui.separator();
            }
        });
}
