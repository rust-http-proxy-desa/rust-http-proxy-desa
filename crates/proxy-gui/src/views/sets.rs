//! Panel to create, select, rename and delete cache sets.

use eframe::egui;
use proxy_core::api::Command;

use crate::state::AppState;

/// Local, per-frame state of the panel (text fields and pending confirmation).
#[derive(Debug, Default)]
pub struct SetsPanel {
    pub new_name: String,
    pub rename_to: String,
    pub confirm_delete: Option<String>,
}

impl SetsPanel {
    /// Draws the panel; returns the commands triggered.
    pub fn show(&mut self, ui: &mut egui::Ui, state: &AppState) -> Vec<Command> {
        let mut commands = Vec::new();
        ui.strong("Conjuntos");
        for name in &state.sets {
            ui.horizontal(|ui| {
                let active = *name == state.active_set;
                if ui.selectable_label(active, name).clicked() && !active {
                    commands.push(Command::SelectSet(name.clone()));
                }
                if active {
                    ui.weak("(activo)");
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_name)
                    .hint_text("Nuevo conjunto")
                    .desired_width(120.0),
            );
            if ui.button("Crear").clicked() && !self.new_name.trim().is_empty() {
                commands.push(Command::CreateSet(self.new_name.trim().to_string()));
                self.new_name.clear();
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.rename_to)
                    .hint_text("Renombrar activo a…")
                    .desired_width(120.0),
            );
            if ui.button("Renombrar").clicked() && !self.rename_to.trim().is_empty() {
                commands.push(Command::RenameSet {
                    from: state.active_set.clone(),
                    to: self.rename_to.trim().to_string(),
                });
                self.rename_to.clear();
            }
        });
        match self.confirm_delete.clone() {
            None => {
                if ui.button("Borrar el conjunto activo…").clicked() {
                    self.confirm_delete = Some(state.active_set.clone());
                }
            }
            Some(name) => {
                ui.colored_label(
                    egui::Color32::from_rgb(226, 75, 74),
                    format!("¿Borrar «{name}» con todas sus respuestas?"),
                );
                ui.horizontal(|ui| {
                    if ui.button("Sí, borrar").clicked() {
                        commands.push(Command::DeleteSet(name));
                        self.confirm_delete = None;
                    }
                    if ui.button("Cancelar").clicked() {
                        self.confirm_delete = None;
                    }
                });
            }
        }
        commands
    }
}
