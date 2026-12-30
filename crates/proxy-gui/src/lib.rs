//! Desktop interface of the caching proxy.
//!
//! The logic that decides what to show lives in [`state`] and has no
//! dependency on a window, so it can be tested without a display.

/// Version of the app, as the status bar shows it.
pub const VERSION: &str = proxy_core::VERSION;

pub mod app;
pub mod body_edit;
pub mod body_text;
pub mod ca_trust;
pub mod editor;
pub mod exchange_edit;
pub mod graphics;
pub mod json_style;
pub mod mock_edit;
pub mod report;
pub mod saved_note;
pub mod settings_layout;
pub mod simulation_form;
pub mod snippet_text;
pub mod state;
pub mod targets_form;
pub mod theme;
pub mod tree;
pub mod views;
