//! A big JSON is laid out fast enough to be edited with its colours on
//! (FR-017, SC-002).
//!
//! The 300 ms bound of the `dev` profile only catches regressions and an
//! incomplete `opt-level` list in the workspace manifest; the real goal (100 ms)
//! is checked by the release-only case: `cargo test --release`.

use std::io::Write;
use std::time::{Duration, Instant};

use eframe::egui;
use proxy_core::store::{RequestInfo, ResponseData, StoredResponse};
use proxy_gui::body_text::{BodyKind, RICH_BODY_BYTES};
use proxy_gui::editor::EditorState;
use proxy_gui::json_style::layout;
use proxy_gui::state::Detail;
use proxy_gui::theme;

/// About 512 KiB of indented JSON, like the test server of the quickstart.
fn big_json() -> String {
    let record = r#"  {"id": 1, "name": "Foo", "ok": true, "x": 1.5e3, "t": [1, null]},"#;
    let mut text = String::from("[\n");
    // Room for the record, its newline and the closing `  null\n]`.
    while text.len() + record.len() + 1 + 8 <= RICH_BODY_BYTES {
        text.push_str(record);
        text.push('\n');
    }
    text.push_str("  null\n]");
    assert!(text.len() <= RICH_BODY_BYTES);
    assert!(text.len() > RICH_BODY_BYTES - 200);
    text
}

/// Times `layout` of `text` in a frame of a window-less context.
fn lay_out(ctx: &egui::Context, text: &str) -> Duration {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 700.0),
        )),
        ..Default::default()
    };
    let mut took = Duration::ZERO;
    let mut output = ctx.run_ui(input, |ui| {
        let started = Instant::now();
        let galley = layout(ui, "perf", text, BodyKind::Json, 860.0);
        took = started.elapsed();
        if text.len() > 1000 {
            // A layout that skipped rows would be fast for the wrong reason.
            assert!(galley.rows.len() > 1000, "{} rows", galley.rows.len());
        }
    });
    output.textures_delta.clear();
    took
}

/// The same text with one character changed in the middle, as typing does.
fn edited(text: &str) -> String {
    let at = text.find("\"ok\"").expect("a record") + text.len() / 2;
    let at = text[at..].find("true").map_or(0, |offset| at + offset);
    let mut changed = text.to_string();
    changed.replace_range(at..at + 4, "fals");
    changed
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    ctx
}

/// Lays out the text, then the same text again, then a changed one, and
/// returns the three times.
fn measure() -> [Duration; 3] {
    let ctx = context();
    let text = big_json();
    let changed = edited(&text);
    // The app has drawn its own text before a body shows up: the fonts are
    // loaded and the common glyphs are known. That is not what is measured.
    let ascii: String = (' '..='~').collect();
    lay_out(&ctx, &ascii);
    let first = lay_out(&ctx, &text);
    let again = lay_out(&ctx, &text);
    let after_typing = lay_out(&ctx, &changed);
    [first, again, after_typing]
}

#[test]
fn a_json_of_the_rich_limit_is_laid_out_within_the_bound_of_the_profile() {
    let [first, again, after_typing] = measure();
    assert!(
        first < Duration::from_millis(300),
        "first layout took {first:?}"
    );
    assert!(
        again < Duration::from_millis(5),
        "the same input took {again:?}: it must come from the cache"
    );
    assert!(
        after_typing < Duration::from_millis(300),
        "layout after typing took {after_typing:?}"
    );
}

/// SC-002: 100 ms to show the colours and to follow a keystroke. Only in
/// release builds, where the code is as fast as the user's.
#[test]
#[cfg(not(debug_assertions))]
fn in_release_a_big_json_follows_typing_within_100_ms() {
    let best = |pick: fn(&[Duration; 3]) -> Duration| {
        (0..3)
            .map(|_| pick(&measure()))
            .min()
            .expect("three attempts")
    };
    let first = best(|times| times[0]);
    let after_typing = best(|times| times[2]);
    assert!(first < Duration::from_millis(100), "first layout {first:?}");
    assert!(
        after_typing < Duration::from_millis(100),
        "layout after typing {after_typing:?}"
    );
}

/// Time to open a stored response of about 500 KiB of gzipped JSON. Its
/// indented form passes the limit, so it is the longest way: decompress, indent
/// and compact again.
fn open_compressed() -> Duration {
    let record = r#"{"id":1,"name":"Foo","ok":true,"x":1.5e3,"t":[1,null]},"#;
    let count = (500 * 1024) / record.len();
    let json = format!("[{}null]", record.repeat(count));
    assert!(json.len() > 490 * 1024 && json.len() <= RICH_BODY_BYTES);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(json.as_bytes()).unwrap();
    let headers = vec![
        ("content-type".to_string(), "application/json".to_string()),
        ("content-encoding".to_string(), "gzip".to_string()),
    ];
    let detail = Detail {
        key: "a".repeat(64),
        recorded: Some(StoredResponse {
            schema_version: 1,
            key: "a".repeat(64),
            request: RequestInfo {
                method: "GET".into(),
                url: "http://h/x".into(),
                body_sha256: "0".repeat(64),
            },
            response: ResponseData::from_parts(200, headers, &encoder.finish().unwrap()),
            recorded_at: Some("t1".into()),
            edited_at: None,
            url_warning: false,
            refresh_failure: None,
        }),
        edited: None,
    };
    let mut editor = EditorState::default();
    let started = Instant::now();
    editor.sync(Some(&detail));
    let took = started.elapsed();
    assert!(editor.body_editable());
    assert_eq!(editor.body.len(), json.len());
    took
}

/// Unoptimised, the decompression alone takes most of the time and it varies a
/// lot with the load of the machine, so this bound only catches a gross
/// regression. The real goal is checked by the release-only case below.
#[test]
fn a_compressed_json_opens_within_the_bound_of_the_profile() {
    let took = open_compressed();
    assert!(took < Duration::from_millis(1500), "took {took:?}");
}

/// SC-006: 100 ms to open it.
#[cfg(not(debug_assertions))]
#[test]
fn in_release_a_compressed_json_opens_within_100_ms() {
    let best = (0..3)
        .map(|_| open_compressed())
        .min()
        .expect("three attempts");
    assert!(best < Duration::from_millis(100), "took {best:?}");
}
