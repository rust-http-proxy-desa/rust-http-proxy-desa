//! Pure decisions about how a body is shown: display level, blocks, rows.

use proxy_gui::body_text::{
    display_level, editor_kind, estimate_rows, split_blocks, visible_blocks, BodyKind,
    DisplayLevel, BLOCK_BYTES, RICH_BODY_BYTES,
};

#[test]
fn the_limits_are_the_measured_ones() {
    assert_eq!(RICH_BODY_BYTES, 524_288);
    assert_eq!(BLOCK_BYTES, 65_536);
}

#[test]
fn a_text_is_shown_as_one_block_up_to_the_rich_limit() {
    assert_eq!(display_level(0), DisplayLevel::Full);
    assert_eq!(display_level(RICH_BODY_BYTES), DisplayLevel::Full);
    assert_eq!(display_level(RICH_BODY_BYTES + 1), DisplayLevel::Blocks);
    assert_eq!(display_level(10 * 1024 * 1024), DisplayLevel::Blocks);
}

/// The blocks put the text back together exactly, without gaps or overlaps.
fn assert_recomposes(text: &str) -> Vec<std::ops::Range<usize>> {
    let blocks = split_blocks(text);
    let mut at = 0;
    for block in &blocks {
        assert_eq!(block.start, at, "gap or overlap");
        assert!(block.start < block.end, "empty block");
        assert!(block.len() <= BLOCK_BYTES, "block of {} bytes", block.len());
        assert!(text.is_char_boundary(block.start));
        assert!(text.is_char_boundary(block.end));
        at = block.end;
    }
    assert_eq!(at, text.len());
    let joined: String = blocks.iter().map(|b| &text[b.clone()]).collect();
    assert_eq!(joined, text);
    blocks
}

#[test]
fn an_empty_text_has_no_blocks() {
    assert!(split_blocks("").is_empty());
}

#[test]
fn blocks_recompose_every_kind_of_text() {
    let many_short_lines: String = (0..400_000).map(|n| format!("line {n}\n")).collect();
    assert!(many_short_lines.len() > 3 * 1024 * 1024);
    for text in [
        "short".to_string(),
        "a\n".repeat(100_000),
        "é".repeat(200_000),
        "日本".repeat(60_000),
        "😀\n".repeat(50_000),
        "x\r\ny\r\n".repeat(60_000),
        "no final newline".repeat(10_000),
        "z".repeat(300_000),
        "é".repeat(150_000),
        many_short_lines,
    ] {
        assert_recomposes(&text);
    }
}

#[test]
fn a_block_ends_right_after_the_last_line_break_that_fits() {
    let text: String = (0..400_000).map(|n| format!("line {n}\n")).collect();
    let blocks = assert_recomposes(&text);
    assert!(blocks.len() > 40);
    for block in &blocks[..blocks.len() - 1] {
        assert!(
            text[..block.end].ends_with('\n'),
            "block {block:?} does not end at a line break"
        );
        assert!(
            block.len() > BLOCK_BYTES - 64,
            "block {block:?} is too short"
        );
    }
}

#[test]
fn a_line_longer_than_a_block_is_split_on_a_character_boundary() {
    let text = "é".repeat(150_000);
    let blocks = assert_recomposes(&text);
    assert!(blocks.len() >= 5);
}

#[test]
fn a_text_that_fits_in_a_block_is_one_block() {
    let text = "a\nb\nc";
    assert_eq!(split_blocks(text), vec![0..text.len()]);
}

#[test]
fn rows_are_estimated_from_the_width_in_characters() {
    assert_eq!(estimate_rows("abc", 2), 2);
    assert_eq!(estimate_rows("", 2), 1);
    assert_eq!(estimate_rows("a\n\nb", 2), 3);
    assert_eq!(estimate_rows("abcd\nab", 2), 3);
    assert_eq!(estimate_rows("abc", 0), 3, "zero columns count as one");
    assert_eq!(estimate_rows("éé", 2), 1, "characters, not bytes");
}

#[test]
fn the_estimate_matches_ascii_text_that_does_not_wrap() {
    let text = "short line\n".repeat(500);
    let block = text.trim_end_matches('\n');
    assert_eq!(estimate_rows(block, 80), 500);
}

#[test]
fn only_the_blocks_in_view_are_chosen_plus_a_margin() {
    let even = [10.0; 5];
    assert_eq!(visible_blocks(&even, 0.0, 15.0), 0..3);
    assert_eq!(visible_blocks(&even, 25.0, 10.0), 1..5);
    assert_eq!(visible_blocks(&even, 0.0, 1000.0), 0..5);

    let mixed = [100.0, 10.0, 10.0, 200.0, 10.0];
    assert_eq!(visible_blocks(&mixed, 105.0, 50.0), 0..5);
    assert_eq!(visible_blocks(&mixed, 0.0, 50.0), 0..2);
}

#[test]
fn past_the_end_the_last_blocks_are_chosen() {
    let heights = [10.0; 3];
    assert_eq!(visible_blocks(&heights, 1000.0, 50.0), 1..3);
}

#[test]
fn an_empty_viewport_still_chooses_the_block_under_it() {
    let heights = [10.0; 5];
    assert_eq!(visible_blocks(&heights, 20.0, 0.0), 1..4);
    assert_eq!(visible_blocks(&[], 0.0, 100.0), 0..0);
}

#[test]
fn the_viewer_colours_what_the_core_says_is_json() {
    assert_eq!(BodyKind::from_view(true), BodyKind::Json);
    assert_eq!(BodyKind::from_view(false), BodyKind::Plain);
}

#[test]
fn the_editor_colours_a_text_that_is_declared_or_looks_like_json() {
    // Declared by the headers, in any case and at any position.
    assert_eq!(
        editor_kind("content-type: application/json", ""),
        BodyKind::Json
    );
    assert_eq!(
        editor_kind(
            "etag: x\nContent-Type: application/problem+json; charset=utf-8",
            "hola"
        ),
        BodyKind::Json
    );
    assert_eq!(editor_kind("CONTENT-TYPE:text/JSON", "x"), BodyKind::Json);

    // Or by the text, even half written.
    assert_eq!(editor_kind("", r#"{"a": "#), BodyKind::Json);
    assert_eq!(editor_kind("", "  \n\t[1, 2"), BodyKind::Json);

    // Not JSON.
    assert_eq!(
        editor_kind("content-type: text/html", "<p>hola</p>"),
        BodyKind::Plain
    );
    assert_eq!(editor_kind("", ""), BodyKind::Plain);
    assert_eq!(editor_kind("", "hola {mundo}"), BodyKind::Plain);
    assert_eq!(
        editor_kind("x-nota: content-type json", "hola"),
        BodyKind::Plain,
        "the name of the header is not content-type"
    );
    assert_eq!(
        editor_kind("content-type text/plain; json", "hola"),
        BodyKind::Plain,
        "a line without a colon is not a header"
    );
}
