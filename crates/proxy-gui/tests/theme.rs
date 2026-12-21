//! Colours that carry meaning must keep meaning the same thing.

use proxy_gui::theme::{status_color, ACCENT, DANGER, SUCCESS, WARNING};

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
