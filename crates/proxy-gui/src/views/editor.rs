//! Editor of the selected stored response: status, headers and body.
//!
//! Nothing here scrolls on its own: the panel that holds it does (FR-001).

use eframe::egui;
use proxy_core::api::Command;

use super::body;
use crate::body_text::{editor_kind, BodyKind};
use crate::editor::EditorState;
use crate::exchange_edit::Preserved;
use crate::state::AppState;

/// Draws the editor; returns the commands triggered (save / discard).
pub fn show(ui: &mut egui::Ui, state: &mut AppState, editor: &mut EditorState) -> Vec<Command> {
    let mut commands = Vec::new();
    let has_edit = state.detail.as_ref().is_some_and(|d| d.edited.is_some());

    ui.horizontal(|ui| {
        ui.label("Estado HTTP:");
        ui.add(egui::TextEdit::singleline(&mut editor.status).desired_width(60.0));
    });
    ui.label("Cabeceras (una por línea, «nombre: valor»)");
    body::show_editor(ui, "stored-headers", &mut editor.headers, BodyKind::Plain);
    ui.label("Cuerpo");
    if editor.body_editable() {
        let kind = editor_kind(&editor.headers, &editor.body);
        body::show_json_tools(ui, "stored-body", &mut editor.body, kind);
        body::show_editor(ui, "stored-body", &mut editor.body, kind);
    } else {
        let why = if editor.body_is_binary {
            Preserved::Binary
        } else {
            Preserved::TooLarge(editor.body.len())
        };
        ui.weak(why.describe());
        if !editor.body.is_empty() {
            body::show_viewer(ui, "stored-body-kept", &editor.body, BodyKind::Plain);
        }
    }
    if let Some(error) = &editor.error {
        ui.colored_label(crate::theme::DANGER, error);
    }
    ui.horizontal(|ui| {
        if ui.button("💾 Guardar edición").clicked() {
            match editor.build() {
                Ok(response) => {
                    editor.error = None;
                    commands.push(state.save_override(response));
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
