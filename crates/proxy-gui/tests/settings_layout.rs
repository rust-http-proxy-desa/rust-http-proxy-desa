//! How the settings page is divided: more columns when the window is wider,
//! so it uses the screen instead of being a narrow, long strip.

use proxy_gui::settings_layout::{arrange, column_widths, columns_for, Card, GAP};

#[test]
fn a_narrow_window_has_one_column() {
    assert_eq!(columns_for(300.0), 1);
    assert_eq!(columns_for(899.0), 1);
}

#[test]
fn a_wider_window_has_two_and_a_wide_one_has_three() {
    assert_eq!(columns_for(900.0), 2);
    assert_eq!(columns_for(1399.0), 2);
    assert_eq!(columns_for(1400.0), 3);
    assert_eq!(columns_for(3840.0), 3);
}

#[test]
fn a_nonsense_width_still_gives_a_column() {
    assert_eq!(columns_for(0.0), 1);
    assert_eq!(columns_for(-5.0), 1);
    assert_eq!(columns_for(f32::NAN), 1);
}

#[test]
fn the_cards_are_spread_in_order_over_the_columns() {
    assert_eq!(
        arrange(1),
        vec![vec![
            Card::Targets,
            Card::Sets,
            Card::DataDir,
            Card::Certificate,
            Card::Endpoints
        ]]
    );
    assert_eq!(
        arrange(2),
        vec![
            vec![Card::Targets, Card::Endpoints],
            vec![Card::Sets, Card::DataDir, Card::Certificate]
        ]
    );
    assert_eq!(
        arrange(3),
        vec![
            vec![Card::Targets],
            vec![Card::Sets, Card::DataDir],
            vec![Card::Certificate, Card::Endpoints]
        ]
    );
}

#[test]
fn every_card_shows_exactly_once_however_many_columns() {
    for columns in 0..=5 {
        let mut shown: Vec<Card> = arrange(columns).into_iter().flatten().collect();
        shown.sort_by_key(|card| *card as u8);
        assert_eq!(
            shown,
            vec![
                Card::Targets,
                Card::Sets,
                Card::DataDir,
                Card::Certificate,
                Card::Endpoints
            ],
            "{columns} columns"
        );
    }
}

#[test]
fn no_column_is_left_empty() {
    for columns in 0..=5 {
        assert!(arrange(columns).iter().all(|column| !column.is_empty()));
    }
}

#[test]
fn the_columns_and_the_gaps_between_them_fill_the_width() {
    for (total, columns) in [
        (500.0, 1),
        (1000.0, 2),
        (1200.0, 2),
        (1600.0, 3),
        (2400.0, 3),
    ] {
        let widths = column_widths(total, columns, GAP);
        assert_eq!(widths.len(), columns);
        let used: f32 = widths.iter().sum::<f32>() + GAP * (columns - 1) as f32;
        assert!((used - total).abs() < 0.01, "{columns} in {total}: {used}");
    }
}

#[test]
fn the_destinations_column_is_the_widest() {
    for columns in [2, 3] {
        let widths = column_widths(1800.0, columns, GAP);
        assert!(
            widths[1..].iter().all(|w| widths[0] > *w),
            "{columns}: {widths:?}"
        );
    }
}

#[test]
fn a_single_column_takes_all_the_width() {
    assert_eq!(column_widths(640.0, 1, GAP), vec![640.0]);
}

#[test]
fn a_width_too_small_for_the_gaps_never_gives_a_negative_column() {
    for width in column_widths(10.0, 3, GAP) {
        assert!(width >= 0.0);
    }
}
