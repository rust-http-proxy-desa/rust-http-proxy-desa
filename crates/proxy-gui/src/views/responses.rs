//! Stored responses: list, detail and delete.

use eframe::egui;
use proxy_core::api::Command;

use super::destination_header;
use super::endpoints::mark_button;
use crate::editor::EditorState;
use crate::state::{AppState, Navigation};
use crate::theme;
use crate::tree::group_by_destination;

/// Draws the list of stored responses; returns the commands triggered.
pub fn show_list(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut clicked = None;
    ui.horizontal(|ui| {
        // The button keeps its place on the right; the filter takes the rest.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let empty = ui
                .add_enabled(state.stored.total > 0, egui::Button::new("Vaciar caché…"))
                .on_disabled_hover_text("No hay respuestas guardadas en este conjunto");
            if empty.clicked() {
                state.open_clear_dialog();
            }
            ui.add(
                theme::field(&mut state.responses_filter)
                    .hint_text("Filtrar por método, dirección o estado…")
                    .desired_width(f32::INFINITY),
            );
        });
    });
    ui.add_space(2.0);
    if state.selected_hidden_by_filter() {
        let mut clear = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("La respuesta abierta está oculta por el filtro.")
                    .small()
                    .color(theme::WARNING),
            );
            clear = ui.small_button("Quitar filtro").clicked();
        });
        if clear {
            state.clear_responses_filter();
        }
    }
    // A row that is gone or filtered out is not going to be drawn: forget it.
    if let Some(key) = &state.reveal {
        if !state.visible_responses().iter().any(|r| &r.key == key) {
            state.reveal = None;
        }
    }
    let mut revealed = false;
    egui::ScrollArea::vertical()
        .id_salt("responses")
        .show(ui, |ui| {
            if state.responses.is_empty() {
                ui.label(
                    egui::RichText::new("No hay respuestas guardadas en este conjunto.").weak(),
                );
            }
            // One fold per destination, with the routes stored for it inside.
            let visible = state.visible_responses();
            if visible.is_empty() && !state.responses.is_empty() {
                ui.label(egui::RichText::new("Ninguna respuesta coincide con el filtro.").weak());
            }
            let groups = group_by_destination(visible.iter().map(|r| (r.url.as_str(), *r)));
            for group in &groups {
                // Its fold is held open until the row has been drawn.
                let reveals = group
                    .items
                    .iter()
                    .any(|(_, r)| state.reveal.as_deref() == Some(r.key.as_str()));
                egui::CollapsingHeader::new(destination_header(
                    ui,
                    group.destination,
                    group.items.len(),
                ))
                .id_salt(("responses", group.destination))
                .default_open(true)
                .open(reveals.then_some(true))
                .show_background(true)
                .show(ui, |ui| {
                    for (route, response) in &group.items {
                        ui.horizontal(|ui| {
                            // The mark keeps its place on the right; a long
                            // route is cut to leave it room.
                            let right = egui::Layout::right_to_left(egui::Align::Center);
                            ui.with_layout(right, |ui| {
                                mark_button(
                                    ui,
                                    state,
                                    &response.method,
                                    &response.url,
                                    &mut commands,
                                );
                                if response.url_warning {
                                    ui.colored_label(theme::WARNING, "⚠").on_hover_text(
                                        "La dirección guardada tiene parámetros que parecen secretos",
                                    );
                                }
                                let left = egui::Layout::left_to_right(egui::Align::Center);
                                ui.with_layout(left, |ui| {
                                    let selected =
                                        state.selected.as_deref() == Some(response.key.as_str());
                                    let label = row_label(ui, response, route);
                                    let row = ui
                                        .add(egui::Button::selectable(selected, label).truncate())
                                        .on_hover_text(&response.url);
                                    if state.reveal.as_deref() == Some(response.key.as_str()) {
                                        row.scroll_to_me(Some(egui::Align::Center));
                                        revealed = true;
                                    }
                                    if row.clicked() {
                                        clicked = Some(response.key.clone());
                                    }
                                });
                            });
                        });
                    }
                });
            }
        });
    if revealed {
        state.reveal = None;
    }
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
    let failure = detail
        .recorded
        .as_ref()
        .and_then(|r| r.refresh_failure.clone());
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
    if let Some(failure) = failure {
        ui.colored_label(
            theme::WARNING,
            format!(
                "⚠ Puede estar desfasada: el último intento de actualizarla recibió un error {} \
                 ({}).",
                failure.status,
                readable_date(&failure.at)
            ),
        );
    }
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
    if let Some(failure) = &response.refresh_failure {
        let note = format!("  [falló: {}]", failure.status);
        job.append(&note, 0.0, format(theme::WARNING));
    }
    job
}

/// `2026-12-29T10:15:42Z` as `2026-12-29 10:15 UTC`; anything else as it is,
/// since a file may have been edited by hand.
fn readable_date(at: &str) -> String {
    match (at.get(..10), at.get(10..11), at.get(11..16)) {
        (Some(day), Some("T"), Some(time)) if at.ends_with('Z') => format!("{day} {time} UTC"),
        _ => at.to_string(),
    }
}
