//! How the settings page is divided: more columns when the window is wider,
//! so the page uses the screen instead of being a narrow, long strip. Pure
//! rules, so they are tested without a window.

/// A block of the settings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Targets,
    Sets,
    DataDir,
    Certificate,
    Endpoints,
}

/// Space between two columns.
pub const GAP: f32 = 16.0;

/// Width from which the page has two columns.
const TWO_COLUMNS_FROM: f32 = 900.0;
/// Width from which the page has three.
const THREE_COLUMNS_FROM: f32 = 1400.0;

/// How many columns fit in `width`. A width that makes no sense (zero,
/// negative, not a number) gets one.
pub fn columns_for(width: f32) -> usize {
    if width >= THREE_COLUMNS_FROM {
        3
    } else if width >= TWO_COLUMNS_FROM {
        2
    } else {
        1
    }
}

/// The cards of each column, in order. The destinations are the tallest card
/// and lead the first column; the others share the rest. No column is
/// ever empty and every card shows exactly once.
pub fn arrange(columns: usize) -> Vec<Vec<Card>> {
    match columns {
        0 | 1 => vec![vec![
            Card::Targets,
            Card::Sets,
            Card::DataDir,
            Card::Certificate,
            Card::Endpoints,
        ]],
        2 => vec![
            vec![Card::Targets, Card::Endpoints],
            vec![Card::Sets, Card::DataDir, Card::Certificate],
        ],
        _ => vec![
            vec![Card::Targets],
            vec![Card::Sets, Card::DataDir],
            vec![Card::Certificate, Card::Endpoints],
        ],
    }
}

/// Width of each column: the first (the destinations, with their form) gets
/// more than the others; with the `gap`s between them they fill `total`.
pub fn column_widths(total: f32, columns: usize, gap: f32) -> Vec<f32> {
    let weights: &[f32] = match columns {
        0 | 1 => &[1.0],
        2 => &[3.0, 2.0],
        _ => &[3.0, 2.0, 2.0],
    };
    let room = (total - gap * (weights.len() - 1) as f32).max(0.0);
    let sum: f32 = weights.iter().sum();
    weights.iter().map(|weight| room * weight / sum).collect()
}
