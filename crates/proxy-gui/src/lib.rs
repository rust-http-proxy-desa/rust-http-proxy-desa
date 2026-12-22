//! Desktop interface of the caching proxy.
//!
//! The logic that decides what to show lives in [`state`] and has no
//! dependency on a window, so it can be tested without a display.

pub mod app;
pub mod body_text;
pub mod editor;
pub mod exchange_edit;
pub mod graphics;
pub mod json_style;
pub mod report;
pub mod saved_note;
pub mod state;
pub mod targets_form;
pub mod theme;
pub mod tree;
pub mod views;
