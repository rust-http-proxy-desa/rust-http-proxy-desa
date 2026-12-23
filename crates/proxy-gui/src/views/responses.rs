//! Stored responses: list, detail and delete.

use eframe::egui;
use proxy_core::api::Command;

use super::destination_header;
use crate::editor::EditorState;
use crate::state::{AppState, Navigation};
use crate::theme;
use crate::tree::group_by_destination;

/// Draws the list of stored responses; returns the commands triggered.
pub fn show_list(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt("responses")
        .show(ui, |ui| {
            if state.responses.is_empty() {
                ui.label(
                    egui::RichText::new("No hay respuestas guardadas en este conjunto.").weak(),
                );
            }
            // One fold per destination, with the routes stored for it inside.
            let groups = group_by_destination(state.responses.iter().map(|r| (r.url.as_str(), r)));
            for group in &groups {
                egui::CollapsingHeader::new(destination_header(
                    ui,
                    group.destination,
                    group.items.len(),
                ))
                .id_salt(("responses", group.destination))
                .default_open(true)
                .show_background(true)
                .show(ui, |ui| {
                    for (route, response) in &group.items {
                        ui.horizontal(|ui| {
                            let selected = state.selected.as_deref() == Some(response.key.as_str());
                            let label = row_label(ui, response, route);
                            if ui
                                .selectable_label(selected, label)
                                .on_hover_text(&response.url)
                                .clicked()
                            {
                                clicked = Some(response.key.clone());
                            }
                            if response.url_warning {
                                ui.colored_label(theme::WARNING, "⚠").on_hover_text(
                                    "La dirección guardada tiene parámetros que parecen secretos",
                                );
                            }
                        });
                    }
                });
            }
        });
    if let Some(key) = clicked {
        commands.extend(state.navigate(Navigation::Select(key)));
    }
    commands
}

/// Draws the detail of the selected response and its delete button. The
/// whole panel scrolls, with no box of its own inside (FR-001).
pub fn show_detail(
    ui: &mut egui::Ui,
    state: &mut AppState,
    editor: &mut EditorState,
) -> Vec<Command> {
    egui::ScrollArea::vertical()
        .id_salt("stored-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| show_loaded(ui, state, editor))
        .inner
}

/// The detail itself, once the panel is set up.
fn show_loaded(ui: &mut egui::Ui, state: &mut AppState, editor: &mut EditorState) -> Vec<Command> {
    let mut commands = Vec::new();
    let Some(key) = state.selected.clone() else {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new("Elige una respuesta de la lista").size(16.0));
            ui.label(
                egui::RichText::new("Aquí podrás ver y editar lo que guardó el proxy.").weak(),
            );
        });
        return commands;
    };
    // Only what the header needs is copied: the bodies stay where they are.
    let Some(detail) = &state.detail else {
        ui.weak("Cargando…");
        return commands;
    };
    let Some(entry) = detail.edited.as_ref().or(detail.recorded.as_ref()) else {
        ui.label("La respuesta ya no existe.");
        return commands;
    };
    let method = entry.request.method.clone();
    let status = entry.response.status;
    let url = entry.request.url.clone();
    let url_warning = entry.url_warning;
    let edited = detail.edited.is_some();
    ui.horizontal(|ui| {
        theme::chip(ui, &method);
        theme::badge(
            ui,
            &format!("HTTP {status}"),
            theme::status_color(Some(status)),
        );
        if edited {
            theme::badge(ui, "editada", theme::WARNING);
        }
    });
    ui.label(egui::RichText::new(&url).strong());
    if url_warning {
        ui.colored_label(
            theme::WARNING,
            "⚠ La dirección guardada tiene parámetros que parecen secretos.",
        );
    }
    ui.separator();
    commands.extend(super::editor::show(ui, state, editor));
    ui.separator();
    if theme::danger_button(ui, "Borrar de la caché").clicked() {
        commands.push(Command::DeleteResponse(key));
    }
    commands
}

/// The text of a stored response: its method (coloured and padded, so the
/// routes line up), the route and, coloured too, the status; an edited one
/// says so at the end.
fn row_label(
    ui: &egui::Ui,
    response: &proxy_core::api::ResponseSummary,
    route: &str,
) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let code = egui::TextStyle::Monospace.resolve(ui.style());
    let format = |color: egui::Color32| TextFormat {
        font_id: code.clone(),
        color,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    job.append(
        &format!("{:<6} ", response.method),
        0.0,
        format(theme::method_color(&response.method)),
    );
    job.append(route, 0.0, format(ui.visuals().text_color()));
    job.append(
        &format!(" {}", response.status),
        0.0,
        format(theme::status_color(Some(response.status))),
    );
    if response.has_override {
        job.append("  [editada]", 0.0, format(theme::WARNING));
    }
    job
}
