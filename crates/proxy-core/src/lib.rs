//! Core of the caching HTTP proxy.
//!
//! This crate has no dependency on any GUI crate (constitution, principle III).

pub mod api;
pub mod commands;
pub mod config;
pub mod core;
pub mod cors;
pub mod endpoints;
pub mod engine;
pub mod error;
pub mod headers;
pub mod inspector;
pub mod jsontext;
pub mod key;
pub mod location;
pub mod mock;
pub mod mode;
pub mod refresh;
pub mod resend;
pub mod secrets;
pub mod server;
pub mod simulation;
pub mod snippets;
pub mod store;
pub mod targets;
pub mod tls;
pub mod trust;
pub mod upstream;
pub mod version_rules;

pub use crate::core::{Core, CoreHandle, SendError, StartError};
pub use config::ProxyConfig;
pub use error::{CoreError, Result};
pub use mode::Mode;

/// Version of the app: the one of the release it was built from (see
/// `build.rs`), not necessarily the one written in `Cargo.toml`.
pub const VERSION: &str = env!("APP_VERSION");
