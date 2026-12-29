//! Live traffic list. Clicking an entry opens its request and response.

use eframe::egui;
use proxy_core::api::Command;

use super::endpoints::mark_button;
use super::{destination_header, method_text, source_color, source_label, tone_color};
use crate::saved_note::saved_note;
use crate::simulation_form::describe;
use crate::state::{AppState, Navigation};
use crate::theme;
use crate::tree::group_by_destination;

/// Draws the filter box and the traffic list; returns the commands triggered.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let any = !state.traffic.is_empty();
    let mut clear = false;
    theme::field_with_button(
        ui,
        &mut state.filter,
        "Filtrar por método, dirección o estado…",
        |ui| {
            let button = ui
                .add_enabled_ui(any, |ui| theme::danger_button(ui, "Borrar tráfico"))
                .inner
                .on_hover_text("Vacía esta lista. Las respuestas guardadas no se borran.")
                .on_disabled_hover_text("No hay tráfico que borrar");
            clear = button.clicked();
            button
        },
    );
    ui.add_space(2.0);
    let open = state.inspected_id();
    let mut clicked = None;
    let mut commands = Vec::new();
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
            if visible.is_empty() && !state.traffic.is_empty() {
                ui.label(egui::RichText::new("Ninguna petición coincide con el filtro.").weak());
            }
            let groups = group_by_destination(visible.iter().map(|e| (e.url.as_str(), *e)));
            for group in &groups {
                egui::CollapsingHeader::new(destination_header(
                    ui,
                    group.destination,
                    group.items.len(),
                ))
                .id_salt(("traffic", group.destination))
                .default_open(true)
                .show_background(true)
                .show(ui, |ui| {
                    for (route, entry) in &group.items {
                        // The background goes behind the row, so its place is
                        // reserved before the row is drawn.
                        let backdrop = ui.painter().add(egui::Shape::Noop);
                        let row = egui::UiBuilder::new().sense(egui::Sense::click());
                        let response = ui
                            .scope_builder(row, |ui| {
                                // Text that can be selected would swallow the click.
                                ui.style_mut().interaction.selectable_labels = false;
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        left: 10,
                                        right: 6,
                                        top: 4,
                                        bottom: 4,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        let resent = state.resent.contains_key(&entry.id);
                                        show_entry(ui, state, entry, route, resent, &mut commands);
                                    });
                            })
                            .response
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        paint_row(
                            ui,
                            backdrop,
                            &response,
                            open == Some(entry.id),
                            source_color(entry.source),
                        );
                        if response.clicked() {
                            clicked = Some(entry.id);
                        }
                    }
                });
            }
        });
    if clear {
        return state.navigate(Navigation::ClearTraffic);
    }
    if let Some(id) = clicked {
        commands.extend(state.navigate(Navigation::Inspect(id)));
    }
    commands
}

/// The background of a row: the selection or the pointer, and on its left
/// edge a stripe of the colour of where the response came from.
fn paint_row(
    ui: &egui::Ui,
    backdrop: egui::layers::ShapeIdx,
    response: &egui::Response,
    selected: bool,
    stripe: egui::Color32,
) {
    let rect = response.rect;
    let radius = egui::CornerRadius::same(4);
    let mut shapes = Vec::new();
    if selected {
        shapes.push(egui::Shape::rect_filled(
            rect,
            radius,
            ui.visuals().selection.bg_fill,
        ));
    } else if response.hovered() {
        shapes.push(egui::Shape::rect_filled(
            rect,
            radius,
            ui.visuals().widgets.hovered.weak_bg_fill,
        ));
    }
    let edge = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + 3.0, rect.max.y));
    shapes.push(egui::Shape::rect_filled(
        edge,
        egui::CornerRadius::same(2),
        stripe,
    ));
    ui.painter().set(backdrop, egui::Shape::Vec(shapes));
}

/// The two lines of one entry: the method and the route (its destination is
/// the fold it sits in), then the status and where the answer came from. The
/// whole address shows when the pointer rests on the route.
fn show_entry(
    ui: &mut egui::Ui,
    state: &AppState,
    entry: &proxy_core::api::TrafficEntry,
    route: &str,
    resent: bool,
    commands: &mut Vec<Command>,
) {
    let indent = ui
        .horizontal(|ui| {
            let method = ui.label(method_text(&entry.method));
            ui.add(egui::Label::new(egui::RichText::new(route).monospace()).truncate())
                .on_hover_text(&entry.url);
            method.rect.width() + ui.spacing().item_spacing.x
        })
        .inner;
    ui.horizontal(|ui| {
        // Under the route, not under the method.
        ui.add_space(indent);
        let status = entry
            .status
            .map_or_else(|| "—".to_string(), |s| s.to_string());
        theme::badge(ui, &status, theme::status_color(entry.status));
        ui.label(
            egui::RichText::new(source_label(entry.source))
                .small()
                .weak(),
        );
        mark_button(ui, state, &entry.method, &entry.url, commands);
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
        if entry.status.is_none() {
            ui.label(egui::RichText::new("Sin respuesta").small().weak());
        }
    });
    // On its own line: the column is narrow and this can be long.
    if let Some(simulated) = entry.simulated {
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.label(
                egui::RichText::new(describe(simulated))
                    .small()
                    .color(theme::WARNING),
            );
        });
    }
}
