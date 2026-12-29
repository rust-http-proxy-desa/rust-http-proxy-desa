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

/// `{"b":[2,3]}` as a zstd frame.
pub const ZSTD_JSON_HEX: &str = "28b52ffd04385900007b2262223a5b322c335d7d665c255d";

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
    /// What `/dynamic` answers.
    dynamic: Arc<Mutex<Dynamic>>,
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

    /// Changes what `/dynamic` answers from now on.
    pub fn set_dynamic(&self, status: u16, headers: &[(&str, &str)], body: &[u8]) {
        *self.dynamic.lock().unwrap() = Dynamic {
            status,
            headers: headers
                .iter()
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .collect(),
            body: body.to_vec(),
        };
    }

    /// Simulates the network going away: the port stops accepting.
    pub async fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct Dynamic {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Default for Dynamic {
    fn default() -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: b"v1".to_vec(),
        }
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
    dynamic: Arc<Mutex<Dynamic>>,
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
            .body(Full::new(Bytes::from(hex::decode(ZSTD_JSON_HEX).unwrap()))),
        // A compression the proxy cannot read.
        "/compress" => builder
            .header("content-type", "application/json")
            .header("content-encoding", "compress")
            .body(Full::new(Bytes::from_static(&[0x1f, 0x9d, 0x90]))),
        // Whatever the test asked for last.
        "/dynamic" => {
            let dynamic = recorder.dynamic.lock().unwrap();
            let mut builder = builder.status(dynamic.status);
            for (name, value) in &dynamic.headers {
                builder = builder.header(name, value);
            }
            builder.body(Full::new(Bytes::from(dynamic.body.clone())))
        }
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
        dynamic: recorder.dynamic,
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

// ---------------------------------------------------------------------------
// A pretend operating system for the certificate-trust tests. Nothing real is
// touched: the "trusted" certificates are a set of SHA-1 fingerprints in memory.

use std::collections::BTreeSet;
use std::fmt;

use proxy_core::trust::{sha1_of_pem, Cmd, Platform, RunResult, Runner};

/// Stands in for `security` (macOS) and `certutil` (Windows). It keeps the
/// fingerprints the user (and, on Windows, the machine) trusts, records every
/// command it is asked to run and answers like the real tools do.
#[derive(Clone)]
pub struct FakeRunner {
    system: Arc<Mutex<FakeSystem>>,
}

#[derive(Default)]
struct FakeSystem {
    macos: bool,
    user: BTreeSet<String>,
    machine: BTreeSet<String>,
    calls: Vec<Cmd>,
    cancelling: bool,
    refusing: Option<String>,
    missing_tool: bool,
    ignoring_changes: bool,
    failing_after_changing: bool,
    machine_wide: bool,
    delay: Option<Duration>,
    panic_once: bool,
    timing_out: bool,
    status_timing_out: bool,
}

/// What a command asks the system to do.
enum Op {
    /// Is this certificate (by file) trusted by the user?
    VerifyFile(String),
    /// Is this fingerprint in the user store (`true`) or the machine one?
    Lookup {
        user: bool,
        sha1: String,
    },
    AddFile(String),
    Delete(String),
}

impl fmt::Debug for FakeRunner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeRunner").finish_non_exhaustive()
    }
}

impl FakeRunner {
    /// A system of `platform` where nothing is trusted yet.
    pub fn system(platform: Platform) -> Self {
        Self {
            system: Arc::new(Mutex::new(FakeSystem {
                macos: platform == Platform::MacOs,
                ..FakeSystem::default()
            })),
        }
    }

    fn with(self, change: impl FnOnce(&mut FakeSystem)) -> Self {
        change(&mut self.lock());
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeSystem> {
        self.system.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The user already trusts the certificate with this SHA-1.
    pub fn installed(self, sha1: &str) -> Self {
        self.with(|s| {
            s.user.insert(sha1.to_ascii_lowercase());
        })
    }

    /// An administrator trusts it for the whole machine (Windows only), and
    /// the user does not.
    pub fn installed_for_the_machine(self, sha1: &str) -> Self {
        self.with(|s| {
            s.machine.insert(sha1.to_ascii_lowercase());
        })
    }

    /// Installing or removing is cancelled by the user.
    pub fn cancelling(self) -> Self {
        self.with(|s| s.cancelling = true)
    }

    /// Installing or removing is refused with `reason` (exit code 1).
    pub fn refusing(self, reason: &str) -> Self {
        self.with(|s| s.refusing = Some(reason.to_string()))
    }

    /// Every command fails to launch, as when the program is not there.
    pub fn missing_tool(self) -> Self {
        self.with(|s| s.missing_tool = true)
    }

    /// Installing or removing exits 0 but changes nothing.
    pub fn ignoring_changes(self) -> Self {
        self.with(|s| s.ignoring_changes = true)
    }

    /// Installing or removing does change the system but exits with 1.
    pub fn failing_after_changing(self) -> Self {
        self.with(|s| s.failing_after_changing = true)
    }

    /// Windows: what the user installs or removes stays trusted by the machine.
    pub fn machine_wide(self) -> Self {
        self.with(|s| {
            s.machine_wide = true;
            let user = s.user.clone();
            s.machine.extend(user);
        })
    }

    /// Installing and removing take this long.
    pub fn with_delay(self, delay: Duration) -> Self {
        self.with(|s| s.delay = Some(delay))
    }

    /// The first install or removal panics.
    pub fn panicking_once(self) -> Self {
        self.with(|s| s.panic_once = true)
    }

    /// Installing or removing exceeds the time limit and is stopped.
    pub fn timing_out(self) -> Self {
        self.with(|s| s.timing_out = true)
    }

    /// The commands that ask about the state exceed the time limit.
    pub fn status_timing_out(self) -> Self {
        self.with(|s| s.status_timing_out = true)
    }

    /// Every command received, in order.
    pub fn calls(&self) -> Vec<Cmd> {
        self.lock().calls.clone()
    }

    /// Whether the user trusts the certificate with this SHA-1.
    pub fn is_installed(&self, sha1: &str) -> bool {
        self.lock().user.contains(&sha1.to_ascii_lowercase())
    }

    /// The SHA-1 of every certificate the user trusts.
    pub fn installed_hashes(&self) -> Vec<String> {
        self.lock().user.iter().cloned().collect()
    }
}

fn sha1_of_file(path: &str) -> Option<String> {
    sha1_of_pem(&std::fs::read_to_string(path).ok()?).ok()
}

fn result(exit_code: Option<i32>, output: &str) -> RunResult {
    RunResult {
        exit_code,
        output: output.to_string(),
        timed_out: false,
    }
}

impl Runner for FakeRunner {
    fn run(&self, cmd: &Cmd) -> RunResult {
        let (macos, op) = {
            let mut system = self.lock();
            system.calls.push(cmd.clone());
            if system.missing_tool {
                return result(None, "No such file or directory");
            }
            let args: Vec<&str> = cmd.args.iter().map(String::as_str).collect();
            let op = match (system.macos, cmd.program, args.as_slice()) {
                (true, "security", ["verify-cert", "-c", path]) => Op::VerifyFile(path.to_string()),
                (true, "security", ["add-trusted-cert", "-r", "trustRoot", path]) => {
                    Op::AddFile(path.to_string())
                }
                (true, "security", ["delete-certificate", "-Z", sha1, "-t"]) => {
                    Op::Delete(sha1.to_string())
                }
                (false, "certutil", ["-user", "-store", "Root", sha1]) => Op::Lookup {
                    user: true,
                    sha1: sha1.to_string(),
                },
                (false, "certutil", ["-store", "Root", sha1]) => Op::Lookup {
                    user: false,
                    sha1: sha1.to_string(),
                },
                (false, "certutil", ["-user", "-addstore", "Root", path]) => {
                    Op::AddFile(path.to_string())
                }
                (false, "certutil", ["-user", "-delstore", "Root", sha1]) => {
                    Op::Delete(sha1.to_string())
                }
                _ => return result(None, "unknown command"),
            };
            (system.macos, op)
        };

        match op {
            Op::VerifyFile(path) => {
                let trusted = sha1_of_file(&path).is_some_and(|h| self.lock().user.contains(&h));
                self.answer_status(trusted, macos)
            }
            Op::Lookup { user, sha1 } => {
                let sha1 = sha1.to_ascii_lowercase();
                let system = self.lock();
                let store = if user { &system.user } else { &system.machine };
                let found = store.contains(&sha1);
                drop(system);
                self.answer_status(found, macos)
            }
            Op::AddFile(path) => self.change(macos, |system| {
                let Some(sha1) = sha1_of_file(&path) else {
                    return result(Some(1), "cannot read the certificate");
                };
                system.user.insert(sha1.clone());
                if system.machine_wide {
                    system.machine.insert(sha1);
                }
                result(Some(0), "")
            }),
            Op::Delete(sha1) => self.change(macos, |system| {
                let sha1 = sha1.to_ascii_lowercase();
                if !system.user.remove(&sha1) {
                    return if macos {
                        result(
                            Some(44),
                            "The specified item could not be found in the keychain.",
                        )
                    } else {
                        result(
                            Some(-2146885628),
                            "CertUtil: -delstore command FAILED: 0x80092004",
                        )
                    };
                }
                if system.machine_wide {
                    system.machine.insert(sha1);
                }
                result(Some(0), "")
            }),
        }
    }
}

impl FakeRunner {
    /// The answer of a command that asks whether something is trusted.
    fn answer_status(&self, trusted: bool, macos: bool) -> RunResult {
        if self.lock().status_timing_out {
            return RunResult {
                exit_code: None,
                output: "timed out".into(),
                timed_out: true,
            };
        }
        match (trusted, macos) {
            (true, _) => result(Some(0), "ok"),
            (false, true) => result(Some(1), "CSSMERR_TP_NOT_TRUSTED"),
            (false, false) => result(Some(-2146885628), "CertUtil: -store command FAILED"),
        }
    }

    /// An install or a removal: applies the behaviours that were asked for,
    /// then `apply` changes the pretend system.
    fn change(&self, macos: bool, apply: impl FnOnce(&mut FakeSystem) -> RunResult) -> RunResult {
        let (delay, panic_now) = {
            let mut system = self.lock();
            let panic_now = std::mem::take(&mut system.panic_once);
            (system.delay, panic_now)
        };
        if let Some(delay) = delay {
            std::thread::sleep(delay);
        }
        // The lock is not held here, so a panic does not poison it.
        assert!(!panic_now, "the fake system crashed");

        let mut system = self.lock();
        if system.timing_out {
            return RunResult {
                exit_code: None,
                output: "timed out".into(),
                timed_out: true,
            };
        }
        if system.cancelling {
            return if macos {
                result(
                    Some(1),
                    "The authorization was canceled by the user. (-60006)",
                )
            } else {
                result(Some(-2147023673), "CertUtil: the operation was canceled")
            };
        }
        if let Some(reason) = system.refusing.clone() {
            return result(Some(1), &reason);
        }
        if system.ignoring_changes {
            return result(Some(0), "");
        }
        let outcome = apply(&mut system);
        if system.failing_after_changing && outcome.exit_code == Some(0) {
            return result(Some(1), "a warning that does not undo the change");
        }
        outcome
    }
}

/// The core with the fake system instead of the real one, as if it ran on
/// `platform`.
pub fn trust_proxy(platform: Platform, runner: FakeRunner) -> TestProxy {
    TestProxy::start_with(Mode::Passthrough, move |config| {
        config.trust_runner = Some(Arc::new(runner));
        config.trust_platform = Some(platform);
    })
}

/// Sets the simulation of a target of the active set and waits for the list.
pub fn simulate(
    proxy: &TestProxy,
    prefix: &str,
    latency_ms: u32,
    fault: Option<proxy_core::simulation::Fault>,
) -> Vec<(String, proxy_core::simulation::Simulation)> {
    proxy
        .handle
        .send(Command::SetSimulation {
            prefix: prefix.into(),
            simulation: proxy_core::simulation::Simulation { latency_ms, fault },
        })
        .unwrap();
    match proxy.wait_for(|e| matches!(e, Event::SimulationsListed { .. })) {
        Event::SimulationsListed { simulations, .. } => simulations,
        _ => unreachable!(),
    }
}

/// The simulations listed after the targets of the active set.
pub fn simulations(proxy: &TestProxy) -> Vec<(String, proxy_core::simulation::Simulation)> {
    proxy.handle.send(Command::ListTargets).unwrap();
    proxy.wait_for(|e| matches!(e, Event::TargetsListed { .. }));
    match proxy.wait_for(|e| matches!(e, Event::SimulationsListed { .. })) {
        Event::SimulationsListed { simulations, .. } => simulations,
        _ => unreachable!(),
    }
}
