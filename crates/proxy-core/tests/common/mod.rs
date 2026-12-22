//! Shared helpers for the integration tests: a fake upstream server and a
//! way to start the core on a free port.
#![allow(dead_code)]

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use proxy_core::api::{Command, Event, TrafficEntry};
use proxy_core::resend::{ResendError, ResendRequest};
use proxy_core::{Core, CoreHandle, Mode, ProxyConfig};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// The JSON the fake upstream sends compressed on `/gzip` and `/brotli`. Its
/// keys are not in alphabetical order on purpose.
pub const COMPRESSED_JSON: &str = r#"{"b":[2,3],"a":{"x":"1,2"}}"#;
/// [`COMPRESSED_JSON`] compressed with brotli.
pub const COMPRESSED_JSON_BROTLI_HEX: &str =
    "0b0d807b2262223a5b322c335d2c2261223a7b2278223a22312c32227d7d03";

/// A server standing in for the real internet.
pub struct FakeUpstream {
    pub addr: SocketAddr,
    pub hits: Arc<AtomicUsize>,
    /// Headers of the most recent request, lower-cased names.
    pub last_headers: Arc<Mutex<Vec<(String, String)>>>,
    /// Path and query of the most recent request, exactly as received.
    pub last_uri: Arc<Mutex<String>>,
    /// Method of the most recent request.
    pub last_method: Arc<Mutex<String>>,
    /// Raw body of the most recent request.
    pub last_body: Arc<Mutex<Vec<u8>>>,
    stop: Option<watch::Sender<bool>>,
    /// Whether the server speaks TLS.
    pub tls: bool,
}

impl FakeUpstream {
    pub fn url(&self, path: &str) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}{}", self.addr, path)
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    /// Simulates the network going away: the port stops accepting.
    pub async fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the fake upstream remembers about the requests it receives.
#[derive(Clone, Default)]
struct Recorder {
    hits: Arc<AtomicUsize>,
    last_headers: Arc<Mutex<Vec<(String, String)>>>,
    last_uri: Arc<Mutex<String>>,
    last_method: Arc<Mutex<String>>,
    last_body: Arc<Mutex<Vec<u8>>>,
}

async fn respond(
    request: Request<Incoming>,
    recorder: Recorder,
) -> Result<Response<Full<Bytes>>, Infallible> {
    recorder.hits.fetch_add(1, Ordering::SeqCst);
    let seen = request
        .headers()
        .iter()
        .map(|(n, v)| (n.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    *recorder.last_headers.lock().unwrap() = seen;
    *recorder.last_uri.lock().unwrap() = request
        .uri()
        .path_and_query()
        .map_or_else(String::new, |p| p.as_str().to_string());
    *recorder.last_method.lock().unwrap() = request.method().to_string();
    let path = request.uri().path().to_string();
    let query = request.uri().query().unwrap_or("").to_string();
    let method = request.method().to_string();
    let body = request.into_body().collect().await.unwrap().to_bytes();
    *recorder.last_body.lock().unwrap() = body.to_vec();

    let builder = Response::builder().header("x-upstream", "yes");
    let response = match path.as_str() {
        "/json" => builder
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from_static(b"{\"items\":[1,2]}"))),
        "/cookie" => builder
            .header("set-cookie", "sid=SECRET-SESSION; HttpOnly")
            .header("content-type", "text/plain")
            .body(Full::new(Bytes::from_static(b"cookie set"))),
        "/binary" => builder.body(Full::new(Bytes::from_static(&[0xff, 0xfe, 0x00, 0x01]))),
        // The same JSON, compressed the way a CDN would.
        "/gzip" => {
            use std::io::Write;
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(COMPRESSED_JSON.as_bytes()).unwrap();
            builder
                .header("content-type", "application/json")
                .header("content-encoding", "gzip")
                .body(Full::new(Bytes::from(encoder.finish().unwrap())))
        }
        "/brotli" => builder
            .header("content-type", "application/json")
            .header("content-encoding", "br")
            .body(Full::new(Bytes::from(
                hex::decode(COMPRESSED_JSON_BROTLI_HEX).unwrap(),
            ))),
        "/zstd" => builder
            .header("content-type", "application/json")
            .header("content-encoding", "zstd")
            .body(Full::new(Bytes::from_static(&[
                0x28, 0xb5, 0x2f, 0xfd, 0x00,
            ]))),
        "/big" => {
            let n: usize = query
                .strip_prefix("n=")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            builder.body(Full::new(Bytes::from(vec![b'x'; n])))
        }
        "/redirect" => Response::builder()
            .status(302)
            .header("location", "/json")
            .body(Full::new(Bytes::new())),
        "/missing" => Response::builder()
            .status(404)
            .body(Full::new(Bytes::from_static(b"nope"))),
        // A server error, to check that every status is stored and served alike.
        "/boom" => Response::builder()
            .status(500)
            .body(Full::new(Bytes::from_static(b"boom"))),
        // A server with its own, different idea of CORS.
        "/cors" => builder
            .header("content-type", "text/plain")
            .header("access-control-allow-origin", "https://otro.example")
            .header("access-control-allow-credentials", "true")
            .header("access-control-allow-methods", "DELETE")
            .header("access-control-expose-headers", "x-secret-thing")
            .body(Full::new(Bytes::from_static(b"cors"))),
        "/slow" => {
            tokio::time::sleep(Duration::from_millis(300)).await;
            builder.body(Full::new(Bytes::from_static(b"slow")))
        }
        _ => builder.body(Full::new(Bytes::from(format!(
            "{method} {path}?{query} body={}",
            String::from_utf8_lossy(&body)
        )))),
    };
    Ok(response.unwrap())
}

pub async fn spawn_upstream() -> FakeUpstream {
    spawn_with(None).await
}

/// An HTTPS upstream whose certificate is signed by a throw-away CA; returns
/// the server and that CA in PEM, to be trusted by the proxy.
pub async fn spawn_tls_upstream() -> (FakeUpstream, Vec<u8>) {
    use rcgen::{
        BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
        IsCa, Issuer, KeyPair, KeyUsagePurpose,
    };
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use time::{Duration, OffsetDateTime};

    // The certificates mirror what a real server presents. Windows' chain
    // builder is stricter than the other platforms: a CA and a leaf sharing the
    // rcgen default subject make the leaf look self-signed, so each gets its
    // own name, explicit key usages and a bounded validity.
    fn name(common_name: &str) -> DistinguishedName {
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, common_name);
        name
    }
    let now = OffsetDateTime::now_utc();

    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.distinguished_name = name("Test upstream CA");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca_params.not_before = now - Duration::days(1);
    ca_params.not_after = now + Duration::days(30);
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);

    let leaf_key = KeyPair::generate().unwrap();
    let mut leaf_params = CertificateParams::new(vec!["127.0.0.1".to_string()]).unwrap();
    leaf_params.distinguished_name = name("127.0.0.1");
    leaf_params.is_ca = IsCa::NoCa;
    leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf_params.not_before = now - Duration::days(1);
    leaf_params.not_after = now + Duration::days(30);
    let leaf = leaf_params.signed_by(&leaf_key, &issuer).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(leaf.der().to_vec())],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
        )
        .unwrap();
    let mut upstream = spawn_with(Some(tokio_rustls::TlsAcceptor::from(Arc::new(config)))).await;
    upstream.tls = true;
    (upstream, ca_cert.pem().into_bytes())
}

async fn serve_io<I>(io: I, recorder: Recorder, mut stop: watch::Receiver<bool>)
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let service = service_fn(move |r| respond(r, recorder.clone()));
    let connection = hyper::server::conn::http1::Builder::new().serve_connection(io, service);
    // Going offline also drops the connections already open.
    tokio::select! {
        _ = stop.changed() => {}
        _ = connection => {}
    }
}

async fn spawn_with(tls: Option<tokio_rustls::TlsAcceptor>) -> FakeUpstream {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let recorder = Recorder::default();
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let shared = recorder.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop_rx.changed() => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let recorder = shared.clone();
                    let stop = stop_rx.clone();
                    let tls = tls.clone();
                    tokio::spawn(async move {
                        match tls {
                            Some(acceptor) => {
                                if let Ok(stream) = acceptor.accept(stream).await {
                                    serve_io(TokioIo::new(stream), recorder, stop).await;
                                }
                            }
                            None => serve_io(TokioIo::new(stream), recorder, stop).await,
                        }
                    });
                }
            }
        }
        // `listener` is dropped here, so the port closes.
    });
    FakeUpstream {
        addr,
        hits: recorder.hits,
        last_headers: recorder.last_headers,
        last_uri: recorder.last_uri,
        last_method: recorder.last_method,
        last_body: recorder.last_body,
        stop: Some(stop_tx),
        tls: false,
    }
}

/// What a resend produced: its traffic entry, the numbers and every event
/// that arrived until the end (for the scans of secrets).
pub struct Resent {
    pub entry: TrafficEntry,
    pub from: u64,
    pub id: u64,
    pub events: Vec<Event>,
}

/// The next traffic entry the core emits.
pub fn next_entry(proxy: &TestProxy) -> TrafficEntry {
    match proxy.wait_for(|e| matches!(e, Event::Traffic(_))) {
        Event::Traffic(entry) => entry,
        _ => unreachable!(),
    }
}

/// A running core with temporary directories.
pub struct TestProxy {
    pub handle: CoreHandle,
    pub dir: tempfile::TempDir,
}

impl TestProxy {
    pub fn start(mode: Mode) -> Self {
        Self::start_with(mode, |_| {})
    }

    pub fn start_with(mode: Mode, tweak: impl FnOnce(&mut ProxyConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = ProxyConfig::new(dir.path().join("data"), dir.path().join("config"));
        config.port = 0;
        config.initial_mode = mode;
        tweak(&mut config);
        let handle = Core::start(config, None).expect("core starts");
        Self { handle, dir }
    }

    pub fn port(&self) -> u16 {
        self.handle.local_addr().port()
    }

    pub fn data_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("data")
    }

    /// `http://127.0.0.1:<port>`: what an app uses as its base address.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port())
    }

    /// Writes `targets.json` of `set` by hand (the proxy rereads it on every request).
    pub fn write_targets(&self, set: &str, json: &str) {
        let path = self.data_dir().join("sets").join(set).join("targets.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, json).unwrap();
    }

    /// A client that talks to the proxy as if it were the server: no proxy
    /// settings, relative paths against [`TestProxy::base_url`].
    pub fn plain_client(&self) -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    /// A client that sends everything through the proxy.
    pub fn client(&self) -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{}", self.port())).unwrap())
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    /// A client that sends everything through the proxy and trusts `ca_pem`.
    pub fn client_trusting(&self, ca_pem: &[u8]) -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{}", self.port())).unwrap())
            .add_root_certificate(reqwest::Certificate::from_pem(ca_pem).unwrap())
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    pub fn set_mode(&self, mode: Mode) {
        self.handle
            .send(proxy_core::api::Command::SetMode(mode))
            .unwrap();
        self.wait_for(|e| matches!(e, Event::ModeChanged(m) if *m == mode));
    }

    /// Waits until an event matching `pred` arrives and returns it.
    pub fn wait_for(&self, pred: impl Fn(&Event) -> bool) -> Event {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Some(event) = self.handle.recv_timeout(Duration::from_millis(50)) {
                if pred(&event) {
                    return event;
                }
            }
        }
        panic!("timed out waiting for an event");
    }

    /// Resends a request and waits for its result; the entry must arrive
    /// before `Resent`. Fails the test if the resend is refused.
    pub fn resend_and_collect(&self, request: ResendRequest) -> Resent {
        self.handle
            .send(Command::Resend(Box::new(request)))
            .unwrap();
        let mut events = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let Some(event) = self.handle.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            match event {
                Event::ResendRejected { error } => panic!("the resend was refused: {error}"),
                Event::Resent { from, id } => {
                    let entry = events
                        .iter()
                        .find_map(|seen| match seen {
                            Event::Traffic(entry) if entry.id == id => Some(entry.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("Resent {id} came before its entry: {events:?}"));
                    events.push(Event::Resent { from, id });
                    return Resent {
                        entry,
                        from,
                        id,
                        events,
                    };
                }
                other => events.push(other),
            }
        }
        panic!("timed out waiting for the resend to finish");
    }

    /// Resends a request that must be refused and returns why.
    pub fn resend_rejected(&self, request: ResendRequest) -> ResendError {
        self.handle
            .send(Command::Resend(Box::new(request)))
            .unwrap();
        match self.wait_for(|e| matches!(e, Event::ResendRejected { .. })) {
            Event::ResendRejected { error } => error,
            _ => unreachable!("wait_for returned another event"),
        }
    }

    /// What the inspector remembers of the traffic entry `id`.
    pub fn exchange(&self, id: u64) -> Option<proxy_core::inspector::Exchange> {
        self.handle
            .send(proxy_core::api::Command::GetExchange(id))
            .unwrap();
        match self.wait_for(|e| matches!(e, Event::ExchangeDetail { id: got, .. } if *got == id)) {
            Event::ExchangeDetail { exchange, .. } => exchange.map(|boxed| *boxed),
            _ => unreachable!("wait_for returned another event"),
        }
    }

    /// All files under `<data>/sets`, as text, for secret scans.
    pub fn stored_files(&self) -> Vec<(std::path::PathBuf, String)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, String)>) {
            let Ok(read) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in read.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push((path, text));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.data_dir().join("sets"), &mut out);
        out
    }
}

/// Contents of a `targets.json` with one verifying target per `(prefix, address)`.
pub fn targets_json(entries: &[(&str, &str)]) -> String {
    let targets: Vec<serde_json::Value> = entries
        .iter()
        .map(|(prefix, address)| {
            serde_json::json!({ "prefix": prefix, "address": address, "verify_tls": true })
        })
        .collect();
    serde_json::json!({ "schema_version": 1, "targets": targets }).to_string()
}
