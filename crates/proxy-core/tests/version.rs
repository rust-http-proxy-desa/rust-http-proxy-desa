//! Which version the app says it is: the one of the published release, not
//! the one written in `Cargo.toml`.

use proxy_core::version_rules::{choose, clean};

#[test]
fn a_release_tag_loses_its_leading_v() {
    assert_eq!(clean("v0.1.9").as_deref(), Some("0.1.9"));
    assert_eq!(clean("0.1.9").as_deref(), Some("0.1.9"));
    assert_eq!(clean("v10.20.30").as_deref(), Some("10.20.30"));
}

#[test]
fn what_git_says_after_the_tag_is_kept_whole() {
    // Three commits after v0.1.9: the app says so instead of claiming 0.1.9.
    assert_eq!(
        clean("v0.1.9-3-g565e087").as_deref(),
        Some("0.1.9-3-g565e087")
    );
}

#[test]
fn only_a_v_before_a_digit_is_dropped() {
    assert_eq!(clean("dev-565e087").as_deref(), Some("dev-565e087"));
    assert_eq!(clean("vnext").as_deref(), Some("vnext"));
    assert_eq!(clean("v").as_deref(), Some("v"));
}

#[test]
fn blanks_and_line_ends_are_not_a_version() {
    assert_eq!(clean(""), None);
    assert_eq!(clean("   \n"), None);
    assert_eq!(clean("  v0.1.9\n").as_deref(), Some("0.1.9"));
}

#[test]
fn the_first_usable_source_wins() {
    let from_env = Some("v0.1.9".to_string());
    let from_git = Some("v0.1.8-2-gabcdef0".to_string());
    assert_eq!(choose(&[from_env, from_git], "0.1.0"), "0.1.9");
}

#[test]
fn an_empty_source_is_skipped_not_taken() {
    // CI exports the variable even when there is nothing to say.
    let empty_env = Some(String::new());
    let from_git = Some("v0.1.8-2-gabcdef0".to_string());
    assert_eq!(choose(&[empty_env, from_git], "0.1.0"), "0.1.8-2-gabcdef0");
}

#[test]
fn with_no_source_the_version_of_cargo_is_used() {
    assert_eq!(choose(&[None, None], "0.1.0"), "0.1.0");
    assert_eq!(choose(&[Some(" ".into()), None], "0.1.0"), "0.1.0");
}

#[test]
fn the_version_the_app_was_built_with_is_never_empty() {
    assert!(!proxy_core::VERSION.trim().is_empty());
}
