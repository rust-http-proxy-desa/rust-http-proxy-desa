//! Status bar and messages.

use eframe::egui;

use proxy_core::api::Command;

use crate::state::{app_address, AppState, Severity};
use crate::theme;

/// Draws the status bar.
pub fn show_bar(ui: &mut egui::Ui, state: &AppState) {
    ui.horizontal(|ui| {
        match state.port {
            Some(port) => {
                ui.colored_label(theme::SUCCESS, "●");
                ui.label(format!("Escuchando en 127.0.0.1:{port}"));
                ui.separator();
                let address = app_address(port);
                ui.label("Usa en tu app:");
                ui.label(egui::RichText::new(&address).monospace().strong());
                if ui.small_button("Copiar").clicked() {
                    ui.ctx().copy_text(address);
                }
            }
            None => {
                ui.colored_label(ui.visuals().weak_text_color(), "●");
                ui.label("Detenido");
            }
        }
        ui.separator();
        ui.label(format!("Conjunto: {}", state.active_set));
        let unverified = state.unverified_targets().len();
        if unverified > 0 {
            ui.separator();
            ui.colored_label(
                theme::DANGER,
                format!("⚠ {unverified} destino(s) sin verificar certificado"),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{} peticiones · {} desde caché",
                    state.traffic.len(),
                    state.hits()
                ))
                .weak(),
            );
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
                    Severity::Info => ui.visuals().weak_text_color(),
                    Severity::Warning => theme::WARNING,
                    Severity::Error => theme::DANGER,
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
        theme::caption(ui, "Guardar el certificado público en");
        let can_export = !self.path.trim().is_empty();
        if theme::field_with_button(ui, &mut self.path, "Ruta del archivo .pem", |ui| {
            ui.add_enabled(can_export, egui::Button::new("Exportar certificado"))
        })
        .clicked()
        {
            command = Some(Command::ExportCa {
                path: self.path.trim().into(),
            });
        }
        command
    }
}
