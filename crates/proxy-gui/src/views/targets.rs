//! Panel to add, edit and delete the targets of the active set.

use std::collections::HashMap;

use eframe::egui;
use proxy_core::api::Command;

use crate::simulation_form::{label, FaultChoice, SimulationForm};
use crate::state::AppState;
use crate::targets_form::TargetForm;
use crate::theme;

/// Local state of the panel: the form and whether a save is waiting for the
/// core's answer.
#[derive(Debug, Default)]
pub struct TargetsPanel {
    pub form: TargetForm,
    /// The simulation controls, by set and prefix.
    simulations: HashMap<(String, String), SimulationForm>,
    /// `(listings, rejections)` seen when the save was sent.
    pending: Option<(u64, u64)>,
}

impl TargetsPanel {
    /// Clears the form once the core accepted the save, and keeps what the
    /// user typed when it was refused so it can be corrected.
    fn settle(&mut self, state: &AppState) {
        let Some((listings, rejections)) = self.pending else {
            return;
        };
        if state.target_rejections > rejections {
            self.pending = None;
        } else if state.target_listings > listings {
            self.pending = None;
            self.form.clear();
        }
    }

    /// Draws the panel; returns the commands triggered.
    pub fn show(&mut self, ui: &mut egui::Ui, state: &AppState) -> Vec<Command> {
        self.settle(state);
        let mut commands = Vec::new();
        if state.targets.is_empty() {
            theme::row(ui, |ui| {
                ui.label(egui::RichText::new("Aún no hay destinos").strong());
                ui.label(
                    egui::RichText::new(
                        "Añade uno abajo para que el proxy sepa a qué servidor reenviar las rutas relativas de tu app.",
                    )
                    .weak(),
                );
            });
        }
        let unverified = state.unverified_targets();
        for target in &state.targets {
            theme::row(ui, |ui| {
                // The buttons are laid out first and keep their place; the
                // address gets what is left and wraps, so a long one never
                // runs under them. `Sides` also keeps the row as tall as its
                // content (a bare `with_layout` would take all the height left
                // in the page).
                egui::Sides::new().shrink_left().wrap().show(
                    ui,
                    |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal_top(|ui| {
                                theme::chip(ui, &target.prefix);
                                ui.label(egui::RichText::new("→").weak());
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&target.address).strong())
                                        .wrap(),
                                );
                            });
                            if unverified.iter().any(|u| u.prefix == target.prefix) {
                                theme::badge(ui, "⚠ sin verificar certificado", theme::DANGER);
                            }
                        });
                    },
                    |ui| {
                        if ui.button("Borrar").clicked() {
                            if self.form.editing.as_deref() == Some(target.prefix.as_str()) {
                                self.form.clear();
                            }
                            commands.push(Command::DeleteTarget(target.prefix.clone()));
                        }
                        if ui.button("Editar").clicked() {
                            self.form.load(target);
                            self.pending = None;
                        }
                    },
                );
                self.show_simulation(ui, state, &target.prefix, &mut commands);
            });
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        self.show_form(ui, state, &mut commands);
        commands
    }

    /// The latency and the fault of one target.
    fn show_simulation(
        &mut self,
        ui: &mut egui::Ui,
        state: &AppState,
        prefix: &str,
        commands: &mut Vec<Command>,
    ) {
        let current = state.simulation_of(prefix);
        let form = self
            .simulations
            .entry((state.active_set.clone(), prefix.to_string()))
            .or_default();
        form.sync(current);
        ui.horizontal_wrapped(|ui| {
            ui.label("Latencia (ms)");
            let field = ui.add(
                theme::field(&mut form.latency)
                    .id_salt(("latency", prefix))
                    .hint_text("0")
                    .desired_width(70.0),
            );
            form.editing = field.has_focus();
            // Enter also takes the focus away.
            if field.lost_focus() {
                commands.extend(form.apply_latency(prefix, current));
            }
            ui.label("Fallo");
            let mut choice = FaultChoice::of(current);
            egui::ComboBox::from_id_salt(("fault", prefix))
                .selected_text(choice.label())
                .show_ui(ui, |ui| {
                    for option in FaultChoice::ALL {
                        ui.selectable_value(&mut choice, option, option.label());
                    }
                });
            commands.extend(form.apply_fault(prefix, current, choice));
            if FaultChoice::of(current) == FaultChoice::Timeout {
                ui.label("Espera (s)");
                let field = ui.add(
                    theme::field(&mut form.wait)
                        .id_salt(("wait", prefix))
                        .desired_width(50.0),
                );
                form.editing_wait = field.has_focus();
                if field.lost_focus() {
                    commands.extend(form.apply_wait(prefix, current));
                }
            } else {
                form.editing_wait = false;
            }
            if let Some(text) = label(current) {
                theme::badge(ui, &text, theme::WARNING);
            }
        });
        if let Some(error) = &form.error {
            ui.colored_label(theme::DANGER, error);
        }
    }

    fn show_form(&mut self, ui: &mut egui::Ui, state: &AppState, commands: &mut Vec<Command>) {
        let editing = self.form.editing.is_some();
        ui.label(
            egui::RichText::new(if editing {
                "Editar destino"
            } else {
                "Añadir destino"
            })
            .size(15.0)
            .strong(),
        );
        let width = (ui.available_width() - 80.0).max(160.0);
        egui::Grid::new("target_form")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(ui, |ui| {
                ui.label("Prefijo");
                ui.add(
                    theme::field(&mut self.form.prefix)
                        .hint_text("/")
                        .desired_width(width),
                );
                ui.end_row();
                ui.label("Dirección");
                ui.add(
                    theme::field(&mut self.form.address)
                        .hint_text("https://api.ejemplo.com")
                        .desired_width(width),
                );
                ui.end_row();
            });
        ui.label(
            egui::RichText::new(
                "El prefijo es el inicio de la ruta que pide tu app (por ejemplo /api); «/» las cubre todas.",
            )
            .small()
            .weak(),
        );
        if self.form.verify_applies() {
            let mut skip = !self.form.verify_tls;
            if ui
                .checkbox(&mut skip, "No verificar el certificado")
                .changed()
            {
                self.form.verify_tls = !skip;
            }
            if skip {
                ui.colored_label(
                    theme::DANGER,
                    "Se acepta cualquier certificado de este servidor. Úsalo solo en desarrollo.",
                );
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = if editing {
                "Guardar cambios"
            } else {
                "Añadir"
            };
            let can_save = !self.form.address.trim().is_empty();
            if theme::primary_button(ui, label, can_save).clicked() {
                commands.push(self.form.to_command());
                self.pending = Some((state.target_listings, state.target_rejections));
            }
            if editing && ui.button("Cancelar").clicked() {
                self.form.clear();
                self.pending = None;
            }
        });
    }
}
