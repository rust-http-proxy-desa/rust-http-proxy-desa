//! Editor of the selected response: status, headers and body.

use eframe::egui;
use proxy_core::api::Command;

use crate::editor::EditorState;
use crate::state::AppState;

/// Draws the editor; returns the commands triggered (save / discard).
pub fn show(ui: &mut egui::Ui, state: &AppState, editor: &mut EditorState) -> Vec<Command> {
    let mut commands = Vec::new();
    let has_edit = state.detail.as_ref().is_some_and(|d| d.edited.is_some());

    ui.horizontal(|ui| {
        ui.label("Estado HTTP:");
        ui.add(egui::TextEdit::singleline(&mut editor.status).desired_width(60.0));
    });
    ui.label("Cabeceras (una por línea, «nombre: valor»)");
    ui.add(
        egui::TextEdit::multiline(&mut editor.headers)
            .code_editor()
            .desired_width(f32::INFINITY)
            .desired_rows(4),
    );
    ui.label("Cuerpo");
    if editor.body_is_binary {
        ui.weak("El cuerpo es binario: se conserva tal cual y no se puede editar aquí.");
    } else {
        egui::ScrollArea::vertical()
            .id_salt("body")
            .max_height(250.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut editor.body)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(12),
                );
            });
    }
    if let Some(error) = &editor.error {
        ui.colored_label(egui::Color32::from_rgb(226, 75, 74), error);
    }
    ui.horizontal(|ui| {
        if ui.button("💾 Guardar edición").clicked() {
            match editor.build() {
                Ok(response) => {
                    editor.error = None;
                    commands.push(Command::SaveOverride {
                        key: response.key.clone(),
                        response: Box::new(response),
                    });
                }
                Err(message) => editor.error = Some(message),
            }
        }
        if ui.button("↩ Revertir cambios").clicked() {
            editor.revert();
        }
        if ui
            .add_enabled(has_edit, egui::Button::new("✖ Descartar edición"))
            .clicked()
        {
            if let Some(key) = editor.key() {
                commands.push(Command::DiscardOverride(key.to_string()));
            }
        }
    });
    commands
}
