//! Decision logic: what to do with each request according to the mode.
//! See contracts/proxy-behavior.md.

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::sync::RwLock;

use bytes::Bytes;
use hyper::header::HeaderMap;
use hyper::Method;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::api::{Emitter, Event, NotStoredReason, SaveOutcome, Source, TrafficEntry, WarningKind};
use crate::error::CoreError;
use crate::headers;
use crate::inspector::{Exchange, Inspector, Message};
use crate::key::{sha256_hex, RequestKey};
use crate::mode::Mode;
use crate::secrets;
use crate::store::{Kind, RequestInfo, ResponseData, Store, StoredResponse, SCHEMA_VERSION};
use crate::tls::LocalCa;
use crate::trust::{Platform, Runner};
use crate::upstream::{Upstream, UpstreamResponse};

/// Header telling the client where a response came from.
pub const CACHE_HEADER: &str = "x-proxy-cache";

/// A request received by the proxy.
#[derive(Debug, Clone)]
pub struct ProxyRequest {
    pub method: Method,
    /// Absolute URL (`http://host/path?query`).
    pub url: String,
    pub headers: HeaderMap,
    pub body: Bytes,
    /// Whether the certificate of the server is verified (`false` only for a
    /// target the user marked as "do not verify the certificate").
    pub verify_tls: bool,
    /// Whether the request was completed with a target, so errors can point
    /// the user to the target's options.
    pub via_target: bool,
}

/// The response the proxy gives back.
#[derive(Debug, Clone)]
pub struct ProxyResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

/// State shared by every connection.
pub(crate) struct Shared {
    pub mode: RwLock<Mode>,
    pub store: Store,
    pub upstream: Upstream,
    pub ca: Arc<LocalCa>,
    pub max_body_bytes: usize,
    pub emitter: Emitter,
    /// Recent requests and responses, in memory only.
    pub inspector: Inspector,
    pub next_id: AtomicU64,
    /// Port the listener is bound to (`0` until it is bound).
    pub listen_port: AtomicU16,
    /// Runs the commands that ask the system about the CA.
    pub trust_runner: Arc<dyn Runner>,
    pub trust_platform: Platform,
    /// Whether an install or a removal is running: only one at a time.
    pub trust_busy: AtomicBool,
}

impl Shared {
    pub(crate) fn mode(&self) -> Mode {
        *self.mode.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn set_mode(&self, mode: Mode) {
        *self.mode.write().unwrap_or_else(|e| e.into_inner()) = mode;
    }
}

pub(crate) fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| String::from("1970-01-01T00:00:00Z"))
}

fn message_response(status: u16, cache_tag: &str, message: &str) -> ProxyResponse {
    ProxyResponse {
        status,
        headers: vec![
            (
                "content-type".to_string(),
                "text/plain; charset=utf-8".to_string(),
            ),
            (CACHE_HEADER.to_string(), cache_tag.to_string()),
        ],
        body: Bytes::from(message.to_string()),
    }
}

/// `404` for a relative request that no target of `set` covers (FR-005).
pub(crate) fn no_target_response(set: &str) -> ProxyResponse {
    message_response(
        404,
        "NO-TARGET",
        &format!(
            "proxy: no target of the set `{set}` matches this path; add one in the Targets panel of the app"
        ),
    )
}

/// `508` when a target points to the proxy itself.
pub(crate) fn loop_response() -> ProxyResponse {
    message_response(
        508,
        "ERROR",
        "proxy: the target for this path points to the proxy itself",
    )
}

/// Keeps the exchange of a traffic entry in the inspector. It must be called
/// before the entry is emitted, so a client that sees the entry can ask for it.
fn inspect(
    shared: &Shared,
    entry: &TrafficEntry,
    request: Message,
    response: &ProxyResponse,
    origin: Origin,
) {
    shared.inspector.record(Exchange {
        id: entry.id,
        method: entry.method.clone(),
        url: entry.url.clone(),
        mode: entry.mode,
        source: entry.source,
        key: entry.key.clone(),
        at: entry.at.clone(),
        status: response.status,
        request,
        response: Message::from_response(&response.headers, &response.body),
        request_sha256: origin.body_sha256,
        verify_tls: origin.verify_tls,
        via_target: origin.via_target,
        save: entry.save,
    });
}

/// What the inspector remembers about how a request arrived.
struct Origin {
    body_sha256: String,
    verify_tls: bool,
    via_target: bool,
}

/// Emits the traffic entry of a request the proxy answered by itself, without
/// going through the engine (no target, loop). Its body was not read.
pub(crate) fn emit_local_error(
    shared: &Shared,
    method: &Method,
    url: &str,
    headers: &HeaderMap,
    response: &ProxyResponse,
) {
    let entry = TrafficEntry {
        id: shared.next_id.fetch_add(1, Ordering::Relaxed),
        method: method.to_string(),
        url: url.to_string(),
        status: Some(response.status),
        source: Source::Error,
        mode: shared.mode(),
        key: None,
        url_warning: false,
        at: now(),
        save: SaveOutcome::NotRecording,
    };
    // The body was not read, and only relative requests get here, so a target
    // was looked for.
    inspect(
        shared,
        &entry,
        Message::from_request(headers, &Bytes::new()),
        response,
        Origin {
            body_sha256: sha256_hex(b""),
            verify_tls: true,
            via_target: true,
        },
    );
    shared.emitter.emit(Event::Traffic(entry));
}

fn from_upstream(response: UpstreamResponse) -> ProxyResponse {
    ProxyResponse {
        status: response.status,
        headers: response
            .headers
            .into_iter()
            .filter(|(name, _)| !headers::is_hop_by_hop(name))
            .collect(),
        body: response.body,
    }
}

fn from_stored(stored: &StoredResponse, tag: &str) -> Result<ProxyResponse, CoreError> {
    let mut response_headers = headers::filter_response_headers(stored.response.headers.clone());
    response_headers.push((CACHE_HEADER.to_string(), tag.to_string()));
    Ok(ProxyResponse {
        status: stored.response.status,
        headers: response_headers,
        body: Bytes::from(stored.response.body_bytes()?),
    })
}

/// Handles one request and emits its traffic entry.
pub(crate) async fn handle(shared: &Shared, request: ProxyRequest) -> ProxyResponse {
    handle_traced(shared, request).await.0
}

/// Like [`handle`], and also says the number of the traffic entry it emitted.
pub(crate) async fn handle_traced(shared: &Shared, request: ProxyRequest) -> (ProxyResponse, u64) {
    let mode = shared.mode();
    // The body is hashed once: the key, the stored response and the inspector
    // all use the same hash.
    let body_sha256 = sha256_hex(&request.body);
    let key = RequestKey::from_body_hash(request.method.as_str(), &request.url, &body_sha256);
    let url_warning = secrets::url_looks_secret(&request.url);
    let (response, source, save) =
        resolve(shared, mode, &request, &key, &body_sha256, url_warning).await;
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let entry = TrafficEntry {
        id,
        method: request.method.to_string(),
        url: request.url.clone(),
        status: Some(response.status),
        source,
        mode,
        key: Some(key.to_string()),
        url_warning,
        at: now(),
        save,
    };
    inspect(
        shared,
        &entry,
        Message::from_request(&request.headers, &request.body),
        &response,
        Origin {
            body_sha256,
            verify_tls: request.verify_tls,
            via_target: request.via_target,
        },
    );
    shared.emitter.emit(Event::Traffic(entry));
    (response, id)
}

async fn resolve(
    shared: &Shared,
    mode: Mode,
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    url_warning: bool,
) -> (ProxyResponse, Source, SaveOutcome) {
    match mode {
        Mode::Record => record(shared, request, key, body_sha256, url_warning).await,
        Mode::ReplayOnly => not_recording(replay(shared, key)),
        Mode::CacheFallback => not_recording(fallback(shared, request, key).await),
        Mode::Passthrough => not_recording(forward(shared, request).await),
    }
}

/// The answer of a mode that never writes to the cache.
fn not_recording(
    (response, source): (ProxyResponse, Source),
) -> (ProxyResponse, Source, SaveOutcome) {
    (response, source, SaveOutcome::NotRecording)
}

async fn send_upstream(
    shared: &Shared,
    request: &ProxyRequest,
) -> Result<UpstreamResponse, CoreError> {
    shared
        .upstream
        .send(
            &request.method,
            &request.url,
            &request.headers,
            request.body.clone(),
            request.verify_tls,
        )
        .await
}

/// `host:port` of a URL, for messages.
fn server_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
        .unwrap_or_else(|| url.to_string())
}

fn network_error(
    shared: &Shared,
    request: &ProxyRequest,
    error: &CoreError,
) -> (ProxyResponse, Source) {
    if let (true, CoreError::UpstreamCertificate(_)) = (request.via_target, error) {
        let server = server_of(&request.url);
        shared.emitter.warn(
            WarningKind::UpstreamCertificateRejected,
            format!("the certificate of {server} is not trusted: {error}"),
        );
        return (
            message_response(
                502,
                "ERROR",
                &format!(
                    "proxy: the certificate of {server} is not trusted; to allow it, edit the target and turn off the certificate check"
                ),
            ),
            Source::Error,
        );
    }
    (
        message_response(
            502,
            "ERROR",
            &format!("proxy: network request failed: {error}"),
        ),
        Source::Error,
    )
}

async fn forward(shared: &Shared, request: &ProxyRequest) -> (ProxyResponse, Source) {
    match send_upstream(shared, request).await {
        Ok(response) => (from_upstream(response), Source::Network),
        Err(e) => network_error(shared, request, &e),
    }
}

async fn fallback(
    shared: &Shared,
    request: &ProxyRequest,
    key: &RequestKey,
) -> (ProxyResponse, Source) {
    match send_upstream(shared, request).await {
        Ok(response) => (from_upstream(response), Source::Network),
        Err(error) => match served_from_cache(shared, key) {
            Some(served) => served,
            None => network_error(shared, request, &error),
        },
    }
}

async fn record(
    shared: &Shared,
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    url_warning: bool,
) -> (ProxyResponse, Source, SaveOutcome) {
    // An edit or a recording answers without touching the network (spec 004,
    // FR-005). A file that cannot be read counts as missing, as in the other
    // modes, and the server's answer replaces it below.
    if let Some((response, source)) = served_from_cache(shared, key) {
        return (response, source, SaveOutcome::AlreadyStored);
    }
    let upstream = match send_upstream(shared, request).await {
        Ok(response) => response,
        Err(e) => {
            let (response, source) = network_error(shared, request, &e);
            let save = SaveOutcome::NotStored(NotStoredReason::NoResponse);
            return (response, source, save);
        }
    };
    // Whatever the request carried, its response is stored: the file keeps only
    // the identity of the request (method, URL, body hash) and the permitted
    // headers of the response, never a credential (constitution, principle II).
    let save = if upstream.body.len() > shared.max_body_bytes {
        shared.emitter.warn(
            WarningKind::BodyTooLarge,
            format!(
                "response of {} is larger than the limit and was not stored",
                request.url
            ),
        );
        SaveOutcome::NotStored(NotStoredReason::TooLarge)
    } else if let Err(e) = store_response(shared, request, key, body_sha256, &upstream, url_warning)
    {
        shared.emitter.warn(
            WarningKind::CommandFailed,
            format!("could not store response: {e}"),
        );
        SaveOutcome::NotStored(NotStoredReason::WriteFailed)
    } else {
        if url_warning {
            let names = secrets::secret_parameter_names(&request.url).join(", ");
            shared.emitter.warn(
                WarningKind::UrlLooksSecret,
                format!(
                    "{} was stored with parameters that look like secrets: {names}",
                    request.url
                ),
            );
        }
        SaveOutcome::Stored
    };
    (from_upstream(upstream), Source::Network, save)
}

fn store_response(
    shared: &Shared,
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    upstream: &UpstreamResponse,
    url_warning: bool,
) -> Result<(), CoreError> {
    let stored = StoredResponse {
        schema_version: SCHEMA_VERSION,
        key: key.to_string(),
        request: RequestInfo {
            method: request.method.to_string(),
            url: request.url.clone(),
            body_sha256: body_sha256.to_string(),
        },
        response: ResponseData::from_parts(
            upstream.status,
            headers::filter_response_headers(upstream.headers.clone()),
            &upstream.body,
        ),
        recorded_at: Some(now()),
        edited_at: None,
        url_warning,
    };
    shared
        .store
        .write(&shared.store.active_set(), Kind::Recorded, &stored)
}

/// Looks the request up in the active set: an edit wins over the recording.
/// Files are read on every request, so edits made by hand are seen at once.
fn lookup(shared: &Shared, key: &RequestKey) -> Option<(StoredResponse, Source)> {
    let set = shared.store.active_set();
    for (kind, source) in [
        (Kind::Edited, Source::Override),
        (Kind::Recorded, Source::Cache),
    ] {
        match shared.store.read(&set, kind, key) {
            Ok(Some(stored)) => return Some((stored, source)),
            Ok(None) => {}
            Err(e) => shared
                .emitter
                .warn(WarningKind::CorruptEntry, e.to_string()),
        }
    }
    None
}

/// A stored response ready to be served, if there is one.
fn served_from_cache(shared: &Shared, key: &RequestKey) -> Option<(ProxyResponse, Source)> {
    let (stored, source) = lookup(shared, key)?;
    let tag = if source == Source::Override {
        "OVERRIDE"
    } else {
        "HIT"
    };
    from_stored(&stored, tag)
        .ok()
        .map(|response| (response, source))
}

fn replay(shared: &Shared, key: &RequestKey) -> (ProxyResponse, Source) {
    if let Some(served) = served_from_cache(shared, key) {
        return served;
    }
    (
        message_response(
            504,
            "MISS",
            "proxy: no cached response for this request (replay mode)",
        ),
        Source::Error,
    )
}
