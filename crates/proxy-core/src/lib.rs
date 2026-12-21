//! Core of the caching HTTP proxy.
//!
//! This crate has no dependency on any GUI crate (constitution, principle III).

pub mod api;
pub mod commands;
pub mod config;
pub mod core;
pub mod cors;
pub mod engine;
pub mod error;
pub mod headers;
pub mod inspector;
pub mod jsontext;
pub mod key;
pub mod mode;
pub mod resend;
pub mod secrets;
pub mod server;
pub mod store;
pub mod targets;
pub mod tls;
pub mod upstream;

pub use crate::core::{Core, CoreHandle, SendError, StartError};
pub use config::ProxyConfig;
pub use error::{CoreError, Result};
pub use mode::Mode;
