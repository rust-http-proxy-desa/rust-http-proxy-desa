//! Error type of the core.

use std::io;
use std::path::PathBuf;

/// Errors produced by the core library.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid set name `{0}`: use 1-64 characters from [A-Za-z0-9._-]")]
    InvalidSetName(String),
    #[error("set `{0}` does not exist")]
    SetNotFound(String),
    #[error("set `{0}` already exists")]
    SetExists(String),
    #[error("invalid response: {0}")]
    InvalidResponse(String),
    #[error("corrupt cache entry {}: {reason}", path.display())]
    Corrupt { path: PathBuf, reason: String },
    #[error("upstream request failed: {0}")]
    Upstream(String),
    /// The server presented a certificate that is not trusted.
    #[error("upstream certificate rejected: {0}")]
    UpstreamCertificate(String),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error(transparent)]
    Target(#[from] crate::targets::TargetError),
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, CoreError>;
