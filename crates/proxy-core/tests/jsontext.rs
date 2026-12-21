//! Tolerant JSON analysis: tokens, check, pretty and compact.

use proxy_core::jsontext::{check, compact, pretty, tokens, Token, TokenKind};

/// The tokens must cover the whole text, in order, with no gaps or overlaps,
/// on character boundaries.
fn assert_covers(text: &str) {
    let toks = tokens(text);
    let mut at = 0;
    for t in &toks {
        assert_eq!(t.start, at, "gap or overlap before {t:?} in {text:?}");
        assert!(t.start < t.end, "empty token {t:?} in {text:?}");
        assert!(text.is_char_boundary(t.start), "{t:?} in {text:?}");
        assert!(text.is_char_boundary(t.end), "{t:?} in {text:?}");
        at = t.end;
    }
    assert_eq!(at, text.len(), "the tokens stop early in {text:?}");
}

fn kinds(text: &str) -> Vec<(TokenKind, &str)> {
    tokens(text)
        .iter()
        .filter(|t| t.kind != TokenKind::Space)
        .map(|t| (t.kind, &text[t.start..t.end]))
        .collect()
}

const SAMPLE: &str = "{\n  \"naïve\": [1, -2.5e+3, true, false, null, \"日本 \\\"x\\\" \\u00e9 😀\"],\n  \"o\": {\"k\": {}}\n}";

#[test]
fn every_prefix_of_a_document_is_covered_without_gaps() {
    assert_covers(SAMPLE);
    for end in 0..=SAMPLE.len() {
        if SAMPLE.is_char_boundary(end) {
            assert_covers(&SAMPLE[..end]);
        }
    }
}

#[test]
fn broken_text_never_fails_and_is_still_covered() {
    for text in [
        "",
        "   ",
        "{",
        "}}}",
        "\"abc",
        "\"abc\\",
        "\"a\nb\"",
        "{\"a\": tru, @@ ,}",
        "[1 2 3",
        "'x'",
        "\u{feff}{}",
        "<html>é</html>",
        "\\",
        "-",
        "1.2.3e",
    ] {
        assert_covers(text);
    }
    assert!(tokens("").is_empty());
}

#[test]
fn each_element_gets_its_own_kind() {
    assert_eq!(
        kinds(r#"{"a": [1, "b", true, false, null], "c": {}}"#),
        vec![
            (TokenKind::Punct, "{"),
            (TokenKind::Key, "\"a\""),
            (TokenKind::Punct, ":"),
            (TokenKind::Punct, "["),
            (TokenKind::Number, "1"),
            (TokenKind::Punct, ","),
            (TokenKind::String, "\"b\""),
            (TokenKind::Punct, ","),
            (TokenKind::Bool, "true"),
            (TokenKind::Punct, ","),
            (TokenKind::Bool, "false"),
            (TokenKind::Punct, ","),
            (TokenKind::Null, "null"),
            (TokenKind::Punct, "]"),
            (TokenKind::Punct, ","),
            (TokenKind::Key, "\"c\""),
            (TokenKind::Punct, ":"),
            (TokenKind::Punct, "{"),
            (TokenKind::Punct, "}"),
            (TokenKind::Punct, "}"),
        ]
    );
}

#[test]
fn a_key_may_be_separated_from_its_colon_by_blanks() {
    let k = kinds("{\"c\" \n :1}");
    assert_eq!(k[1], (TokenKind::Key, "\"c\""));
}

#[test]
fn escapes_do_not_end_a_string() {
    let k = kinds(r#"["a\"b", "c\\", "é"]"#);
    let strings: Vec<_> = k
        .iter()
        .filter(|(kind, _)| *kind == TokenKind::String)
        .map(|(_, s)| *s)
        .collect();
    assert_eq!(strings, vec![r#""a\"b""#, r#""c\\""#, r#""é""#]);
}

#[test]
fn a_number_is_a_single_token() {
    for number in ["-1.5e+3", "0", "1.0", "12345678901234567890", "0.1e-7"] {
        let text = format!("[{number}]");
        let k = kinds(&text);
        assert_eq!(k[1], (TokenKind::Number, number), "{text}");
        assert_eq!(k.len(), 3, "{text}");
    }
}

#[test]
fn words_that_are_not_literals_are_invalid() {
    for text in ["nul", "tru", "'x'", "@", "hola"] {
        let all = kinds(text);
        assert!(!all.is_empty(), "{text}");
        assert!(
            all.iter().all(|(kind, _)| *kind == TokenKind::Invalid),
            "{text}: {all:?}"
        );
    }
}

#[test]
fn an_unterminated_string_ends_at_the_end_of_its_line() {
    let text = "{\"a\": \"oops\n  \"b\": 2}";
    let k = kinds(text);
    assert!(k.contains(&(TokenKind::Invalid, "\"oops")), "{k:?}");
    assert!(k.contains(&(TokenKind::Key, "\"b\"")), "{k:?}");
    assert!(k.contains(&(TokenKind::Number, "2")), "{k:?}");
    assert_covers(text);
}

#[test]
fn tokens_are_plain_copyable_values() {
    let t = Token {
        kind: TokenKind::Null,
        start: 0,
        end: 4,
    };
    let u = t;
    assert_eq!(t, u);
}

#[test]
fn check_accepts_any_json_value() {
    for text in [
        r#"{"a":[1,2,{"b":null}]}"#,
        "[]",
        "1",
        "\"x\"",
        "  true  ",
        "{ }",
    ] {
        assert!(check(text).is_ok(), "{text}");
    }
}

#[test]
fn check_rejects_what_is_not_json() {
    for text in [
        "",
        "   ",
        "{\"a\":1,}",
        "{'a':1}",
        "[1 2]",
        "{\"a\":1} x",
        "hola",
    ] {
        let e = check(text).unwrap_err();
        assert!(e.line >= 1 && e.column >= 1, "{text}: {e:?}");
        assert!(!e.message.is_empty(), "{text}");
    }
}

#[test]
fn check_says_where_it_fails_counting_from_one() {
    let text = "{\n  \"a\": 1\n  \"b\": 2\n}";
    let e = check(text).unwrap_err();
    assert_eq!(e.line, 3);
    assert!(e.column >= 1);
    assert!(!e.message.contains("at line"), "{}", e.message);
    assert!(e.to_string().contains("line 3"), "{e}");
}

#[test]
fn pretty_indents_with_two_spaces() {
    let got = pretty(r#"{"a":[1,2,{"b":null}],"c":{},"d":[ ],"e":{ }}"#).unwrap();
    let want = "{\n  \"a\": [\n    1,\n    2,\n    {\n      \"b\": null\n    }\n  ],\n  \"c\": {},\n  \"d\": [],\n  \"e\": {}\n}";
    assert_eq!(got, want);
}

#[test]
fn pretty_survives_deep_nesting() {
    let text = format!("{}1{}", "[".repeat(100), "]".repeat(100));
    let got = pretty(&text).unwrap();
    assert!(got.lines().count() > 100);
    assert_eq!(compact(&got).unwrap(), text);
}

/// Only whitespace may change (FR-004, SC-008).
const BATTERY: &[&str] = &[
    r#"{"b":1,"a":2}"#,
    r#"{"a":1,"a":2}"#,
    "[1.0,1e5,1E+2,-0,12345678901234567890,0.1e-7]",
    r#"["a\"b","c\\d","\/","é","\n","é","😀","  spaced  "]"#,
    r#"{"z":{"y":[{"x":null},true,false]},"a":[[],{}]}"#,
];

#[test]
fn formatting_changes_only_whitespace() {
    for original in BATTERY {
        let value: serde_json::Value = serde_json::from_str(original).unwrap();
        for formatted in [pretty(original).unwrap(), compact(original).unwrap()] {
            assert_eq!(
                kinds(&formatted),
                kinds(original),
                "same tokens in the same order: {original}"
            );
            let again: serde_json::Value = serde_json::from_str(&formatted).unwrap();
            assert_eq!(again, value, "{original}");
        }
    }
}

#[test]
fn pretty_is_idempotent_and_compact_undoes_it() {
    for original in BATTERY {
        let p = pretty(original).unwrap();
        assert_eq!(pretty(&p).unwrap(), p, "{original}");
        assert_eq!(
            compact(&p).unwrap(),
            compact(original).unwrap(),
            "{original}"
        );
    }
}

#[test]
fn compact_is_one_line_without_spare_blanks() {
    let got = compact("{ \"a b\" : [ 1 , 2 ],\n \"c\" : \"x  y\" }").unwrap();
    assert_eq!(got, r#"{"a b":[1,2],"c":"x  y"}"#);
}

#[test]
fn what_is_not_json_is_left_alone() {
    for text in [
        "",
        "{\"a\":1,}",
        "{'a':1}",
        "[1 2]",
        "{\"a\":1} x",
        "nul",
        "hola",
        "<html>",
    ] {
        assert_eq!(pretty(text), None, "{text}");
        assert_eq!(compact(text), None, "{text}");
    }
}

#[test]
fn scalars_are_json_too() {
    assert_eq!(pretty("  42 ").as_deref(), Some("42"));
    assert_eq!(pretty("\"x\"").as_deref(), Some("\"x\""));
    assert_eq!(compact(" true ").as_deref(), Some("true"));
}

#[test]
fn a_big_document_is_not_quadratic() {
    let record = r#"{"id":1,"name":"Foo","ok":true,"x":1.5e3,"t":[1,null]},"#;
    let mut text = String::from("[");
    while text.len() < 8 * 1024 * 1024 {
        text.push_str(record);
    }
    text.push_str("0]");
    let started = std::time::Instant::now();
    let p = pretty(&text).expect("valid");
    assert!(p.len() > text.len());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
}

// --- very deep documents ---

fn nested(depth: usize) -> String {
    format!("{}1{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn the_checker_has_no_depth_limit_and_never_runs_out_of_stack() {
    // 200 000 levels would overflow a recursive parser.
    let text = nested(200_000);
    assert_eq!(check(&text), Ok(()));
    let covered: usize = tokens(&text).iter().map(|t| t.end - t.start).sum();
    assert_eq!(covered, text.len());
    // Compacting only drops blanks, so it stays linear however deep.
    assert_eq!(compact(&text), Some(text));
}

#[test]
fn pretty_gives_up_when_the_indentation_alone_would_be_huge() {
    // 16 KB of input, 128 MB of indentation: the text is left as it is.
    let text = nested(8_000);
    assert_eq!(check(&text), Ok(()));
    assert_eq!(pretty(&text), None);
    // Just below the limit it still works, and the result is the same text.
    let text = nested(1_000);
    let got = pretty(&text).expect("2 MB is fine");
    assert_eq!(compact(&got).unwrap(), text);
    assert!(got.len() < proxy_core::jsontext::MAX_PRETTY_BYTES);
}
