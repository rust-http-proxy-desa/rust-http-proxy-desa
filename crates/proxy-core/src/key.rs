//! Identity of a request (FR-015).

use std::fmt;

use sha2::{Digest, Sha256};

/// 64-character hexadecimal identity of a request: method + full URL + body.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestKey(String);

/// Hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Lower-cases only the scheme and the host of a URL; everything else is
/// kept as is (including the order of the query parameters).
pub fn normalize_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(host_end);
    format!(
        "{}://{}{}",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase(),
        tail
    )
}

impl RequestKey {
    /// Computes the key of a request. Headers never take part.
    pub fn compute(method: &str, url: &str, body: &[u8]) -> Self {
        Self::from_body_hash(method, url, &sha256_hex(body))
    }

    /// Computes the key of a request whose body was already hashed, so the
    /// body is hashed only once per request.
    pub fn from_body_hash(method: &str, url: &str, body_sha256: &str) -> Self {
        let input = format!(
            "{}\n{}\n{}",
            method.to_ascii_uppercase(),
            normalize_url(url),
            body_sha256
        );
        Self(sha256_hex(input.as_bytes()))
    }

    /// Parses an existing key, accepting only 64 lowercase hex characters.
    pub fn parse(s: &str) -> Option<Self> {
        let valid = s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| Self(s.to_string()))
    }

    /// The key as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RequestKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
