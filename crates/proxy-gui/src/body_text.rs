//! Pure decisions about how a body is shown: kind, display level and blocks.
//!
//! Nothing here draws anything, so it is tested without a window. The numbers
//! come from measuring the layout of text in egui
//! (specs/003-json-body-editor/research.md, D3 and D4).

use std::ops::Range;

/// Largest text shown as one block with colours and, if it is a draft,
/// editable: 512 KiB. Laying out more than that takes too long (SC-002).
pub const RICH_BODY_BYTES: usize = 512 * 1024;

/// Target size of each block of a text above [`RICH_BODY_BYTES`].
pub const BLOCK_BYTES: usize = 64 * 1024;

/// Whether a body is coloured as JSON or shown as plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    Plain,
    Json,
}

impl BodyKind {
    /// How the viewer shows a body: coloured when the core found it to be
    /// valid JSON.
    pub fn from_view(json: bool) -> Self {
        if json {
            BodyKind::Json
        } else {
            BodyKind::Plain
        }
    }
}

/// How the editor shows a body: coloured when the headers declare JSON or the
/// text starts like a JSON, even if it is half written (FR-005, FR-006).
pub fn editor_kind(headers_text: &str, body: &str) -> BodyKind {
    let declared = headers_text.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("content-type")
                && value.to_ascii_lowercase().contains("json")
        })
    });
    if declared || body.trim_start().starts_with(['{', '[']) {
        BodyKind::Json
    } else {
        BodyKind::Plain
    }
}

/// How a text of a given size is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayLevel {
    /// One block, with colours if it is JSON.
    Full,
    /// Plain text in blocks, laying out only the ones in view.
    Blocks,
}

/// The level a text of `len` bytes is shown at.
pub fn display_level(len: usize) -> DisplayLevel {
    if len <= RICH_BODY_BYTES {
        DisplayLevel::Full
    } else {
        DisplayLevel::Blocks
    }
}

/// Splits `text` into blocks of at most [`BLOCK_BYTES`] that put it back
/// together exactly. A block ends right after the last line break that fits,
/// so lines are not cut unless one is longer than a block, in which case it
/// is split on a character boundary.
pub fn split_blocks(text: &str) -> Vec<Range<usize>> {
    let mut blocks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + BLOCK_BYTES).min(text.len());
        if end < text.len() {
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if let Some(newline) = text[start..end].rfind('\n') {
                end = start + newline + 1;
            }
        }
        blocks.push(start..end);
        start = end;
    }
    blocks
}

/// Rows `block` takes when `columns` characters fit in a row: each line takes
/// at least one row, and one more for every time it wraps.
pub fn estimate_rows(block: &str, columns: usize) -> usize {
    let columns = columns.max(1);
    block
        .split('\n')
        .map(|line| line.chars().count().div_ceil(columns).max(1))
        .sum()
}

/// The blocks to lay out when the area from `top` to `top + viewport` is in
/// view: the ones that intersect it plus one on each side. Past the end, the
/// last blocks.
pub fn visible_blocks(heights: &[f32], top: f32, viewport: f32) -> Range<usize> {
    if heights.is_empty() {
        return 0..0;
    }
    let mut block_top = 0.0;
    let mut first = None;
    let mut below = 0;
    for (index, height) in heights.iter().enumerate() {
        if first.is_none() && block_top + height > top {
            first = Some(index);
        }
        if block_top < top + viewport {
            below = index + 1;
        }
        block_top += height;
    }
    let first = first.unwrap_or(heights.len() - 1);
    let last = below.max(first + 1);
    first.saturating_sub(1)..(last + 1).min(heights.len())
}

/// A size in bytes as a short text: `512 B`, `3.4 KB`, `1.2 MB`.
pub fn size_text(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KB {
        format!("{bytes} B")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / (KB * KB))
    }
}
