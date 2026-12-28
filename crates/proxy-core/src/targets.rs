//! Upstream targets: where relative requests are forwarded (spec 002).
//!
//! A target maps a path prefix to the address of a real server. Targets belong
//! to a cache set and are stored in its `targets.json`
//! (see contracts/targets-format.md).

use serde::{Deserialize, Serialize};
use url::{Host, Url};

/// Prefix that covers every path.
pub const ROOT_PREFIX: &str = "/";

fn default_prefix() -> String {
    ROOT_PREFIX.to_string()
}

fn default_verify_tls() -> bool {
    true
}

/// Where the requests whose path starts with `prefix` are sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Path prefix; identifies the target inside its set.
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// Full address of the real server: `http(s)://host[:port][/base-path]`.
    pub address: String,
    /// Whether the certificate of the server is verified (`https` only).
    #[serde(default = "default_verify_tls")]
    pub verify_tls: bool,
}

/// Why a target was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    #[error("the address is not a valid URL")]
    AddressInvalid,
    #[error("the address must start with http:// or https://")]
    AddressNotHttp,
    #[error("the address has no host")]
    AddressNoHost,
    #[error("the address must not contain a user or password")]
    AddressHasCredentials,
    #[error("the address must not contain a query or a fragment")]
    AddressHasQueryOrFragment,
    #[error("the address points to the proxy itself")]
    AddressPointsToProxy,
    #[error("the prefix must start with `/` and contain no spaces, `?`, `#` or `//`")]
    PrefixInvalid,
    #[error("another target of this set already uses the prefix `{0}`")]
    PrefixDuplicated(String),
    #[error("there is no target with the prefix `{0}`")]
    NotFound(String),
}

/// Whether `url` names a loopback or unspecified host on `own_port`, i.e. the
/// proxy itself. The scheme does not matter: the port is what identifies it.
fn names_own_proxy(url: &Url, own_port: u16) -> bool {
    if url.port_or_known_default() != Some(own_port) {
        return false;
    }
    match url.host() {
        Some(Host::Domain(domain)) => {
            let domain = domain.to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        None => false,
    }
}

/// Whether the URL points to the proxy listening on `port` (loop guard).
pub fn points_to_own_proxy(url: &str, port: u16) -> bool {
    Url::parse(url).is_ok_and(|url| names_own_proxy(&url, port))
}

/// Validates an address and returns its normalized text and parsed form.
fn normalize_address(raw: &str) -> Result<(String, Url), TargetError> {
    let url = Url::parse(raw.trim()).map_err(|e| match e {
        url::ParseError::EmptyHost => TargetError::AddressNoHost,
        _ => TargetError::AddressInvalid,
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(TargetError::AddressNotHttp);
    }
    if url.host().is_none() {
        return Err(TargetError::AddressNoHost);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(TargetError::AddressHasCredentials);
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(TargetError::AddressHasQueryOrFragment);
    }
    // `Url` already lower-cases scheme and host and drops the default port.
    let text = url.as_str().trim_end_matches('/').to_string();
    Ok((text, url))
}

/// Validates a prefix and removes its trailing slash (except for `/`).
fn normalize_prefix(raw: &str) -> Result<String, TargetError> {
    let forbidden = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#');
    if !raw.starts_with('/') || raw.contains("//") || raw.chars().any(forbidden) {
        return Err(TargetError::PrefixInvalid);
    }
    if raw.len() > 1 {
        Ok(raw.trim_end_matches('/').to_string())
    } else {
        Ok(raw.to_string())
    }
}

impl Target {
    /// Validates the target and returns it in canonical form.
    ///
    /// `own_port` is the port the proxy listens on; when it is known, an
    /// address that points to the proxy itself is rejected. Uniqueness of the
    /// prefix inside a set is checked by the caller, which sees the whole list.
    pub fn normalize(&self, own_port: Option<u16>) -> Result<Target, TargetError> {
        let (address, url) = normalize_address(&self.address)?;
        if own_port.is_some_and(|port| names_own_proxy(&url, port)) {
            return Err(TargetError::AddressPointsToProxy);
        }
        let prefix = normalize_prefix(&self.prefix)?;
        Ok(Target {
            prefix,
            address,
            // The option only applies to https; plain http has nothing to verify.
            verify_tls: self.verify_tls || url.scheme() == "http",
        })
    }
}

/// The target chosen for a request and the real address to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// Real address: `address` + rest of the path + query, as a classic client
    /// would have sent it. It identifies the request in the cache.
    pub url: String,
    /// Whether the certificate of the server is verified.
    pub verify_tls: bool,
    /// Prefix of the target chosen; it identifies it inside its set.
    pub prefix: String,
}

/// Whether `prefix` covers `path`: it is `/`, equals the path, or the path
/// continues with a `/` right after it (so `/api` covers `/api/x`, not `/apiv2`).
fn prefix_matches(prefix: &str, path: &str) -> bool {
    prefix == ROOT_PREFIX
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether the address has a base path (anything after the host and port).
fn has_base_path(address: &str) -> bool {
    address
        .split_once("://")
        .is_some_and(|(_, rest)| rest.contains('/'))
}

/// Chooses the target for `path_and_query` (as received, e.g. `/api/x?a=1`)
/// and composes the real address. The path is compared byte by byte and never
/// normalized; the query is kept exactly as received.
///
/// `targets` must be in canonical form (see [`Target::normalize`]).
pub fn resolve(targets: &[Target], path_and_query: &str) -> Option<Resolved> {
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_and_query, None),
    };
    // The longest prefix wins. Prefixes are unique inside a set, so there are
    // no ties and the order of the list does not matter.
    let target = targets
        .iter()
        .filter(|target| prefix_matches(&target.prefix, path))
        .max_by_key(|target| target.prefix.len())?;
    let rest = if target.prefix == ROOT_PREFIX {
        path
    } else {
        &path[target.prefix.len()..]
    };
    let mut url = format!("{}{rest}", target.address);
    if rest.is_empty() && !has_base_path(&target.address) {
        url.push('/');
    }
    if let Some(query) = query {
        url.push('?');
        url.push_str(query);
    }
    Some(Resolved {
        url,
        verify_tls: target.verify_tls,
        prefix: target.prefix.clone(),
    })
}
