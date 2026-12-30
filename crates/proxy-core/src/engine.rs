//! Decision logic: what to do with each request according to the mode.
//! See contracts/proxy-behavior.md.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::{
    atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering},
    Mutex,
};
use std::time::Duration;

use bytes::Bytes;
use hyper::header::HeaderMap;
use hyper::Method;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::api::{Emitter, Event, NotStoredReason, SaveOutcome, Source, TrafficEntry, WarningKind};
use crate::endpoints::Endpoint;
use crate::error::CoreError;
use crate::headers;
use crate::inspector::{Exchange, Inspector, Message};
use crate::key::{sha256_hex, RequestKey};
use crate::mode::Mode;
use crate::refresh::{self, Decision};
use crate::secrets;
use crate::simulation::{Fault, Simulated, Simulation, Simulations, TargetRef};
use crate::store::{
    Kind, RefreshFailure, RequestInfo, ResponseData, Store, StoredResponse, SCHEMA_VERSION,
};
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
    /// The set that was active when the request arrived. It is looked up and
    /// stored there, whatever is selected while the request is in flight.
    pub set: String,
    /// The target that completed the request, if one did.
    pub target: Option<TargetRef>,
}

/// The response the proxy gives back.
#[derive(Debug, Clone)]
pub struct ProxyResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

/// What the proxy does with a request.
pub(crate) enum Reply {
    Respond(ProxyResponse),
    /// Close the connection without a byte (simulated fault).
    Drop,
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
    pub listen_port: Arc<AtomicU16>,
    /// Runs the commands that ask the system about the CA.
    pub trust_runner: Arc<dyn Runner>,
    pub trust_platform: Platform,
    /// Whether an install or a removal is running: only one at a time.
    pub trust_busy: AtomicBool,
    /// Simulated network problems, in memory only.
    pub simulations: Simulations,
    /// Where the choice of data folder is remembered.
    pub config_dir: PathBuf,
    pub default_data_dir: PathBuf,
    /// The chosen data folder that was not available, until another is chosen.
    pub unavailable_data_dir: Mutex<Option<PathBuf>>,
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
    response: Option<&ProxyResponse>,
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
        status: response.map(|response| response.status),
        request,
        response: response.map_or_else(Message::default, |response| {
            Message::from_response(&response.headers, &response.body)
        }),
        request_sha256: origin.body_sha256,
        verify_tls: origin.verify_tls,
        via_target: origin.via_target,
        save: entry.save,
        simulated: entry.simulated,
        target: origin.target,
    });
}

/// What the inspector remembers about how a request arrived.
struct Origin {
    body_sha256: String,
    verify_tls: bool,
    via_target: bool,
    target: Option<TargetRef>,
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
        simulated: None,
    };
    // The body was not read, and only relative requests get here, so a target
    // was looked for.
    inspect(
        shared,
        &entry,
        Message::from_request(headers, &Bytes::new()),
        Some(response),
        Origin {
            body_sha256: sha256_hex(b""),
            verify_tls: true,
            via_target: true,
            target: None,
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
pub(crate) async fn handle(shared: &Shared, request: ProxyRequest) -> Reply {
    handle_traced(shared, request).await.0
}

/// Like [`handle`], and also says the number of the traffic entry it emitted.
pub(crate) async fn handle_traced(shared: &Shared, request: ProxyRequest) -> (Reply, u64) {
    let mode = shared.mode();
    // Copied once: later changes do not touch a request already here.
    let simulation = request
        .target
        .as_ref()
        .and_then(|target| shared.simulations.get(target));
    // The body is hashed once: the key, the stored response and the inspector
    // all use the same hash.
    let body_sha256 = sha256_hex(&request.body);
    let key = RequestKey::from_body_hash(request.method.as_str(), &request.url, &body_sha256);
    let meta = Meta {
        mode,
        url_warning: secrets::url_looks_secret(&request.url),
        key: key.to_string(),
        body_sha256,
    };
    // Looked up now, with the mode: a change does not touch this request.
    let marked = mode == Mode::Selective && is_marked(shared, &request);
    let mut pending = simulation.map(|simulation| Pending {
        shared,
        request: &request,
        meta: &meta,
        simulation,
        finished: false,
    });
    let fault = simulation.and_then(|simulation| simulation.fault);
    if let Some(simulation) = simulation {
        // A timeout only counts its own wait.
        if simulation.latency_ms > 0 && !matches!(fault, Some(Fault::Timeout { .. })) {
            tokio::time::sleep(Duration::from_millis(u64::from(simulation.latency_ms))).await;
        }
    }
    let (reply, source, save) = match fault {
        None => {
            let (response, source, save) = resolve(
                shared,
                mode,
                marked,
                &request,
                &key,
                &meta.body_sha256,
                meta.url_warning,
            )
            .await;
            (Reply::Respond(response), source, save)
        }
        // Nothing below this reaches the server or writes to the cache.
        Some(fault) => {
            let (reply, source) = simulate_fault(shared, mode, &request.set, &key, fault).await;
            let served = matches!(source, Source::Cache | Source::Override);
            let save = if mode == Mode::Refresh && served {
                SaveOutcome::ServedAfterFailure
            } else {
                SaveOutcome::NotRecording
            };
            (reply, source, save)
        }
    };
    if let Some(pending) = pending.as_mut() {
        pending.finished = true;
    }
    let simulated = simulation.map(|simulation| Simulated {
        simulation,
        cancelled: false,
    });
    let id = publish(
        shared,
        &request,
        &meta,
        Outcome {
            response: match &reply {
                Reply::Respond(response) => Some(response),
                Reply::Drop => None,
            },
            source,
            save,
            simulated,
        },
    );
    (reply, id)
}

/// What the app gets when its target simulates a fault.
async fn simulate_fault(
    shared: &Shared,
    mode: Mode,
    set: &str,
    key: &RequestKey,
    fault: Fault,
) -> (Reply, Source) {
    match fault {
        Fault::ServerError => {
            let response = message_response(500, "SIMULATED", "proxy: simulated server error");
            return (Reply::Respond(response), Source::Error);
        }
        Fault::Timeout { wait_secs } => {
            tokio::time::sleep(Duration::from_secs(u64::from(wait_secs))).await;
        }
        Fault::NoNetwork => {}
    }
    // To the proxy this is a failed network, so the modes that fall back on the
    // cache do what they do with a real one.
    if matches!(mode, Mode::CacheFallback | Mode::Refresh) {
        if let Some((response, source)) = served_from_cache(shared, set, key) {
            return (Reply::Respond(response), source);
        }
    }
    (Reply::Drop, Source::Error)
}

/// What is known of a request before it is answered.
struct Meta {
    mode: Mode,
    url_warning: bool,
    key: String,
    body_sha256: String,
}

/// How a request ended.
struct Outcome<'a> {
    /// `None` when the app got no answer.
    response: Option<&'a ProxyResponse>,
    source: Source,
    save: SaveOutcome,
    simulated: Option<Simulated>,
}

/// Keeps the exchange and emits the traffic entry of a request.
fn publish(shared: &Shared, request: &ProxyRequest, meta: &Meta, outcome: Outcome<'_>) -> u64 {
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let entry = TrafficEntry {
        id,
        method: request.method.to_string(),
        url: request.url.clone(),
        status: outcome.response.map(|response| response.status),
        source: outcome.source,
        mode: meta.mode,
        key: Some(meta.key.clone()),
        url_warning: meta.url_warning,
        at: now(),
        save: outcome.save,
        simulated: outcome.simulated,
    };
    inspect(
        shared,
        &entry,
        Message::from_request(&request.headers, &request.body),
        outcome.response,
        Origin {
            body_sha256: meta.body_sha256.clone(),
            verify_tls: request.verify_tls,
            via_target: request.via_target,
            target: request.target.clone(),
        },
    );
    shared.emitter.emit(Event::Traffic(entry));
    id
}

/// A simulated request that has not been answered yet. If the app gives up,
/// the future of the request is dropped, and this still leaves a trace of it.
struct Pending<'a> {
    shared: &'a Shared,
    request: &'a ProxyRequest,
    meta: &'a Meta,
    simulation: Simulation,
    finished: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        publish(
            self.shared,
            self.request,
            self.meta,
            Outcome {
                response: None,
                source: Source::Error,
                save: SaveOutcome::NotRecording,
                simulated: Some(Simulated {
                    simulation: self.simulation,
                    cancelled: true,
                }),
            },
        );
    }
}

async fn resolve(
    shared: &Shared,
    mode: Mode,
    marked: bool,
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    url_warning: bool,
) -> (ProxyResponse, Source, SaveOutcome) {
    match mode {
        Mode::Record => record(shared, request, key, body_sha256, url_warning).await,
        Mode::ReplayOnly => not_recording(replay(shared, &request.set, key)),
        Mode::CacheFallback => not_recording(fallback(shared, request, key).await),
        Mode::Refresh => refresh(shared, request, key, body_sha256, url_warning).await,
        Mode::Selective if marked => record(shared, request, key, body_sha256, url_warning).await,
        Mode::Selective => {
            let (response, source) = forward(shared, request).await;
            (response, source, SaveOutcome::NotMarked)
        }
        Mode::Passthrough => not_recording(forward(shared, request).await),
    }
}

/// Whether the endpoint of the request is marked in its set. Marks that cannot
/// be read are reported and count as none.
fn is_marked(shared: &Shared, request: &ProxyRequest) -> bool {
    let Some(endpoint) = Endpoint::of(request.method.as_str(), &request.url) else {
        return false;
    };
    match shared.store.read_endpoints(&request.set) {
        Ok(endpoints) => endpoints.contains(&endpoint),
        Err(e) => {
            shared
                .emitter
                .warn(WarningKind::CorruptEndpoints, e.to_string());
            false
        }
    }
}

/// The answer of a mode that never writes to the cache.
fn not_recording<T>((response, source): (T, Source)) -> (T, Source, SaveOutcome) {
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
        Err(error) => match served_from_cache(shared, &request.set, key) {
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
    if let Some((response, source)) = served_from_cache(shared, &request.set, key) {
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
        warn_too_large(shared, request);
        SaveOutcome::NotStored(NotStoredReason::TooLarge)
    } else {
        let stored = stored_response(request, key, body_sha256, &upstream, url_warning);
        match shared.store.write(&request.set, Kind::Recorded, &stored) {
            Ok(()) => {
                warn_secret_address(shared, request, url_warning);
                SaveOutcome::Stored
            }
            Err(e) => write_failed(shared, &e),
        }
    };
    (from_upstream(upstream), Source::Network, save)
}

/// The network first; what it answers keeps the recording up to date
/// (specs/010-refresh-cache-mode). Edits are never read or written here but to
/// serve them when the network fails.
async fn refresh(
    shared: &Shared,
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    url_warning: bool,
) -> (ProxyResponse, Source, SaveOutcome) {
    let upstream = match send_upstream(shared, request).await {
        Ok(response) => response,
        Err(error) => {
            return match served_from_cache(shared, &request.set, key) {
                Some((response, source)) => (response, source, SaveOutcome::ServedAfterFailure),
                None => {
                    let (response, source) = network_error(shared, request, &error);
                    let save = SaveOutcome::NotStored(NotStoredReason::NoResponse);
                    (response, source, save)
                }
            };
        }
    };
    let save = keep_up_to_date(shared, request, key, body_sha256, &upstream, url_warning);
    (from_upstream(upstream), Source::Network, save)
}

/// Records, replaces or leaves alone the recording, as the answer calls for.
fn keep_up_to_date(
    shared: &Shared,
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    upstream: &UpstreamResponse,
    url_warning: bool,
) -> SaveOutcome {
    let result = shared.store.update(&request.set, key, |current| {
        let current = current.unwrap_or_else(|e| {
            shared
                .emitter
                .warn(WarningKind::CorruptEntry, e.to_string());
            None
        });
        let decision = refresh::decide(upstream.status, current.as_ref());
        match decision {
            Decision::Store | Decision::Replace => {
                if upstream.body.len() > shared.max_body_bytes {
                    return (None, SaveOutcome::NotStored(NotStoredReason::TooLarge));
                }
                let stored = stored_response(request, key, body_sha256, upstream, url_warning);
                let save = if decision == Decision::Store {
                    SaveOutcome::Stored
                } else {
                    SaveOutcome::Updated
                };
                (Some(stored), save)
            }
            // Only the mark changes: not the content nor its date.
            Decision::Keep => {
                let marked = current.map(|stored| StoredResponse {
                    refresh_failure: Some(RefreshFailure {
                        status: upstream.status,
                        at: now(),
                    }),
                    ..stored
                });
                (marked, SaveOutcome::KeptAfterError)
            }
            Decision::NotModified => {
                let unmarked = current
                    .filter(|stored| stored.refresh_failure.is_some())
                    .map(|stored| StoredResponse {
                        refresh_failure: None,
                        ..stored
                    });
                (unmarked, SaveOutcome::NotModified)
            }
            Decision::Skip(reason) => (None, SaveOutcome::NotStored(reason)),
        }
    });
    match result {
        Ok(save) => {
            match save {
                SaveOutcome::NotStored(NotStoredReason::TooLarge) => {
                    warn_too_large(shared, request);
                }
                // Said once, not on every refresh.
                SaveOutcome::Stored => warn_secret_address(shared, request, url_warning),
                _ => {}
            }
            save
        }
        Err(e) => write_failed(shared, &e),
    }
}

fn warn_too_large(shared: &Shared, request: &ProxyRequest) {
    shared.emitter.warn(
        WarningKind::BodyTooLarge,
        format!(
            "response of {} is larger than the limit and was not stored",
            request.url
        ),
    );
}

fn warn_secret_address(shared: &Shared, request: &ProxyRequest, url_warning: bool) {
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
}

fn write_failed(shared: &Shared, error: &CoreError) -> SaveOutcome {
    shared.emitter.warn(
        WarningKind::CommandFailed,
        format!("could not store response: {error}"),
    );
    SaveOutcome::NotStored(NotStoredReason::WriteFailed)
}

fn stored_response(
    request: &ProxyRequest,
    key: &RequestKey,
    body_sha256: &str,
    upstream: &UpstreamResponse,
    url_warning: bool,
) -> StoredResponse {
    StoredResponse {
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
        refresh_failure: None,
    }
}

/// Looks the request up in the active set: an edit wins over the recording.
/// Files are read on every request, so edits made by hand are seen at once.
fn lookup(shared: &Shared, set: &str, key: &RequestKey) -> Option<(StoredResponse, Source)> {
    for (kind, source) in [
        (Kind::Edited, Source::Override),
        (Kind::Recorded, Source::Cache),
    ] {
        match shared.store.read(set, kind, key) {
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
fn served_from_cache(
    shared: &Shared,
    set: &str,
    key: &RequestKey,
) -> Option<(ProxyResponse, Source)> {
    let (stored, source) = lookup(shared, set, key)?;
    let tag = if source == Source::Override {
        "OVERRIDE"
    } else {
        "HIT"
    };
    from_stored(&stored, tag)
        .ok()
        .map(|response| (response, source))
}

fn replay(shared: &Shared, set: &str, key: &RequestKey) -> (ProxyResponse, Source) {
    if let Some(served) = served_from_cache(shared, set, key) {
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
