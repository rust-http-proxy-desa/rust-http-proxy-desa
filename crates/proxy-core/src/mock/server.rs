//! The listener of the simulated back-end. It shares with the proxy only the
//! store and the active set: no mode, cache, mark or simulation reaches it
//! (specs/012-mock-backend, contracts/mock-behavior.md).

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

use super::{MockEndpoint, MockPortError};
use crate::api::{Event, MockRequest, WarningKind};
use crate::cors::{self, LocalOrigin};
use crate::engine::{self, ProxyResponse, Shared};
use crate::server::{self, LISTEN_IP};

/// How long to wait for somebody already answering on a port.
const PROBE: Duration = Duration::from_millis(250);
/// How long answers in flight have to finish when stopping.
const DRAIN: Duration = Duration::from_secs(1);

/// A simulated server that is listening.
pub(crate) struct Running {
    pub(crate) port: u16,
    stop: watch::Sender<bool>,
    done: JoinHandle<()>,
}

impl Running {
    /// Returns once the port is free and the connections are closed.
    pub(crate) async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.done.await;
    }
}

/// Listens on `port` of `127.0.0.1`.
pub(crate) async fn start(shared: Arc<Shared>, port: u16) -> Result<Running, MockPortError> {
    // Binding can succeed although another program listens on every interface
    // of the same port, so ask first.
    let address = SocketAddr::from((LISTEN_IP, port));
    if matches!(
        tokio::time::timeout(PROBE, TcpStream::connect(address)).await,
        Ok(Ok(_))
    ) {
        return Err(MockPortError::InUse);
    }
    let listener = server::bind(port).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::AddrInUse => MockPortError::InUse,
        _ => MockPortError::Bind(e.to_string()),
    })?;
    let (stop, stopped) = watch::channel(false);
    let done = tokio::spawn(serve(listener, shared, stopped));
    Ok(Running { port, stop, done })
}

async fn serve(listener: TcpListener, shared: Arc<Shared>, mut stopped: watch::Receiver<bool>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = stopped.changed() => break,
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                connections.spawn(connection(stream, Arc::clone(&shared), stopped.clone()));
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    drop(listener);
    let drained = async { while connections.join_next().await.is_some() {} };
    let _ = tokio::time::timeout(DRAIN, drained).await;
    connections.shutdown().await;
}

async fn connection(stream: TcpStream, shared: Arc<Shared>, mut stopped: watch::Receiver<bool>) {
    let service = service_fn(move |request| {
        let shared = Arc::clone(&shared);
        async move { Ok::<_, Infallible>(answer(&shared, request).await) }
    });
    let connection =
        hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service);
    tokio::pin!(connection);
    let result = tokio::select! {
        result = connection.as_mut() => result,
        _ = stopped.changed() => {
            // Closes idle connections at once and the others after answering.
            connection.as_mut().graceful_shutdown();
            connection.await
        }
    };
    if let Err(e) = result {
        tracing::debug!("mock connection ended: {e}");
    }
}

fn endpoints(shared: &Shared, set: &str) -> Vec<MockEndpoint> {
    shared.store.read_mock_endpoints(set).unwrap_or_else(|e| {
        shared
            .emitter
            .warn(WarningKind::CorruptMockEndpoints, e.to_string());
        Vec::new()
    })
}

fn response_of(endpoint: &MockEndpoint) -> ProxyResponse {
    if matches!(endpoint.status, 204 | 304) {
        return ProxyResponse {
            status: endpoint.status,
            headers: Vec::new(),
            body: Bytes::new(),
        };
    }
    let kind = if serde_json::from_str::<serde::de::IgnoredAny>(&endpoint.body).is_ok() {
        "application/json; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    };
    ProxyResponse {
        status: endpoint.status,
        headers: vec![("content-type".to_string(), kind.to_string())],
        body: Bytes::from(endpoint.body.clone()),
    }
}

fn not_found(method: &str, path: &str) -> ProxyResponse {
    ProxyResponse {
        status: 404,
        headers: vec![(
            "content-type".to_string(),
            "text/plain; charset=utf-8".to_string(),
        )],
        body: Bytes::from(format!("mock back-end: no endpoint for {method} {path}")),
    }
}

async fn answer(shared: &Shared, request: Request<Incoming>) -> Response<Full<Bytes>> {
    // Taken on arrival: the request works with this set and these endpoints.
    let set = shared.store.active_set();
    let (parts, mut body) = request.into_parts();
    let origin = LocalOrigin::parse(&parts.headers);
    if let Some(origin) = &origin {
        if cors::is_preflight(&parts.method, &parts.headers) {
            return server::into_hyper(cors::preflight_response(origin, &parts.headers));
        }
    }
    let list = endpoints(shared, &set);
    // Read to the end so the connection can be reused; nothing of it is kept.
    while let Some(Ok(_)) = body.frame().await {}

    let method = parts.method.as_str();
    let path = parts.uri.path();
    let found = super::find(&list, method, path);
    let mut response = found.map_or_else(|| not_found(method, path), response_of);
    shared.emitter.emit(Event::MockRequest(MockRequest {
        at: engine::now(),
        method: method.to_string(),
        path: parts
            .uri
            .path_and_query()
            .map_or_else(|| path.to_string(), |p| p.as_str().to_string()),
        status: response.status,
        matched: found.is_some(),
    }));
    if let Some(origin) = &origin {
        cors::decorate(&mut response, origin);
    }
    server::into_hyper(response)
}
