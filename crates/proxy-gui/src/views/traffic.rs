//! Live traffic list. Clicking an entry opens its request and response.

use eframe::egui;
use proxy_core::api::Command;

use super::{source_color, source_label};
use crate::state::{AppState, Navigation};
use crate::theme;

/// Draws the filter box and the traffic list; returns the commands triggered.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    ui.add(
        theme::field(&mut state.filter)
            .hint_text("Filtrar por método, dirección o estado…")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(2.0);
    let open = state.inspected_id();
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.traffic.is_empty() {
                ui.label(egui::RichText::new("Aún no hay peticiones.").weak());
            }
            ui.spacing_mut().item_spacing.y = 2.0;
            for entry in state.visible_traffic() {
                let row = egui::UiBuilder::new().sense(egui::Sense::click());
                let response = ui
                    .scope_builder(row, |ui| {
                        // Text that can be selected would swallow the click.
                        ui.style_mut().interaction.selectable_labels = false;
                        let fill = if open == Some(entry.id) {
                            ui.visuals().selection.bg_fill
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        egui::Frame::new()
                            .fill(fill)
                            .corner_radius(egui::CornerRadius::same(4))
                            .inner_margin(egui::Margin::symmetric(6, 4))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                show_entry(ui, entry, state.resent.contains_key(&entry.id));
                            });
                    })
                    .response
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    clicked = Some(entry.id);
                }
            }
        });
    clicked
        .map(|id| state.navigate(Navigation::Inspect(id)))
        .unwrap_or_default()
}

/// The two lines of one entry: method and address, then status and origin.
fn show_entry(ui: &mut egui::Ui, entry: &proxy_core::api::TrafficEntry, resent: bool) {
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
        if resent {
            ui.label(
                egui::RichText::new("reenviada")
                    .small()
                    .color(theme::ACCENT),
            );
        }
        if entry.url_warning {
            ui.colored_label(theme::WARNING, "⚠")
                .on_hover_text("La dirección tiene parámetros que parecen secretos");
        }
    });
}
