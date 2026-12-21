//! Colours of the JSON: the palette, its contrast and the cached layout.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontId};
use proxy_core::jsontext::{tokens, TokenKind};
use proxy_gui::body_text::BodyKind;
use proxy_gui::json_style::{colored_job, layout};
use proxy_gui::theme::{self, json_palette, JsonPalette};

const TEXT: Color32 = Color32::from_rgb(1, 2, 3);

fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

#[test]
fn the_palette_is_the_one_of_the_contract() {
    let light = json_palette(false);
    assert_eq!(light.key, rgb(3, 102, 214));
    assert_eq!(light.string, rgb(4, 120, 87));
    assert_eq!(light.number, rgb(180, 83, 9));
    assert_eq!(light.boolean, rgb(126, 34, 206));
    assert_eq!(light.null, rgb(190, 24, 93));
    assert_eq!(light.punct, rgb(75, 85, 99));

    let dark = json_palette(true);
    assert_eq!(dark.key, rgb(125, 180, 255));
    assert_eq!(dark.string, rgb(110, 215, 160));
    assert_eq!(dark.number, rgb(251, 191, 110));
    assert_eq!(dark.boolean, rgb(196, 160, 255));
    assert_eq!(dark.null, rgb(255, 140, 190));
    assert_eq!(dark.punct, rgb(156, 163, 175));
}

#[test]
fn blanks_and_broken_pieces_have_no_colour_of_their_own() {
    for dark in [false, true] {
        let palette = json_palette(dark);
        assert_eq!(palette.color(TokenKind::Space), None);
        assert_eq!(palette.color(TokenKind::Invalid), None);
        assert_eq!(palette.color(TokenKind::Key), Some(palette.key));
        assert_eq!(palette.color(TokenKind::String), Some(palette.string));
        assert_eq!(palette.color(TokenKind::Number), Some(palette.number));
        assert_eq!(palette.color(TokenKind::Bool), Some(palette.boolean));
        assert_eq!(palette.color(TokenKind::Null), Some(palette.null));
        assert_eq!(palette.color(TokenKind::Punct), Some(palette.punct));
    }
}

/// Relative luminance of a colour, as WCAG defines it.
fn luminance(color: Color32) -> f64 {
    let channel = |value: u8| {
        let c = f64::from(value) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast(a: Color32, b: Color32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    let (light, dark) = if a > b { (a, b) } else { (b, a) };
    (light + 0.05) / (dark + 0.05)
}

fn colors(palette: &JsonPalette) -> [(&'static str, Color32); 6] {
    [
        ("key", palette.key),
        ("string", palette.string),
        ("number", palette.number),
        ("boolean", palette.boolean),
        ("null", palette.null),
        ("punct", palette.punct),
    ]
}

#[test]
fn every_colour_is_readable_on_the_field_of_its_theme() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    for (theme_name, dark) in [("light", false), ("dark", true)] {
        let theme = if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        let field = ctx.style_of(theme).visuals.extreme_bg_color;
        for (name, color) in colors(&json_palette(dark)) {
            let ratio = contrast(color, field);
            assert!(
                ratio >= 4.5,
                "{name} in the {theme_name} theme has a contrast of {ratio:.2} over {field:?}"
            );
        }
    }
}

fn job_for(text: &str, dark: bool) -> egui::text::LayoutJob {
    colored_job(
        text,
        &json_palette(dark),
        FontId::monospace(14.0),
        TEXT,
        300.0,
    )
}

/// The byte range of a section, as plain numbers.
fn range_of(section: &egui::text::LayoutSection) -> (usize, usize) {
    (
        usize::from(section.byte_range.start),
        usize::from(section.byte_range.end),
    )
}

/// The colour a byte of the text was given.
fn color_at(job: &egui::text::LayoutJob, byte: usize) -> Color32 {
    job.sections
        .iter()
        .find(|section| {
            let (start, end) = range_of(section);
            (start..end).contains(&byte)
        })
        .unwrap_or_else(|| panic!("byte {byte} is in no section"))
        .format
        .color
}

#[test]
fn the_sections_cover_the_exact_text_and_carry_the_colour_of_their_kind() {
    let text = "{\n  \"a\": [1, true, null, \"x\"],\n  \"b\": oops\n}";
    for dark in [false, true] {
        let palette = json_palette(dark);
        let job = job_for(text, dark);
        assert_eq!(job.text, text);
        let mut at = 0;
        for section in &job.sections {
            let (start, end) = range_of(section);
            assert_eq!(start, at, "gap or overlap");
            assert!(end > at, "empty section");
            at = end;
        }
        assert_eq!(at, text.len());
        for token in tokens(text) {
            // A blank has nothing to colour: after a piece it joins that piece's
            // section (fewer sections lay out faster), so it is not compared.
            if token.kind == TokenKind::Space {
                continue;
            }
            let expected = palette.color(token.kind).unwrap_or(TEXT);
            for byte in token.start..token.end {
                assert_eq!(
                    color_at(&job, byte),
                    expected,
                    "{:?} {:?}",
                    token.kind,
                    &text[token.start..token.end]
                );
            }
        }
    }
}

#[test]
fn a_blank_at_the_start_takes_the_colour_of_normal_text() {
    let job = job_for("  {}", false);
    assert_eq!(color_at(&job, 0), TEXT);
    assert_eq!(color_at(&job, 2), json_palette(false).punct);
}

#[test]
fn a_broken_text_is_still_covered_whole() {
    for text in [
        "",
        "{\"a\": ",
        "\"sin cerrar",
        "][}{:::",
        "{\"é\": \"ñ\", 1e}",
        "\u{1F600}",
    ] {
        let job = job_for(text, false);
        assert_eq!(job.text, text);
        let total: usize = job
            .sections
            .iter()
            .map(|s| {
                let (start, end) = range_of(s);
                end - start
            })
            .sum();
        assert_eq!(total, text.len(), "{text:?}");
    }
}

/// Runs `body` in a frame of a window-less context.
fn in_frame<R>(ctx: &egui::Context, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut body = Some(body);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        ..Default::default()
    };
    let mut result = None;
    let mut output = ctx.run_ui(input, |ui| {
        let body = body.take().expect("one frame");
        result = Some(body(ui));
    });
    output.textures_delta.clear();
    result.unwrap()
}

#[test]
fn the_layout_is_kept_while_nothing_it_depends_on_changes() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let text = r#"{"a": 1}"#;
    let (first, again, other_text, other_width, other_kind) = in_frame(&ctx, |ui| {
        (
            layout(ui, "body", text, BodyKind::Json, 400.0),
            layout(ui, "body", text, BodyKind::Json, 400.0),
            layout(ui, "body", r#"{"a": 12}"#, BodyKind::Json, 400.0),
            layout(ui, "body", r#"{"a": 12}"#, BodyKind::Json, 300.0),
            layout(ui, "body", r#"{"a": 12}"#, BodyKind::Plain, 300.0),
        )
    });
    assert!(Arc::ptr_eq(&first, &again), "same input, same layout");
    assert!(!Arc::ptr_eq(&first, &other_text), "another text");
    assert!(!Arc::ptr_eq(&other_text, &other_width), "another width");
    assert!(!Arc::ptr_eq(&other_width, &other_kind), "another kind");
}

#[test]
fn the_layout_is_kept_from_one_frame_to_the_next_and_depends_on_the_theme() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let text = r#"{"a": 1}"#;
    // A context starts in the dark theme unless the system says otherwise.
    let light = |ui: &mut egui::Ui| {
        ui.visuals_mut().dark_mode = false;
        layout(ui, "body", text, BodyKind::Json, 400.0)
    };
    let first = in_frame(&ctx, light);
    let second = in_frame(&ctx, light);
    assert!(
        Arc::ptr_eq(&first, &second),
        "repainting does not lay out again"
    );

    let dark = in_frame(&ctx, |ui| {
        ui.visuals_mut().dark_mode = true;
        layout(ui, "body", text, BodyKind::Json, 400.0)
    });
    assert!(!Arc::ptr_eq(&second, &dark), "another theme");

    // Two bodies alternating in the same frame do not make each other lay out
    // again (the cost of that is measured in render_perf.rs).
    let other = r#"{"b": [1, 2, 3]}"#;
    let (one, two, one_again) = in_frame(&ctx, |ui| {
        (
            layout(ui, "one", text, BodyKind::Json, 400.0),
            layout(ui, "two", other, BodyKind::Json, 400.0),
            layout(ui, "one", text, BodyKind::Json, 400.0),
        )
    });
    assert_eq!(one.text(), text);
    assert_eq!(two.text(), other);
    assert!(Arc::ptr_eq(&one, &one_again));
}

#[test]
fn typing_a_digit_colours_the_new_number() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let palette = json_palette(false);
    in_frame(&ctx, |ui| {
        ui.visuals_mut().dark_mode = false;
        for text in [r#"{"a": 1}"#, r#"{"a": 12}"#] {
            let galley = layout(ui, "body", text, BodyKind::Json, 400.0);
            assert_eq!(galley.text(), text);
            let start = text.find(char::is_numeric).unwrap();
            let end = text.rfind(char::is_numeric).unwrap() + 1;
            for byte in start..end {
                assert_eq!(
                    color_at(&galley.job, byte),
                    palette.number,
                    "{text} at {byte}"
                );
            }
            assert_eq!(color_at(&galley.job, 1), palette.key);
        }
    });
}

#[test]
fn plain_text_is_laid_out_without_colours() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let galley = in_frame(&ctx, |ui| {
        layout(ui, "body", r#"{"a": 1}"#, BodyKind::Plain, 400.0)
    });
    let first = galley.job.sections[0].format.color;
    assert!(
        galley.job.sections.iter().all(|s| s.format.color == first),
        "a plain text has one colour"
    );
}
