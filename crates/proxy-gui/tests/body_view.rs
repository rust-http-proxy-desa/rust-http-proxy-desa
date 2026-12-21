//! The body viewer and the header text, drawn without a window.

use eframe::egui;
use proxy_gui::body_text::RICH_BODY_BYTES;
use proxy_gui::body_text::{split_blocks, BodyKind};
use proxy_gui::theme;
use proxy_gui::views::body::{show_editor, show_headers, show_viewer, ViewerReport};

/// Runs `body` for two frames (so sizes settle) in a ui of `size`, the way the
/// app draws a panel, and returns what the last frame produced.
fn run<R>(
    size: egui::Vec2,
    mut body: impl FnMut(&mut egui::Ui) -> R,
) -> (R, egui::FullOutput, egui::Context) {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    let mut last = None;
    let mut output = None;
    for _ in 0..2 {
        let mut frame = ctx.run_ui(input.clone(), |ui| last = Some(body(ui)));
        // Nothing paints these frames, so the texture changes are dropped on purpose.
        frame.textures_delta.clear();
        output = Some(frame);
    }
    (last.unwrap(), output.unwrap(), ctx)
}

fn row_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Monospace)
}

/// Every text the frame painted.
fn drawn_text(output: &egui::FullOutput) -> String {
    fn walk(shape: &egui::epaint::Shape, out: &mut String) {
        match shape {
            egui::epaint::Shape::Text(text) => {
                out.push_str(text.galley.text());
                out.push('\n');
            }
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

fn lines(count: usize) -> String {
    (0..count).map(|n| format!("line {n}\n")).collect()
}

#[test]
fn a_text_of_5000_lines_takes_its_natural_height() {
    let text = lines(5000);
    let ((report, row), _, _) = run(egui::vec2(800.0, 600.0), |ui| {
        let row = row_height(ui);
        (show_viewer(ui, "t", &text, BodyKind::Plain), row)
    });
    assert!(
        report.height >= 5000.0 * row * 0.9,
        "height {} for {} rows of {row}",
        report.height,
        5000
    );
    assert_eq!(report.blocks, 1);
    assert_eq!(report.laid_out_blocks, 1);
}

#[test]
fn a_text_over_the_rich_limit_is_laid_out_by_blocks() {
    let text = lines(400_000);
    assert!(text.len() > 3 * 1024 * 1024);
    let (report, _, _) = run(egui::vec2(800.0, 600.0), |ui| {
        show_viewer(ui, "big", &text, BodyKind::Plain)
    });
    assert_eq!(report.blocks, split_blocks(&text).len());
    assert!(
        report.laid_out_blocks <= 4,
        "{} blocks laid out for a 600 px view",
        report.laid_out_blocks
    );
    assert_eq!(report.first_laid_out, 0);
    assert!(report.height > 600.0 * 100.0, "height {}", report.height);
}

#[test]
fn the_blocks_laid_out_follow_what_is_in_view() {
    let text = lines(400_000);
    let mut total = None;
    let mut view_top = 0.0f32;
    let (report, _, _) = run(egui::vec2(800.0, 600.0), |ui| {
        let report = show_viewer(ui, "mid", &text, BodyKind::Plain);
        total.get_or_insert(report.height);
        report
    });
    assert!(report.laid_out_blocks >= 1);

    // Move the view to the middle of the text and draw again.
    view_top += total.unwrap() / 2.0;
    let ((report, blocks), _, _) = run(egui::vec2(800.0, 600.0), |ui| {
        let clip = egui::Rect::from_min_max(
            egui::pos2(0.0, view_top),
            egui::pos2(800.0, view_top + 600.0),
        );
        ui.set_clip_rect(clip);
        let report = show_viewer(ui, "mid", &text, BodyKind::Plain);
        (report.clone(), report.blocks)
    });
    assert!(report.laid_out_blocks <= 4, "{report:?}");
    assert!(
        (report.first_laid_out + 1).abs_diff(blocks / 2) <= 2,
        "first laid out {} of {blocks}",
        report.first_laid_out
    );
}

#[test]
fn long_header_values_are_shown_whole() {
    let long = "v".repeat(3000);
    let mut headers: Vec<String> = (0..60)
        .map(|n| format!("x-header-{n}: value {n}"))
        .collect();
    headers.push(format!("x-long: {long}"));
    let text = headers.join("\n");
    let ((response, row), output, _) = run(egui::vec2(800.0, 600.0), |ui| {
        let row = row_height(ui);
        (show_headers(ui, "h", &text), row)
    });
    assert!(
        response.rect.height() > 61.0 * row,
        "height {} for 61 headers",
        response.rect.height()
    );
    let drawn = drawn_text(&output);
    assert!(drawn.contains(&long), "the value was cut");
    assert!(!drawn.contains('…'), "no ellipsis");
}

#[test]
fn the_report_is_a_plain_value() {
    let report = ViewerReport {
        height: 1.0,
        blocks: 2,
        laid_out_blocks: 1,
        first_laid_out: 0,
    };
    assert_eq!(report.clone().blocks, 2);
}

/// The different colours the painted texts were given, section by section.
fn colors_drawn(output: &egui::FullOutput) -> std::collections::BTreeSet<[u8; 3]> {
    fn walk(shape: &egui::epaint::Shape, out: &mut std::collections::BTreeSet<[u8; 3]>) {
        match shape {
            egui::epaint::Shape::Text(text) => {
                for section in &text.galley.job.sections {
                    let color = section.format.color;
                    out.insert([color.r(), color.g(), color.b()]);
                }
            }
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = std::collections::BTreeSet::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

const SAMPLE: &str = "{\n  \"name\": \"Foo\",\n  \"n\": 12,\n  \"ok\": true,\n  \"x\": null\n}";

fn themed<R>(body: impl FnMut(&mut egui::Ui) -> R) -> (R, egui::FullOutput) {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    // Colours are compared in one theme.
    let mut body = body;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    };
    let mut last = None;
    let mut output = None;
    for _ in 0..2 {
        let mut frame = ctx.run_ui(input.clone(), |ui| {
            ui.visuals_mut().dark_mode = false;
            last = Some(body(ui));
        });
        frame.textures_delta.clear();
        output = Some(frame);
    }
    (last.unwrap(), output.unwrap())
}

#[test]
fn a_json_is_coloured_by_kind_in_the_viewer_and_a_plain_text_is_not() {
    let (_, json) = themed(|ui| show_viewer(ui, "j", SAMPLE, BodyKind::Json));
    let palette = theme::json_palette(false);
    let colors = colors_drawn(&json);
    for (name, color) in [
        ("key", palette.key),
        ("string", palette.string),
        ("number", palette.number),
        ("boolean", palette.boolean),
        ("null", palette.null),
        ("punctuation", palette.punct),
    ] {
        assert!(
            colors.contains(&[color.r(), color.g(), color.b()]),
            "no {name} colour in {colors:?}"
        );
    }
    assert!(drawn_text(&json).contains("\"name\": \"Foo\""));

    let (_, plain) = themed(|ui| show_viewer(ui, "p", SAMPLE, BodyKind::Plain));
    assert_eq!(colors_drawn(&plain).len(), 1, "one colour for plain text");
}

#[test]
fn the_editor_colours_while_the_text_is_small_enough() {
    let mut text = SAMPLE.to_string();
    let (_, output) = themed(|ui| show_editor(ui, "e", &mut text, BodyKind::Json));
    assert!(
        colors_drawn(&output).len() >= 5,
        "{:?}",
        colors_drawn(&output)
    );
    assert_eq!(text, SAMPLE, "drawing does not change the text");

    let mut plain = SAMPLE.to_string();
    let (_, output) = themed(|ui| show_editor(ui, "e2", &mut plain, BodyKind::Plain));
    assert_eq!(colors_drawn(&output).len(), 1);
}

#[test]
fn a_pasted_text_above_the_limit_stays_editable_without_colours_and_says_so() {
    let big = format!(
        "[\n{}\n  null\n]",
        "  1,\n".repeat(RICH_BODY_BYTES / 5 + 10)
    );
    assert!(big.len() > RICH_BODY_BYTES);
    let mut text = big.clone();
    let (response, output) = themed(|ui| show_editor(ui, "big", &mut text, BodyKind::Json));
    assert!(response.enabled(), "it can still be typed in");
    assert_eq!(text, big, "nothing is cut");
    // The notice has its own colour; none of the JSON ones may appear.
    let palette = theme::json_palette(false);
    let colors = colors_drawn(&output);
    for color in [
        palette.key,
        palette.string,
        palette.number,
        palette.boolean,
        palette.null,
    ] {
        assert!(
            !colors.contains(&[color.r(), color.g(), color.b()]),
            "{color:?} above the limit"
        );
    }
    let drawn = drawn_text(&output);
    assert!(
        drawn.contains("se muestra completo como texto plano, sin colores."),
        "no notice in:\n{}",
        &drawn[..drawn.len().min(300)]
    );
}
