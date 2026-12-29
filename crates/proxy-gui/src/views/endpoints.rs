//! Marking endpoints for the selective mode: the button of each row and the
//! settings card that lists what is marked (specs/011-selective-cache-mode).

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::endpoints::Endpoint;

use crate::state::AppState;
use crate::theme;

const HOVER: &str = "En modo Selectivo, este método y ruta se sirven del caché.";

/// The button that marks or unmarks the endpoint of a row. A row whose address
/// is not a web one has none.
pub fn mark_button(
    ui: &mut egui::Ui,
    state: &AppState,
    method: &str,
    url: &str,
    commands: &mut Vec<Command>,
) {
    let Some(endpoint) = Endpoint::of(method, url) else {
        return;
    };
    let marked = state.endpoints.contains(&endpoint);
    let text = if marked {
        egui::RichText::new("marcado").color(theme::ACCENT)
    } else {
        egui::RichText::new("marcar").weak()
    };
    if ui
        .add(egui::Button::new(text.small()).small())
        .on_hover_text(HOVER)
        .clicked()
    {
        commands.push(Command::SetEndpoint {
            endpoint,
            marked: !marked,
        });
    }
}

/// What the card remembers between frames.
#[derive(Debug, Default)]
pub struct EndpointsPanel {
    /// The set whose "unmark all" waits for a confirmation.
    confirm_clear: Option<String>,
}

impl EndpointsPanel {
    /// Draws the card; returns the commands triggered.
    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
        let mut commands = Vec::new();
        if state.endpoints.is_empty() {
            self.confirm_clear = None;
            ui.label(
                egui::RichText::new(
                    "No hay end-points marcados. Márcalos desde Tráfico o Respuestas guardadas.",
                )
                .weak(),
            );
            return commands;
        }
        for endpoint in &state.endpoints {
            theme::row(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Quitar").clicked() {
                            commands.push(Command::SetEndpoint {
                                endpoint: endpoint.clone(),
                                marked: false,
                            });
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.label(super::method_text(&endpoint.method));
                            let address = format!("{}{}", endpoint.origin, endpoint.path);
                            ui.add(
                                egui::Label::new(egui::RichText::new(&address).monospace())
                                    .truncate(),
                            )
                            .on_hover_text(&address);
                        });
                    });
                });
            });
        }
        ui.add_space(4.0);
        // A confirmation does not carry over to another set.
        if self.confirm_clear.as_ref() != Some(&state.active_set) {
            self.confirm_clear = None;
            if theme::danger_button(ui, "Quitar todos…").clicked() {
                self.confirm_clear = Some(state.active_set.clone());
            }
        } else {
            ui.colored_label(theme::DANGER, "¿Quitar todas las marcas de este conjunto?");
            ui.horizontal(|ui| {
                if theme::danger_button(ui, "Sí, quitar").clicked() {
                    commands.push(Command::ClearEndpoints);
                    self.confirm_clear = None;
                }
                if ui.button("Cancelar").clicked() {
                    self.confirm_clear = None;
                }
            });
        }
        commands
    }
}
