//! Colours for JSON text and the layout that is kept between frames.
//!
//! Laying out a big text is the costly part of drawing it, so the finished
//! layout is stored and reused until the text, the width, the theme or the kind
//! changes: scrolling, selecting and repainting cost nothing (research D3).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use eframe::egui::text::{ByteIndex, LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{Color32, FontId, Galley, Ui};
use proxy_core::jsontext::{self, tokens, TokenKind};

use crate::body_text::BodyKind;
use crate::theme::{json_palette, JsonPalette};

/// The text as a layout job: one section per run of the same colour, covering
/// the text exactly. Pieces without a colour of their own (blanks, broken
/// text) take `text_color`; a blank that follows a coloured piece joins it, as
/// it has no glyph to colour, which keeps the number of sections down: that
/// number is what a layout costs. It never fails: broken text is coloured as
/// far as it can be read (FR-006).
pub fn colored_job(
    text: &str,
    palette: &JsonPalette,
    font_id: FontId,
    text_color: Color32,
    wrap_width: f32,
) -> LayoutJob {
    let base = TextFormat::simple(font_id, text_color);
    // First the runs, which are small, so the sections (big ones: each carries
    // its whole format) are allocated once, at their exact number.
    let mut runs: Vec<(usize, usize, Color32)> = Vec::new();
    for token in tokens(text) {
        let color = palette.color(token.kind);
        match runs.last_mut() {
            // A blank after something: it belongs to that run.
            Some((_, end, _)) if token.kind == TokenKind::Space => *end = token.end,
            Some((_, end, current)) if color.unwrap_or(text_color) == *current => {
                *end = token.end;
            }
            _ => runs.push((token.start, token.end, color.unwrap_or(text_color))),
        }
    }
    let mut job = LayoutJob {
        text: text.to_owned(),
        sections: Vec::with_capacity(runs.len()),
        ..LayoutJob::default()
    };
    job.wrap.max_width = wrap_width;
    for (start, end, color) in runs {
        let format = TextFormat {
            color,
            ..base.clone()
        };
        job.sections
            .push(LayoutSection::new(ByteIndex(start)..ByteIndex(end), format));
    }
    job
}

/// What a stored layout was made from.
#[derive(Clone, PartialEq, Eq)]
struct Key {
    fingerprint: u64,
    len: usize,
    width_bits: u32,
    dark: bool,
    json: bool,
}

#[derive(Clone)]
struct Stored {
    key: Key,
    galley: Arc<Galley>,
}

fn fingerprint(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The layout of `text` for the body `id`: coloured when `kind` is JSON,
/// plain otherwise. The same input gives the same layout, no matter how many
/// frames go by.
pub fn layout(ui: &Ui, id: &str, text: &str, kind: BodyKind, wrap_width: f32) -> Arc<Galley> {
    let dark = ui.visuals().dark_mode;
    let key = Key {
        fingerprint: fingerprint(text),
        len: text.len(),
        width_bits: wrap_width.to_bits(),
        dark,
        json: kind == BodyKind::Json,
    };
    let slot = ui.make_persistent_id((id, "json-layout"));
    if let Some(stored) = ui.data(|data| data.get_temp::<Stored>(slot)) {
        if stored.key == key {
            return stored.galley;
        }
    }
    let font_id = ui
        .style()
        .text_styles
        .get(&eframe::egui::TextStyle::Monospace)
        .cloned()
        .unwrap_or_else(|| FontId::monospace(14.0));
    let text_color = ui.visuals().text_color();
    let job = match kind {
        BodyKind::Json => colored_job(text, &json_palette(dark), font_id, text_color, wrap_width),
        BodyKind::Plain => LayoutJob::simple(text.to_owned(), font_id, text_color, wrap_width),
    };
    let galley = ui.ctx().fonts_mut(|fonts| fonts.layout_job(job));
    ui.data_mut(|data| {
        data.insert_temp(
            slot,
            Stored {
                key,
                galley: Arc::clone(&galley),
            },
        );
    });
    galley
}

/// Whether a text is valid JSON and, if not, where it stops being.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonStatus {
    Valid,
    /// Positions count from 1.
    Invalid {
        line: usize,
        column: usize,
        message: String,
    },
}

/// Checks a text. It never stops anything: an invalid JSON can still be saved
/// and sent (FR-004).
pub fn json_status(text: &str) -> JsonStatus {
    match jsontext::check(text) {
        Ok(()) => JsonStatus::Valid,
        Err(error) => JsonStatus::Invalid {
            line: error.line,
            column: error.column,
            message: error.message,
        },
    }
}

/// The notice next to the body, in Spanish.
pub fn describe_status(status: &JsonStatus) -> String {
    match status {
        JsonStatus::Valid => "JSON válido".to_string(),
        JsonStatus::Invalid {
            line,
            column,
            message,
        } => format!("JSON no válido: línea {line}, columna {column} — {message}"),
    }
}

/// What the tools do to a valid JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Two-space indentation.
    Pretty,
    /// A single line.
    Compact,
}

/// The text with another layout, or `None` if it is not valid JSON. Only the
/// blanks change: the order of the keys and every value are the same
/// (SC-008).
pub fn reformat(text: &str, format: Format) -> Option<String> {
    match format {
        Format::Pretty => jsontext::pretty(text),
        Format::Compact => jsontext::compact(text),
    }
}

/// Whether the format tools can be used: only on a JSON that is valid.
pub fn tools_enabled(kind: BodyKind, status: &JsonStatus) -> bool {
    kind == BodyKind::Json && *status == JsonStatus::Valid
}

/// Notes that «Dar formato» could not indent `text` (valid, but its
/// indentation would be enormous). The note holds while the text is the same.
pub fn mark_unindentable(ui: &Ui, id: &str, text: &str) {
    let slot = ui.make_persistent_id((id, "json-unindentable"));
    ui.data_mut(|data| data.insert_temp(slot, fingerprint(text)));
}

/// Whether [`mark_unindentable`] was called for this very text.
pub fn is_unindentable(ui: &Ui, id: &str, text: &str) -> bool {
    let slot = ui.make_persistent_id((id, "json-unindentable"));
    ui.data(|data| data.get_temp::<u64>(slot)) == Some(fingerprint(text))
}

/// The status of a body, kept between frames: it is worked out once per change
/// of the text, however many times the notice and the buttons ask for it
/// (research D10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonAnalysis {
    pub status: JsonStatus,
    /// How many times this body was analysed so far.
    pub computations: u32,
    fingerprint: u64,
    len: usize,
}

impl JsonAnalysis {
    /// The analysis of `text` for the body `id`.
    pub fn get(ui: &Ui, id: &str, text: &str) -> JsonAnalysis {
        let fingerprint = fingerprint(text);
        let slot = ui.make_persistent_id((id, "json-analysis"));
        let previous = ui.data(|data| data.get_temp::<JsonAnalysis>(slot));
        if let Some(analysis) = &previous {
            if analysis.fingerprint == fingerprint && analysis.len == text.len() {
                return analysis.clone();
            }
        }
        let analysis = JsonAnalysis {
            status: json_status(text),
            computations: previous.map_or(0, |analysis| analysis.computations) + 1,
            fingerprint,
            len: text.len(),
        };
        ui.data_mut(|data| data.insert_temp(slot, analysis.clone()));
        analysis
    }
}
