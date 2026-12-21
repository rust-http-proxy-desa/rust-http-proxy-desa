//! Panel to create, select, rename and delete cache sets.

use eframe::egui;
use proxy_core::api::Command;

use crate::state::{AppState, Navigation};
use crate::theme;

/// Local, per-frame state of the panel (text fields and pending confirmation).
#[derive(Debug, Default)]
pub struct SetsPanel {
    pub new_name: String,
    pub rename_to: String,
    pub confirm_delete: Option<String>,
}

impl SetsPanel {
    /// Draws the panel; returns the commands triggered.
    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
        let mut commands = Vec::new();
        // Actions that may lose unsaved changes go through the state at the end.
        let mut guarded = Vec::new();
        for name in &state.sets {
            let active = *name == state.active_set;
            theme::row(ui, |ui| {
                // `horizontal` keeps the row as tall as its content; a bare
                // `with_layout` would take all the height left in the page.
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if active {
                            theme::badge(ui, "Activo", theme::SUCCESS);
                        } else if ui.button("Usar").clicked() {
                            guarded.push(Navigation::SelectSet(name.clone()));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(name).strong());
                        });
                    });
                });
            });
        }
        ui.add_space(6.0);

        theme::caption(ui, "Nuevo conjunto");
        let can_create = !self.new_name.trim().is_empty();
        if theme::field_with_button(ui, &mut self.new_name, "Nombre del conjunto", |ui| {
            theme::primary_button(ui, "Crear", can_create)
        })
        .clicked()
        {
            commands.push(Command::CreateSet(self.new_name.trim().to_string()));
            self.new_name.clear();
        }

        theme::caption(ui, "Renombrar el conjunto activo");
        let can_rename = !self.rename_to.trim().is_empty();
        if theme::field_with_button(ui, &mut self.rename_to, "Nuevo nombre", |ui| {
            ui.add_enabled(can_rename, egui::Button::new("Renombrar"))
        })
        .clicked()
        {
            commands.push(Command::RenameSet {
                from: state.active_set.clone(),
                to: self.rename_to.trim().to_string(),
            });
            self.rename_to.clear();
        }

        ui.add_space(4.0);
        ui.separator();
        match self.confirm_delete.clone() {
            None => {
                if theme::danger_button(ui, "Borrar el conjunto activo…").clicked() {
                    self.confirm_delete = Some(state.active_set.clone());
                }
            }
            Some(name) => {
                ui.colored_label(
                    theme::DANGER,
                    format!("¿Borrar «{name}» con todas sus respuestas?"),
                );
                ui.horizontal(|ui| {
                    if theme::danger_button(ui, "Sí, borrar").clicked() {
                        guarded.push(Navigation::DeleteSet(name));
                        self.confirm_delete = None;
                    }
                    if ui.button("Cancelar").clicked() {
                        self.confirm_delete = None;
                    }
                });
            }
        }
        for navigation in guarded {
            commands.extend(state.navigate(navigation));
        }
        commands
    }
}
