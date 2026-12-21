//! CORS for browser apps served from a local origin that call the proxy
//! directly (spec 002, FR-014, contracts/proxy-behavior.md §4).
//!
//! It only applies to relative requests that carry exactly one `Origin` naming
//! this machine. Everything else is left alone.

use std::fmt;

use bytes::Bytes;
use hyper::header::HeaderMap;
use hyper::Method;
use url::{Host, Url};

use crate::engine::ProxyResponse;

/// How long a browser may reuse the answer to a preflight, in seconds.
const PREFLIGHT_MAX_AGE: &str = "600";

/// The `Origin` of a browser app served from this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOrigin(String);

impl LocalOrigin {
    /// Reads the `Origin` header. Returns `None` unless there is exactly one
    /// and it is `http` or `https` on `localhost`, `127.0.0.1` or `[::1]`
    /// (any port), with no path, query, fragment or user.
    pub fn parse(headers: &HeaderMap) -> Option<Self> {
        let mut values = headers.get_all("origin").iter();
        let value = values.next()?;
        if values.next().is_some() {
            return None;
        }
        Self::from_text(value.to_str().ok()?)
    }

    fn from_text(text: &str) -> Option<Self> {
        // A real `Origin` never ends in a slash; `Url` would add one itself.
        if text.ends_with('/') {
            return None;
        }
        let url = Url::parse(text).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        let host = match url.host()? {
            Host::Domain("localhost") => "localhost".to_string(),
            Host::Ipv4(ip) if ip.octets() == [127, 0, 0, 1] => ip.to_string(),
            Host::Ipv6(ip) if ip.is_loopback() && ip.to_string() == "::1" => "[::1]".to_string(),
            _ => return None,
        };
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        Some(Self(format!("{}://{host}{port}", url.scheme())))
    }
}

impl fmt::Display for LocalOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether the request is a CORS preflight: `OPTIONS` that asks which method
/// the real request will use.
pub fn is_preflight(method: &Method, headers: &HeaderMap) -> bool {
    method == Method::OPTIONS && headers.contains_key("access-control-request-method")
}

fn text_of(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name)?.to_str().ok().map(str::to_string)
}

/// The proxy's own answer to a preflight: the app may go ahead. Nothing is
/// asked of any server and nothing is stored.
pub fn preflight_response(origin: &LocalOrigin, request_headers: &HeaderMap) -> ProxyResponse {
    let mut headers = vec![(
        "access-control-allow-origin".to_string(),
        origin.to_string(),
    )];
    if let Some(method) = text_of(request_headers, "access-control-request-method") {
        headers.push(("access-control-allow-methods".to_string(), method));
    }
    if let Some(asked) = text_of(request_headers, "access-control-request-headers") {
        headers.push(("access-control-allow-headers".to_string(), asked));
    }
    headers.push((
        "access-control-max-age".to_string(),
        PREFLIGHT_MAX_AGE.to_string(),
    ));
    headers.push((
        "vary".to_string(),
        "Origin, Access-Control-Request-Method, Access-Control-Request-Headers".to_string(),
    ));
    ProxyResponse {
        status: 204,
        headers,
        body: Bytes::new(),
    }
}

/// Replaces whatever CORS headers the response had with the ones that let the
/// app at `origin` read it. Credentials are never allowed. Only the answer
/// being delivered changes; what is stored does not.
pub fn decorate(response: &mut ProxyResponse, origin: &LocalOrigin) {
    response
        .headers
        .retain(|(name, _)| !name.to_ascii_lowercase().starts_with("access-control-"));
    response.headers.push((
        "access-control-allow-origin".to_string(),
        origin.to_string(),
    ));
    response
        .headers
        .push(("access-control-expose-headers".to_string(), "*".to_string()));
    response
        .headers
        .push(("vary".to_string(), "Origin".to_string()));
}
