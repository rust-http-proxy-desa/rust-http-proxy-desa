//! On-disk representation of a stored response (see contracts/cache-format.md).

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};
use crate::headers;
use crate::key::RequestKey;

/// Only schema version understood by this build.
pub const SCHEMA_VERSION: u32 = 1;

/// How the body is encoded in the JSON file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BodyEncoding {
    Utf8,
    Base64,
}

/// The request that produced a response; no headers and no body are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestInfo {
    pub method: String,
    pub url: String,
    pub body_sha256: String,
}

/// The stored part of an HTTP response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseData {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub body_encoding: BodyEncoding,
}

impl ResponseData {
    /// Builds the stored form from raw parts, choosing UTF-8 when possible.
    pub fn from_parts(status: u16, headers: Vec<(String, String)>, body: &[u8]) -> Self {
        let (body, body_encoding) = match std::str::from_utf8(body) {
            Ok(text) => (text.to_string(), BodyEncoding::Utf8),
            Err(_) => (
                base64::engine::general_purpose::STANDARD.encode(body),
                BodyEncoding::Base64,
            ),
        };
        Self {
            status,
            headers,
            body,
            body_encoding,
        }
    }

    /// Decodes the body to raw bytes.
    pub fn body_bytes(&self) -> Result<Vec<u8>> {
        match self.body_encoding {
            BodyEncoding::Utf8 => Ok(self.body.clone().into_bytes()),
            BodyEncoding::Base64 => base64::engine::general_purpose::STANDARD
                .decode(&self.body)
                .map_err(|e| CoreError::InvalidResponse(format!("body is not valid base64: {e}"))),
        }
    }
}

/// The last attempt to refresh a good recording got an error from the server.
/// It never holds anything of that answer but its status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshFailure {
    /// Status of the error (400-599).
    pub status: u16,
    /// When it happened, RFC 3339 in UTC.
    pub at: String,
}

/// A recorded response, or an edited one when `edited_at` is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredResponse {
    pub schema_version: u32,
    pub key: String,
    pub request: RequestInfo,
    pub response: ResponseData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<String>,
    #[serde(default)]
    pub url_warning: bool,
    /// Only on recordings; absent from the file when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_failure: Option<RefreshFailure>,
}

impl StoredResponse {
    /// Checks every rule of the data model; used when reading and writing.
    pub fn validate(&self) -> Result<()> {
        let invalid = |msg: String| Err(CoreError::InvalidResponse(msg));
        if self.schema_version != SCHEMA_VERSION {
            return invalid(format!(
                "unsupported schema_version {}",
                self.schema_version
            ));
        }
        if RequestKey::parse(&self.key).is_none() {
            return invalid("key must be 64 lowercase hex characters".to_string());
        }
        if !(100..=599).contains(&self.response.status) {
            return invalid(format!(
                "status {} is outside 100-599",
                self.response.status
            ));
        }
        if let Some((name, _)) = self
            .response
            .headers
            .iter()
            .find(|(name, _)| headers::is_forbidden(name))
        {
            return invalid(format!("header `{name}` must not be stored"));
        }
        self.response.body_bytes()?;
        Ok(())
    }
}
