//! Stored responses: list, detail and delete.

use eframe::egui;
use proxy_core::api::Command;

use crate::editor::EditorState;
use crate::state::AppState;
use crate::theme;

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
            for response in &state.responses {
                ui.horizontal(|ui| {
                    let selected = state.selected.as_deref() == Some(response.key.as_str());
                    let mut text =
                        format!("{} {} {}", response.method, response.url, response.status);
                    if response.has_override {
                        text.push_str("  [editada]");
                    }
                    if ui.selectable_label(selected, text).clicked() {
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
    if let Some(key) = clicked {
        commands.push(state.select(&key));
    }
    commands
}

/// Draws the detail of the selected response and its delete button.
pub fn show_detail(ui: &mut egui::Ui, state: &AppState, editor: &mut EditorState) -> Vec<Command> {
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
    let Some(detail) = &state.detail else {
        ui.weak("Cargando…");
        return commands;
    };
    let shown = detail.edited.as_ref().or(detail.recorded.as_ref());
    let Some(entry) = shown else {
        ui.label("La respuesta ya no existe.");
        return commands;
    };
    ui.horizontal(|ui| {
        theme::chip(ui, &entry.request.method);
        theme::badge(
            ui,
            &format!("HTTP {}", entry.response.status),
            theme::status_color(Some(entry.response.status)),
        );
        if detail.edited.is_some() {
            theme::badge(ui, "editada", theme::WARNING);
        }
    });
    ui.label(egui::RichText::new(&entry.request.url).strong());
    if entry.url_warning {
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
