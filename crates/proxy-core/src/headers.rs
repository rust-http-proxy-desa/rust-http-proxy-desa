//! Header filtering (constitution, principle II).

use hyper::header::HeaderMap;

/// Headers that MUST never be stored or served from the cache.
const FORBIDDEN: [&str; 5] = [
    "set-cookie",
    "set-cookie2",
    "cookie",
    "authorization",
    "proxy-authorization",
];

/// Header the proxy adds to the responses it serves; it is never part of an
/// edited response.
const INTERNAL: [&str; 1] = ["x-proxy-cache"];

/// Hop-by-hop headers plus `content-length`, which is recomputed on every
/// response so that edited bodies stay consistent.
const NOT_STORED: [&str; 10] = [
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authenticate",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
    "host",
];

/// Whether the header carries a session secret and must never be cached.
pub fn is_forbidden(name: &str) -> bool {
    FORBIDDEN.iter().any(|f| f.eq_ignore_ascii_case(name))
}

/// Whether the header is added by the proxy when it serves a response, so it
/// must never be stored in an edition.
pub fn is_internal(name: &str) -> bool {
    INTERNAL.iter().any(|h| h.eq_ignore_ascii_case(name))
}

/// Drops the `Content-Encoding` header, for a body that is sent or stored
/// uncompressed. Everything else keeps its order.
pub fn without_encoding<I>(headers: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (String, String)>,
{
    headers
        .into_iter()
        .filter(|(name, _)| !name.eq_ignore_ascii_case("content-encoding"))
        .collect()
}

/// Whether the header must not be forwarded from a client to the upstream
/// or from the upstream to the client.
pub fn is_hop_by_hop(name: &str) -> bool {
    NOT_STORED.iter().any(|h| h.eq_ignore_ascii_case(name))
}

/// Keeps only the headers that may be stored in the cache.
pub fn filter_response_headers<I>(headers: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (String, String)>,
{
    headers
        .into_iter()
        .filter(|(name, _)| !is_forbidden(name) && !is_hop_by_hop(name))
        .collect()
}

/// Whether a request carries credentials; its response must not be cached.
pub fn request_has_credentials(headers: &HeaderMap) -> bool {
    ["cookie", "authorization", "proxy-authorization"]
        .iter()
        .any(|name| headers.contains_key(*name))
}
