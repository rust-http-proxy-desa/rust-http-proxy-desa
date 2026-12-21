//! Desktop interface of the caching proxy.
//!
//! The logic that decides what to show lives in [`state`] and has no
//! dependency on a window, so it can be tested without a display.

pub mod app;
pub mod editor;
pub mod graphics;
pub mod report;
pub mod state;
pub mod targets_form;
pub mod theme;
pub mod views;
