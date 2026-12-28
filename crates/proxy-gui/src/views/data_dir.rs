//! The data folder (spec 009): its card in the settings, the window that
//! confirms a change and the warning shown when the chosen one is missing.

use std::path::{Path, PathBuf};

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::location::Plan;

use crate::state::AppState;
use crate::theme;
use crate::views::dialog::{self, Tone};

const SHARING_WARNING: &str = "Las direcciones guardadas pueden incluir claves o tokens. \
     Tenlo en cuenta si la carpeta se comparte, se sincroniza o se versiona.";

/// Asks the system for a folder. Kept apart: tests must not open windows.
fn pick_folder(start: Option<&Path>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title("Carpeta de datos");
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    dialog.pick_folder()
}

/// The content of the settings card.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let mut commands = Vec::new();
    let Some(path) = state.data.path.clone() else {
        return commands;
    };
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::Label::new(egui::RichText::new(path.display().to_string()).monospace())
                .selectable(true)
                .wrap(),
        );
        if state.data.is_default {
            theme::chip(ui, "predeterminada");
        }
    });
    ui.add_space(8.0);
    theme::caption(ui, "Otra carpeta");
    let mut use_typed = false;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ready = !state.data.typed.trim().is_empty();
            use_typed = theme::primary_button(ui, "Usar esta carpeta", ready).clicked();
            if ui.button("Examinar…").clicked() {
                if let Some(picked) = pick_folder(Some(&path)) {
                    state.data.typed = picked.display().to_string();
                }
            }
            ui.add(
                theme::field(&mut state.data.typed)
                    .hint_text("/ruta/completa")
                    .desired_width(ui.available_width()),
            );
        });
    });
    if use_typed {
        let typed = PathBuf::from(state.data.typed.trim());
        commands.push(state.inspect_data_dir(typed));
    }
    if let Some(refusal) = &state.data.refusal {
        ui.colored_label(theme::DANGER, refusal);
    }
    ui.add_space(6.0);
    let back = ui.add_enabled(
        !state.data.is_default,
        egui::Button::new("Volver a la predeterminada"),
    );
    if back.clicked() {
        if let Some(default) = state.data.default_dir.clone() {
            commands.push(state.inspect_data_dir(default));
        }
    }
    ui.add_space(6.0);
    ui.label(egui::RichText::new(SHARING_WARNING).weak());
    commands
}

/// Draws the window that confirms a change, or says that one is under way.
pub fn show_confirm(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let id = ui.make_persistent_id("data-dir-confirm");
    if state.data.changing {
        dialog::busy(ui.ctx(), id, "Cambiando de carpeta…");
        return Vec::new();
    }
    let Some((path, plan)) = state.data.confirm.clone() else {
        return Vec::new();
    };
    let shown = path.display();
    let (text, button) = match plan {
        Plan::Copy => (
            format!(
                "Se copiará todo lo guardado en «{shown}» y se usará desde ahora. \
                 La carpeta actual queda como está."
            ),
            "Copiar y usar",
        ),
        _ => (
            format!(
                "La carpeta «{shown}» ya tiene datos: se usarán tal como están y no se \
                 copiará nada. Lo de la carpeta actual queda como está."
            ),
            "Usar esos datos",
        ),
    };
    let (mut confirmed, mut cancelled) = (false, false);
    let modal = dialog::show(
        ui.ctx(),
        id,
        Tone::Question,
        "Cambiar la carpeta de datos",
        |ui| {
            ui.label(text);
        },
        |ui| {
            confirmed = theme::primary_button(ui, button, true).clicked();
            cancelled = ui.button("Cancelar").clicked();
        },
    );
    if confirmed {
        return state.confirm_data_dir();
    }
    if cancelled || modal.should_close() {
        state.data.confirm = None;
    }
    Vec::new()
}

/// The warning kept in sight while the chosen folder is missing.
pub fn show_banner(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    if let (Some(missing), Some(used)) = (&state.data.unavailable, &state.data.path) {
        ui.colored_label(
            theme::WARNING,
            format!(
                "⚠ No se encuentra la carpeta de datos «{}». En esta sesión se usa «{}».",
                missing.display(),
                used.display()
            ),
        );
    }
    Vec::new()
}
