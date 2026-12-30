//! Views drawn with egui. Each one reads the [`AppState`](crate::state::AppState)
//! and returns the commands the user triggered.

pub mod body;
pub mod clear_cache;
pub mod data_dir;
pub mod dialog;
pub mod editor;
pub mod endpoints;
pub mod exchange;
pub mod left_column;
pub mod mock;
pub mod mode_bar;
pub mod responses;
pub mod sets;
pub mod settings;
pub mod simulation;
pub mod status;
pub mod targets;
pub mod traffic;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{RichText, TextStyle, Ui};
use proxy_core::api::Source;

use crate::saved_note::Tone;
use crate::tree::group_name;

/// The method of a request, coloured by kind and padded to a fixed width so
/// the routes under it line up in a column.
pub fn method_text(method: &str) -> RichText {
    RichText::new(format!("{method:<6}"))
        .monospace()
        .strong()
        .color(crate::theme::method_color(method))
}

/// The header of a destination: its address in code font and, apart and
/// dimmer, how many entries it holds.
pub fn destination_header(ui: &Ui, destination: &str, count: usize) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        group_name(destination),
        0.0,
        TextFormat {
            font_id: TextStyle::Monospace.resolve(ui.style()),
            color: ui.visuals().strong_text_color(),
            ..Default::default()
        },
    );
    job.append(
        &format!(" ({count})"),
        0.0,
        TextFormat {
            font_id: TextStyle::Body.resolve(ui.style()),
            color: ui.visuals().weak_text_color(),
            ..Default::default()
        },
    );
    job
}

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
