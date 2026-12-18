//! Views drawn with egui. Each one reads the [`AppState`](crate::state::AppState)
//! and returns the commands the user triggered.

pub mod editor;
pub mod mode_bar;
pub mod responses;
pub mod sets;
pub mod status;
pub mod traffic;

use proxy_core::api::Source;

/// Colour used to mark where a response came from.
pub fn source_color(source: Source) -> eframe::egui::Color32 {
    use eframe::egui::Color32;
    match source {
        Source::Cache => Color32::from_rgb(99, 153, 34),
        Source::Network => Color32::from_rgb(55, 138, 221),
        Source::Override => Color32::from_rgb(239, 159, 39),
        Source::Error => Color32::from_rgb(226, 75, 74),
        Source::Tunnel => Color32::from_rgb(150, 150, 150),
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
