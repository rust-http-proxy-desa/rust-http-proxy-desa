//! The window that confirms emptying the cache of the active set (spec 007).

use eframe::egui;
use proxy_core::api::Command;

use crate::state::AppState;
use crate::theme;
use crate::views::dialog::{self, Tone};

/// What the window says, one paragraph per item.
fn paragraphs(state: &AppState, set: &str) -> Vec<String> {
    let stored = state.stored;
    let mut lines = vec![match stored.total {
        1 => format!("Se eliminará la respuesta guardada del conjunto «{set}»."),
        n => format!("Se eliminarán las {n} respuestas guardadas del conjunto «{set}»."),
    }];
    if stored.edited > 0 {
        lines.push(match stored.edited {
            1 => "1 tiene una edición hecha a mano, que también se perderá.".to_string(),
            n => format!("{n} tienen una edición hecha a mano, que también se perderá."),
        });
    }
    if stored.unreadable > 0 {
        lines.push(match stored.unreadable {
            1 => "1 está dañada y no aparece en la lista.".to_string(),
            n => format!("{n} están dañadas y no aparecen en la lista."),
        });
    }
    if !state.responses_filter.trim().is_empty() {
        lines.push("Se eliminan todas, no solo las que muestra el filtro.".to_string());
    }
    if state.clear_would_lose_edits() {
        lines.push("Los cambios sin guardar de la respuesta abierta se perderán.".to_string());
    }
    lines.push("No se puede deshacer.".to_string());
    lines
}

/// Draws the window if it is open; only its main button sends a command.
/// Cancel, Escape and a click outside close it.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let Some(set) = state.clear_dialog.clone() else {
        return Vec::new();
    };
    let lines = paragraphs(state, &set);
    let (mut confirmed, mut cancelled) = (false, false);
    let id = ui.make_persistent_id("clear-cache-confirm");
    let modal = dialog::show(
        ui.ctx(),
        id,
        Tone::Danger,
        "Vaciar la caché",
        |ui| {
            // The last line is the one that says there is no way back.
            if let Some((last, rest)) = lines.split_last() {
                for line in rest {
                    ui.label(line);
                }
                ui.add_space(4.0);
                dialog::callout(ui, theme::DANGER, last);
            }
        },
        |ui| {
            confirmed = theme::confirm_danger_button(ui, "Vaciar").clicked();
            cancelled = ui.button("Cancelar").clicked();
        },
    );
    if confirmed {
        return state.confirm_clear().into_iter().collect();
    }
    if cancelled || modal.should_close() {
        state.cancel_clear();
    }
    Vec::new()
}
