//! HTTP listener bound to `127.0.0.1` only (constitution, principle I).

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::HeaderMap;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;

use crate::api::WarningKind;
use crate::cors::{self, LocalOrigin};
use crate::engine::{self, ProxyRequest, ProxyResponse, Reply, Shared};
use crate::simulation::TargetRef;
use crate::targets::{self, Resolved};

/// Returned to hyper to make it close the connection without writing, which
/// is how a simulated network failure looks to the app.
#[derive(Debug, thiserror::Error)]
#[error("connection dropped on purpose (simulated fault)")]
struct Aborted;

/// The only address the proxy ever listens on.
pub const LISTEN_IP: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// Binds the listener. The IP is fixed; only the port is configurable.
pub async fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((LISTEN_IP, port))).await
}

/// Accepts connections until `shutdown` changes.
pub(crate) async fn serve(
    listener: TcpListener,
    shared: Arc<Shared>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                tokio::spawn(serve_connection(stream, Arc::clone(&shared)));
            }
        }
    }
}

async fn serve_connection(stream: TcpStream, shared: Arc<Shared>) {
    serve_http(TokioIo::new(stream), shared, None).await;
}

/// Serves HTTP/1 on `io`. Inside a TLS tunnel `tunnel_authority` is the
/// `host[:port]` of the CONNECT request and requests arrive in origin-form.
async fn serve_http<I>(io: I, shared: Arc<Shared>, tunnel_authority: Option<String>)
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let service = service_fn(move |request| {
        let shared = Arc::clone(&shared);
        let tunnel = tunnel_authority.clone();
        async move { handle_request(shared, request, tunnel).await }
    });
    let connection = hyper::server::conn::http1::Builder::new()
        .serve_connection(io, service)
        .with_upgrades();
    if let Err(e) = connection.await {
        tracing::debug!("connection ended: {e}");
    }
}

fn plain(status: StatusCode, message: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from(message.to_string())))
        .unwrap_or_default()
}

/// `host[:port]` as it appears in a URL: the default HTTPS port is omitted.
fn url_authority(authority: &str) -> String {
    authority
        .strip_suffix(":443")
        .unwrap_or(authority)
        .to_string()
}

/// Answers `CONNECT` and, once the client has the 200, terminates TLS with a
/// certificate from the local CA and serves the decrypted requests.
fn start_tunnel(shared: Arc<Shared>, mut request: Request<Incoming>) -> Response<Full<Bytes>> {
    let Some(authority) = request.uri().authority().map(|a| a.to_string()) else {
        return plain(StatusCode::BAD_REQUEST, "proxy: CONNECT needs host:port");
    };
    let host = request
        .uri()
        .host()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_string();
    let on_upgrade = hyper::upgrade::on(&mut request);
    tokio::spawn(async move {
        let upgraded = match on_upgrade.await {
            Ok(upgraded) => upgraded,
            Err(e) => return tracing::debug!("upgrade failed: {e}"),
        };
        let config = match shared.ca.server_config(&host) {
            Ok(config) => config,
            Err(e) => {
                shared.emitter.warn(
                    WarningKind::CommandFailed,
                    format!("certificate for {host}: {e}"),
                );
                return;
            }
        };
        match TlsAcceptor::from(config)
            .accept(TokioIo::new(upgraded))
            .await
        {
            Ok(tls) => serve_http(TokioIo::new(tls), shared, Some(url_authority(&authority))).await,
            Err(e) => shared.emitter.warn(
                WarningKind::CaRejectedByClient,
                format!("TLS handshake with {host} failed (is the proxy CA trusted?): {e}"),
            ),
        }
    });
    Response::new(Full::new(Bytes::new()))
}

/// Whether the request target is a bare path (`/users?x=1`): the app is
/// talking to the proxy as if it were the server.
fn is_relative(uri: &Uri) -> bool {
    uri.scheme().is_none() && uri.authority().is_none() && uri.path().starts_with('/')
}

/// Completes a relative request with the target of the active set that covers
/// it. When the proxy itself must answer (no target, loop), returns that answer.
fn route(
    shared: &Shared,
    set: &str,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
) -> Result<Resolved, ProxyResponse> {
    let path_and_query = uri.path_and_query().map_or("/", |p| p.as_str());
    let list = shared.store.read_targets(set).unwrap_or_else(|e| {
        shared
            .emitter
            .warn(WarningKind::CorruptTargets, e.to_string());
        Vec::new()
    });
    let Some(resolved) = targets::resolve(&list, path_and_query) else {
        let response = engine::no_target_response(set);
        engine::emit_local_error(shared, method, path_and_query, headers, &response);
        return Err(response);
    };
    if targets::points_to_own_proxy(&resolved.url, shared.listen_port.load(Ordering::Relaxed)) {
        let response = engine::loop_response();
        engine::emit_local_error(shared, method, &resolved.url, headers, &response);
        return Err(response);
    }
    Ok(resolved)
}

async fn handle_request(
    shared: Arc<Shared>,
    request: Request<Incoming>,
    tunnel: Option<String>,
) -> Result<Response<Full<Bytes>>, Aborted> {
    if request.method() == Method::CONNECT && tunnel.is_none() {
        return Ok(start_tunnel(shared, request));
    }
    // Captured once, on arrival: the whole request works with this set.
    let set = shared.store.active_set();
    let (parts, body) = request.into_parts();
    // CORS only concerns relative requests: a browser app calling the proxy
    // as if it were the server. Classic and tunnel traffic is never touched.
    let cors_origin = if tunnel.is_none() && is_relative(&parts.uri) {
        LocalOrigin::parse(&parts.headers)
    } else {
        None
    };
    if let Some(origin) = &cors_origin {
        if cors::is_preflight(&parts.method, &parts.headers) {
            tracing::debug!(%origin, "answering a CORS preflight");
            return Ok(into_hyper(cors::preflight_response(origin, &parts.headers)));
        }
    }
    let (url, verify_tls, prefix) = match &tunnel {
        Some(authority) => {
            let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
            (format!("https://{authority}{path}"), true, None)
        }
        None if is_relative(&parts.uri) => {
            match route(&shared, &set, &parts.method, &parts.uri, &parts.headers) {
                Ok(resolved) => (resolved.url, resolved.verify_tls, Some(resolved.prefix)),
                Err(response) => return Ok(finish(response, cors_origin.as_ref())),
            }
        }
        None => {
            if parts.uri.scheme().is_none() || parts.uri.authority().is_none() {
                return Ok(plain(
                    StatusCode::BAD_REQUEST,
                    "proxy: this is an HTTP proxy; send requests with an absolute URL",
                ));
            }
            (parts.uri.to_string(), true, None)
        }
    };
    let body = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => {
            return Ok(plain(
                StatusCode::BAD_REQUEST,
                "proxy: could not read the request body",
            ))
        }
    };
    let reply = engine::handle(
        &shared,
        ProxyRequest {
            method: parts.method,
            url,
            headers: parts.headers,
            body,
            verify_tls,
            via_target: prefix.is_some(),
            target: prefix.map(|prefix| TargetRef::new(set.clone(), prefix)),
            set,
        },
    )
    .await;
    match reply {
        Reply::Respond(response) => Ok(finish(response, cors_origin.as_ref())),
        Reply::Drop => Err(Aborted),
    }
}

/// Adds the CORS headers when the caller is a local app, then converts.
fn finish(mut response: ProxyResponse, origin: Option<&LocalOrigin>) -> Response<Full<Bytes>> {
    if let Some(origin) = origin {
        cors::decorate(&mut response, origin);
    }
    into_hyper(response)
}

pub(crate) fn into_hyper(response: ProxyResponse) -> Response<Full<Bytes>> {
    let mut builder = Response::builder().status(response.status);
    for (name, value) in &response.headers {
        builder = builder.header(name, value);
    }
    builder
        .body(Full::new(response.body))
        .unwrap_or_else(|_| plain(StatusCode::BAD_GATEWAY, "proxy: invalid response headers"))
}
