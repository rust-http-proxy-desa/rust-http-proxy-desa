//! Views drawn with egui. Each one reads the [`AppState`](crate::state::AppState)
//! and returns the commands the user triggered.

pub mod body;
pub mod editor;
pub mod exchange;
pub mod mode_bar;
pub mod responses;
pub mod sets;
pub mod status;
pub mod targets;
pub mod traffic;

use proxy_core::api::Source;

use crate::saved_note::Tone;

/// Colour used to mark where a response came from.
pub fn source_color(source: Source) -> eframe::egui::Color32 {
    use eframe::egui::Color32;
    match source {
        Source::Cache => crate::theme::SUCCESS,
        Source::Network => crate::theme::ACCENT,
        Source::Override => crate::theme::WARNING,
        Source::Error => crate::theme::DANGER,
        Source::Tunnel => Color32::from_rgb(150, 150, 150),
    }
}

/// Colour of a saved-state note. It only reinforces the text, which says it all.
pub fn tone_color(ui: &eframe::egui::Ui, tone: Tone) -> eframe::egui::Color32 {
    match tone {
        Tone::Good => crate::theme::SUCCESS,
        Tone::Neutral => ui.visuals().weak_text_color(),
        Tone::Warning => crate::theme::WARNING,
    }
}

/// Spanish label for a source.
pub fn source_label(source: Source) -> &'static str {
    match source {
        Source::Cache => "caché",
        Source::Network => "red",
        Source::Override => "edición",
        Source::Error => "error",
        Source::Tunnel => "túnel",
    }
}
