//! Colours that carry meaning must keep meaning the same thing.

use proxy_gui::theme::{method_color, status_color, ACCENT, DANGER, SUCCESS, WARNING};

#[test]
fn each_class_of_status_has_its_own_colour() {
    assert_eq!(status_color(Some(200)), SUCCESS);
    assert_eq!(status_color(Some(204)), SUCCESS);
    assert_eq!(status_color(Some(302)), ACCENT);
    assert_eq!(status_color(Some(404)), WARNING);
    assert_eq!(status_color(Some(508)), DANGER);
    assert_eq!(status_color(Some(502)), DANGER);
}

#[test]
fn a_missing_or_odd_status_is_neutral() {
    let neutral = status_color(None);
    for odd in [Some(0), Some(100), Some(199), Some(600)] {
        assert_eq!(status_color(odd), neutral);
    }
    for known in [SUCCESS, ACCENT, WARNING, DANGER] {
        assert_ne!(neutral, known);
    }
}

#[test]
fn each_kind_of_method_has_its_own_colour() {
    assert_eq!(method_color("GET"), ACCENT);
    assert_eq!(method_color("POST"), SUCCESS);
    assert_eq!(method_color("PUT"), WARNING);
    assert_eq!(method_color("PATCH"), WARNING);
    assert_eq!(method_color("DELETE"), DANGER);
    // A reader tells reading, creating and removing apart by colour.
    let colours = [
        method_color("GET"),
        method_color("POST"),
        method_color("PUT"),
        method_color("DELETE"),
    ];
    for (i, a) in colours.iter().enumerate() {
        for b in &colours[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn the_method_colour_ignores_case_and_an_odd_method_is_neutral() {
    assert_eq!(method_color("get"), method_color("GET"));
    let neutral = method_color("PROPFIND");
    assert_eq!(method_color("OPTIONS"), neutral);
    for known in [ACCENT, SUCCESS, WARNING, DANGER] {
        assert_ne!(neutral, known);
    }
}
