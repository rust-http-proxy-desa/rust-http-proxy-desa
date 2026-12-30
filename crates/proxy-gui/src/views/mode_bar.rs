//! Mode selector and screen tabs, always visible at the top.

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::Mode;

use crate::state::{AppState, Navigation, Screen};
use crate::theme;

fn label(mode: Mode) -> &'static str {
    match mode {
        Mode::Record => "Grabar",
        Mode::ReplayOnly => "Solo caché",
        Mode::CacheFallback => "Caché si falla la red",
        Mode::Refresh => "Red y actualizar caché",
        Mode::Selective => "Selectivo",
        Mode::Passthrough => "Pasar",
    }
}

/// Width of the mode list, enough for the longest name.
const MODE_WIDTH: f32 = 180.0;

/// Draws the mode selector and the screen tabs; returns a command when the
/// user picks a mode.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Option<Command> {
    let mut command = None;
    let mut go_to = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("HTTP cache proxy").size(16.0).strong());
        ui.add_space(14.0);
        theme::caption(ui, "Modo");
        egui::ComboBox::from_id_salt("mode")
            .selected_text(egui::RichText::new(label(state.mode)).strong())
            .width(MODE_WIDTH)
            .show_ui(ui, |ui| {
                for mode in Mode::ALL {
                    if ui
                        .selectable_label(state.mode == mode, label(mode))
                        .clicked()
                        && state.mode != mode
                    {
                        command = Some(Command::SetMode(mode));
                    }
                }
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            theme::segmented(ui, |ui| {
                for (screen, name) in [
                    (Screen::Main, "Caché"),
                    (Screen::Mock, "Back-end simulado"),
                    (Screen::Settings, "Configuración"),
                ] {
                    if ui.selectable_label(state.screen == screen, name).clicked() {
                        go_to = Some(screen);
                    }
                }
            });
        });
    });
    // Leaving a screen with unsaved changes asks first (FR-014); changing the
    // screen sends no command.
    if let Some(screen) = go_to {
        state.navigate(Navigation::Screen(screen));
    }
    command
}
