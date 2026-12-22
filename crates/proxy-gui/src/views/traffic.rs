//! Live traffic list. Clicking an entry opens its request and response.

use eframe::egui;
use proxy_core::api::Command;

use super::{source_color, source_label, tone_color};
use crate::saved_note::saved_note;
use crate::state::{AppState, Navigation};
use crate::theme;
use crate::tree::{group_by_destination, group_title};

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
            // One fold per destination, with the routes asked of it inside.
            let visible = state.visible_traffic();
            let groups = group_by_destination(visible.iter().map(|e| (e.url.as_str(), *e)));
            for group in &groups {
                egui::CollapsingHeader::new(
                    egui::RichText::new(group_title(group.destination, group.items.len())).strong(),
                )
                .id_salt(("traffic", group.destination))
                .default_open(true)
                .show(ui, |ui| {
                    for (route, entry) in &group.items {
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
                                        let resent = state.resent.contains_key(&entry.id);
                                        show_entry(ui, entry, route, resent);
                                    });
                            })
                            .response
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            clicked = Some(entry.id);
                        }
                    }
                });
            }
        });
    clicked
        .map(|id| state.navigate(Navigation::Inspect(id)))
        .unwrap_or_default()
}

/// The two lines of one entry: method and route (its destination is the
/// fold it sits in), then status and origin. The whole address shows when the
/// pointer rests on the route.
fn show_entry(ui: &mut egui::Ui, entry: &proxy_core::api::TrafficEntry, route: &str, resent: bool) {
    ui.horizontal(|ui| {
        ui.colored_label(source_color(entry.source), "●");
        ui.label(egui::RichText::new(&entry.method).monospace().strong());
        ui.add(egui::Label::new(route).truncate())
            .on_hover_text(&entry.url);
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
        if let Some(note) = saved_note(entry.mode, entry.source, entry.save) {
            ui.label(
                egui::RichText::new(note.text)
                    .small()
                    .color(tone_color(ui, note.tone)),
            )
            .on_hover_text(note.hover);
        }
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
