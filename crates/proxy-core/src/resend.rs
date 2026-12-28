//! Re-sending an edited request through the same engine as the app traffic.
//!
//! A resend is a request like any other: it goes through [`engine::handle_traced`],
//! so the active mode decides what happens to it (specs/003-json-body-editor,
//! FR-019). The only thing it inherits from the entry it was made from is the
//! certificate exception, and only for the same server (FR-023).

use std::sync::atomic::Ordering;
use std::sync::Arc;

use bytes::Bytes;
use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use hyper::Method;
use url::Url;

use crate::api::Event;
use crate::engine::{self, ProxyRequest, Shared};
use crate::headers;
use crate::targets::points_to_own_proxy;

/// Value shown instead of a secret in a `Debug` print (constitution, II).
const HIDDEN: &str = "<hidden>";

/// The body of a resend.
#[derive(Clone)]
pub enum ResendBody {
    /// The bytes of the original request, as they travelled: compressed if
    /// they were. Sent as they are (FR-022).
    Original(Bytes),
    /// The text the user typed, sent as UTF-8 without compression (FR-022).
    Edited(String),
}

impl std::fmt::Debug for ResendBody {
    /// Only the size: a body may hold tokens, and logs never show them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResendBody::Original(bytes) => write!(f, "Original(<{} bytes>)", bytes.len()),
            ResendBody::Edited(text) => write!(f, "Edited(<{} bytes>)", text.len()),
        }
    }
}

/// A request to send again, as the user left it.
#[derive(Clone)]
pub struct ResendRequest {
    /// The traffic entry it was made from.
    pub from: u64,
    pub method: String,
    pub url: String,
    /// In order, repetitions included.
    pub headers: Vec<(String, String)>,
    pub body: ResendBody,
}

impl std::fmt::Debug for ResendRequest {
    /// Secret header values are hidden (constitution, II).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(name, value)| {
                let value = if headers::is_forbidden(name) {
                    HIDDEN
                } else {
                    value.as_str()
                };
                (name.as_str(), value)
            })
            .collect();
        f.debug_struct("ResendRequest")
            .field("from", &self.from)
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body", &self.body)
            .finish()
    }
}

/// Why a resend was refused. Nothing was sent and no entry was made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResendError {
    /// Not a valid HTTP method, or `CONNECT`.
    #[error("the method is not a valid HTTP method (CONNECT is not allowed)")]
    MethodInvalid,
    #[error("the address is not a valid URL")]
    UrlInvalid,
    #[error("the address must start with http:// or https://")]
    UrlNotHttp,
    #[error("the address has no host")]
    UrlNoHost,
    #[error("the address must not contain a user or a password")]
    UrlHasCredentials,
    /// A client never sends `#…`, and it would give an identity no app could repeat.
    #[error("the address must not contain a fragment (#)")]
    UrlHasFragment,
    #[error("the address points to the proxy itself")]
    UrlPointsToProxy,
    /// The name of the header.
    #[error("the header `{0}` is not valid in HTTP")]
    HeaderInvalid(String),
}

/// What a request is made of once it is known to be valid.
struct Parts {
    method: Method,
    url: Url,
    headers: Vec<(HeaderName, HeaderValue)>,
}

fn parse(request: &ResendRequest) -> Result<Parts, ResendError> {
    // A method is case sensitive on the wire; nobody means `post` by `post`.
    let method = Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| ResendError::MethodInvalid)?;
    if method == Method::CONNECT {
        return Err(ResendError::MethodInvalid);
    }
    let url = Url::parse(&request.url).map_err(|e| match e {
        url::ParseError::EmptyHost => ResendError::UrlNoHost,
        _ => ResendError::UrlInvalid,
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ResendError::UrlNotHttp);
    }
    if url.host().is_none() {
        return Err(ResendError::UrlNoHost);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ResendError::UrlHasCredentials);
    }
    if url.fragment().is_some() {
        return Err(ResendError::UrlHasFragment);
    }
    let headers = request
        .headers
        .iter()
        .map(|(name, value)| {
            let invalid = || ResendError::HeaderInvalid(name.clone());
            let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?;
            let header_value = HeaderValue::from_bytes(value.as_bytes()).map_err(|_| invalid())?;
            Ok((header_name, header_value))
        })
        .collect::<Result<_, _>>()?;
    Ok(Parts {
        method,
        url,
        headers,
    })
}

/// Checks a request before it is sent (FR-021). `own_port` is the port the
/// proxy listens on. Unlike a target, the address may carry parameters.
pub fn validate(request: &ResendRequest, own_port: u16) -> Result<(), ResendError> {
    let parts = parse(request)?;
    if points_to_own_proxy(parts.url.as_str(), own_port) {
        return Err(ResendError::UrlPointsToProxy);
    }
    Ok(())
}

/// The request for the engine. With an edited body the old compression and
/// length are dropped: the text is sent as it is (FR-022).
pub(crate) fn proxy_request(
    request: &ResendRequest,
    verify_tls: bool,
    via_target: bool,
    set: String,
) -> Result<ProxyRequest, ResendError> {
    let parts = parse(request)?;
    let (headers, body) = match &request.body {
        ResendBody::Original(bytes) => (parts.headers, bytes.clone()),
        ResendBody::Edited(text) => {
            let kept = parts
                .headers
                .into_iter()
                .filter(|(name, _)| {
                    name != hyper::header::CONTENT_ENCODING && name != hyper::header::CONTENT_LENGTH
                })
                .collect();
            (kept, Bytes::from(text.clone().into_bytes()))
        }
    };
    let mut map = HeaderMap::with_capacity(headers.len());
    for (name, value) in headers {
        map.append(name, value);
    }
    Ok(ProxyRequest {
        method: parts.method,
        // The way a client writes it: lower-case server, no default port.
        url: parts.url.to_string(),
        headers: map,
        body,
        verify_tls,
        via_target,
        set,
        target: None,
    })
}

/// Whether two addresses are the same server: same scheme, host and port.
pub(crate) fn same_server(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (Url::parse(a), Url::parse(b)) else {
        return false;
    };
    a.scheme() == b.scheme()
        && a.host_str().is_some()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// Validates the request and, if it is valid, sends it in the background: the
/// core keeps answering commands while the server thinks. The result is a new
/// traffic entry followed by [`Event::Resent`]; a refusal is
/// [`Event::ResendRejected`] and nothing else.
pub(crate) fn start(shared: &Arc<Shared>, request: ResendRequest) {
    let own_port = shared.listen_port.load(Ordering::Relaxed);
    if let Err(error) = validate(&request, own_port) {
        shared.emitter.emit(Event::ResendRejected { error });
        return;
    }
    let set = shared.store.active_set();
    // The certificate exception belongs to a server, not to the user: only
    // the entry's own server inherits it (FR-023).
    let original = shared
        .inspector
        .get(request.from)
        .filter(|entry| same_server(&entry.url, &request.url));
    let (verify_tls, via_target) = original
        .as_ref()
        .map_or((true, false), |entry| (entry.verify_tls, entry.via_target));
    // So is the target, which only counts while its set is the active one.
    let target = original
        .and_then(|entry| entry.target)
        .filter(|target| target.set == set);
    let mut prepared = match proxy_request(&request, verify_tls, via_target, set) {
        Ok(prepared) => prepared,
        Err(error) => {
            shared.emitter.emit(Event::ResendRejected { error });
            return;
        }
    };
    prepared.target = target;
    let shared = Arc::clone(shared);
    let from = request.from;
    tokio::spawn(async move {
        let (_, id) = engine::handle_traced(&shared, prepared).await;
        shared.emitter.emit(Event::Resent { from, id });
    });
}
