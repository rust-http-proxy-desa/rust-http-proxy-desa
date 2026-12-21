//! Body and header text: viewer and editor.
//!
//! Nothing here has a scroll area of its own: the panel that holds them
//! scrolls as a whole (FR-001). A text of up to `RICH_BODY_BYTES` is one
//! block; a bigger one is shown in blocks and only the ones in view are laid
//! out, so showing 3 MB costs what showing a screen costs.

use eframe::egui;

use crate::body_text::{
    display_level, estimate_rows, size_text, split_blocks, visible_blocks, BodyKind, DisplayLevel,
};
use crate::json_style::{
    self, describe_status, is_unindentable, mark_unindentable, reformat, tools_enabled, Format,
    JsonAnalysis, JsonStatus,
};

/// What drawing a body showed, for the tests and for the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewerReport {
    /// Height the text takes, in points.
    pub height: f32,
    /// Blocks the text is made of (`1` when it is not shown in blocks).
    pub blocks: usize,
    /// Blocks that were laid out this frame.
    pub laid_out_blocks: usize,
    /// Index of the first block laid out.
    pub first_laid_out: usize,
}

/// Header lines the user can select and copy but not change, at their natural
/// height. A long value wraps; nothing is cut.
pub fn show_headers(ui: &mut egui::Ui, id: &str, text: &str) -> egui::Response {
    let mut shown = text;
    ui.add(
        egui::TextEdit::multiline(&mut shown)
            .id_salt(id)
            .code_editor()
            .desired_width(f32::INFINITY)
            .desired_rows(1),
    )
}

/// The format tools of a JSON body: «Dar formato», «Compactar» and whether it
/// is valid. Nothing for a text that is not JSON (FR-004, FR-006). The notice
/// never stops saving or sending.
pub fn show_json_tools(ui: &mut egui::Ui, id: &str, text: &mut String, kind: BodyKind) {
    // A body above the limit is plain: it has no tools either.
    if kind != BodyKind::Json || display_level(text.len()) == DisplayLevel::Blocks {
        return;
    }
    let analysis = JsonAnalysis::get(ui, id, text);
    let enabled = tools_enabled(kind, &analysis.status);
    let notice = describe_status(&analysis.status);
    let color = match analysis.status {
        JsonStatus::Valid => crate::theme::SUCCESS,
        JsonStatus::Invalid { .. } => crate::theme::DANGER,
    };
    let unindentable = is_unindentable(ui, id, text);
    // The memory is keyed by this `ui`, not by the row inside it.
    let mut failed_to_indent = false;
    ui.horizontal_wrapped(|ui| {
        for (name, format) in [
            ("Dar formato", Format::Pretty),
            ("Compactar", Format::Compact),
        ] {
            let button = ui
                .add_enabled(enabled, egui::Button::new(name))
                .on_disabled_hover_text(&notice);
            if button.clicked() {
                match reformat(text, format) {
                    Some(changed) => *text = changed,
                    // Only indenting can fail on a valid JSON: say so.
                    None => failed_to_indent = true,
                }
            }
        }
        ui.label(egui::RichText::new(&notice).small().color(color));
        if unindentable {
            ui.label(
                egui::RichText::new(
                    "No se puede dar sangría: el JSON está demasiado anidado y el resultado sería enorme.",
                )
                .small()
                .color(crate::theme::WARNING),
            );
        }
    });
    if failed_to_indent {
        mark_unindentable(ui, id, text);
    }
}

/// The notice that says a text is shown without colours because of its size.
fn plain_notice(len: usize) -> String {
    format!(
        "Cuerpo de {}: se muestra completo como texto plano, sin colores.",
        size_text(len)
    )
}

/// A text the user can change, at its natural height: the panel that holds
/// it scrolls, not the editor (FR-001). When `kind` is JSON it is coloured
/// as it is typed (FR-005); a text that grows past `RICH_BODY_BYTES`, for
/// example by pasting, stays editable but plain, and says so.
pub fn show_editor(
    ui: &mut egui::Ui,
    id: &str,
    text: &mut String,
    kind: BodyKind,
) -> egui::Response {
    let oversized = display_level(text.len()) == DisplayLevel::Blocks;
    if oversized {
        ui.label(
            egui::RichText::new(plain_notice(text.len()))
                .small()
                .color(crate::theme::WARNING),
        );
    }
    let colored = kind == BodyKind::Json && !oversized;
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        json_style::layout(ui, id, buffer.as_str(), BodyKind::Json, wrap_width)
    };
    let mut edit = egui::TextEdit::multiline(text)
        .id_salt(id)
        .code_editor()
        .desired_width(f32::INFINITY)
        .desired_rows(8);
    if colored {
        edit = edit.layouter(&mut layouter);
    }
    ui.add(edit)
}

/// A body the user can select and copy but not change. Returns what was drawn.
pub fn show_viewer(ui: &mut egui::Ui, id: &str, text: &str, kind: BodyKind) -> ViewerReport {
    match display_level(text.len()) {
        DisplayLevel::Full => {
            let mut shown = text;
            let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
                json_style::layout(ui, id, buffer.as_str(), BodyKind::Json, wrap_width)
            };
            let mut edit = egui::TextEdit::multiline(&mut shown)
                .id_salt(id)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(1);
            if kind == BodyKind::Json {
                edit = edit.layouter(&mut layouter);
            }
            let response = ui.add(edit);
            ViewerReport {
                height: response.rect.height(),
                blocks: 1,
                laid_out_blocks: 1,
                first_laid_out: 0,
            }
        }
        DisplayLevel::Blocks => show_blocks(ui, id, text),
    }
}

/// The text of a block as it is drawn: the line break that ends it is not
/// drawn, or every block would end with an empty row.
fn displayed(block: &str) -> &str {
    block.strip_suffix('\n').unwrap_or(block)
}

/// Shows a text that is too big for one block: plain text, in blocks.
fn show_blocks(ui: &mut egui::Ui, id: &str, text: &str) -> ViewerReport {
    ui.label(
        egui::RichText::new(format!(
            "Cuerpo de {}: se muestra completo como texto plano, sin colores.",
            size_text(text.len())
        ))
        .small()
        .color(crate::theme::WARNING),
    );
    let blocks = split_blocks(text);
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
    let char_width = ui.ctx().fonts_mut(|f| f.glyph_width(&font, '0')).max(1.0);
    let width = ui.available_width();
    let columns = (width / char_width).floor() as usize;

    // The real height of the blocks already laid out, by width and size of
    // the text, so scrolling does not shift what is below.
    let key = ui.make_persistent_id((id, "blocks", text.len(), width.round() as i32));
    let mut measured: Vec<Option<f32>> = ui
        .data(|data| data.get_temp(key))
        .filter(|known: &Vec<Option<f32>>| known.len() == blocks.len())
        .unwrap_or_else(|| vec![None; blocks.len()]);
    let heights: Vec<f32> = blocks
        .iter()
        .zip(&measured)
        .map(|(range, known)| {
            known.unwrap_or_else(|| {
                estimate_rows(displayed(&text[range.clone()]), columns) as f32 * row_height
            })
        })
        .collect();

    let clip = ui.clip_rect();
    let top = (clip.top() - ui.cursor().top()).max(0.0);
    let visible = visible_blocks(&heights, top, clip.height());
    let mut total = 0.0;
    let mut laid_out = 0;
    let mut corrected = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, range) in blocks.iter().enumerate() {
            if visible.contains(&index) {
                let response = ui.add(
                    egui::Label::new(
                        egui::RichText::new(displayed(&text[range.clone()])).monospace(),
                    )
                    .selectable(true)
                    .wrap(),
                );
                let height = response.rect.height();
                corrected |= (height - heights[index]).abs() > 0.5;
                measured[index] = Some(height);
                total += height;
                laid_out += 1;
            } else {
                ui.add_space(heights[index]);
                total += heights[index];
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(key, measured));
    if corrected {
        // The estimate was off for a block: draw again with the real height.
        ui.ctx().request_repaint();
    }
    ViewerReport {
        height: total,
        blocks: blocks.len(),
        laid_out_blocks: laid_out,
        first_laid_out: visible.start,
    }
}
