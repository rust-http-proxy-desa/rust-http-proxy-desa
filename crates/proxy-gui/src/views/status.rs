//! Status bar and messages.

use eframe::egui;

use proxy_core::api::Command;

use crate::state::{AppState, Severity};

/// Draws the status bar.
pub fn show_bar(ui: &mut egui::Ui, state: &AppState) {
    ui.horizontal(|ui| {
        match state.port {
            Some(port) => {
                ui.colored_label(egui::Color32::GREEN, "●");
                ui.label(format!("Escuchando en 127.0.0.1:{port}"));
            }
            None => {
                ui.colored_label(egui::Color32::GRAY, "●");
                ui.label("Detenido");
            }
        }
        ui.separator();
        ui.label(format!("Conjunto: {}", state.active_set));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(format!(
                "{} peticiones · {} desde caché",
                state.traffic.len(),
                state.hits()
            ));
        });
    });
}

/// Draws the most recent messages; returns true if the user cleared them.
pub fn show_messages(ui: &mut egui::Ui, state: &AppState) -> bool {
    let mut clear = false;
    if state.messages.is_empty() {
        return clear;
    }
    ui.horizontal(|ui| {
        ui.strong("Avisos");
        if ui.small_button("Limpiar").clicked() {
            clear = true;
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("messages")
        .max_height(90.0)
        .show(ui, |ui| {
            for message in state.messages.iter().rev().take(10) {
                let color = match message.severity {
                    Severity::Info => egui::Color32::GRAY,
                    Severity::Warning => egui::Color32::from_rgb(239, 159, 39),
                    Severity::Error => egui::Color32::from_rgb(226, 75, 74),
                };
                ui.colored_label(color, &message.text);
            }
        });
    clear
}

/// Panel to export the public certificate of the local CA (HTTPS support).
#[derive(Debug)]
pub struct CaPanel {
    pub path: String,
}

impl Default for CaPanel {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            path: format!("{home}/http-proxy-ca.pem"),
        }
    }
}

impl CaPanel {
    /// Draws the panel; returns the export command when the user asks for it.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<Command> {
        let mut command = None;
        ui.strong("Certificado HTTPS");
        ui.weak("Instálalo y confía en él para que la app acepte el HTTPS del proxy.");
        ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(f32::INFINITY));
        if ui.button("Exportar certificado").clicked() && !self.path.trim().is_empty() {
            command = Some(Command::ExportCa {
                path: self.path.trim().into(),
            });
        }
        command
    }
}
