//! Starting the core and talking to it through channels (contracts/core-api.md).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::{mpsc as tokio_mpsc, watch};

use crate::api::{Command, Emitter, Event, ProxyBindError, WarningKind};
use crate::commands::handle_command;
use crate::config::ProxyConfig;
use crate::engine::Shared;
use crate::error::CoreError;
use crate::inspector::Inspector;
use crate::mock::{self, server as mock_server, MockPortError};
use crate::server;
use crate::simulation::Simulations;
use crate::store::Store;
use crate::tls::LocalCa;
use crate::trust::{Platform, SystemRunner};
use crate::upstream::Upstream;

const COMMAND_QUEUE: usize = 256;

/// Why the core could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("port {0} is already in use")]
    PortInUse(u16),
    #[error("could not listen on 127.0.0.1:{port}: {source}")]
    Bind { port: u16, source: std::io::Error },
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// A command could not be queued.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The command queue is full.
    #[error("the core is busy")]
    Busy,
    /// The core has stopped.
    #[error("the core is not running")]
    Closed,
}

/// Handle to a running core: send commands, read events.
pub struct CoreHandle {
    commands: tokio_mpsc::Sender<Command>,
    events: mpsc::Receiver<Event>,
    port: Arc<AtomicU16>,
    ca: Arc<LocalCa>,
    thread: Option<JoinHandle<()>>,
}

impl CoreHandle {
    /// Queues a command without blocking.
    pub fn send(&self, command: Command) -> Result<(), SendError> {
        self.commands.try_send(command).map_err(|e| match e {
            tokio_mpsc::error::TrySendError::Full(_) => SendError::Busy,
            tokio_mpsc::error::TrySendError::Closed(_) => SendError::Closed,
        })
    }

    /// Next pending event, if any; never blocks.
    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Waits up to `timeout` for the next event.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Public certificate of the local CA (PEM), to install in the client.
    pub fn ca_certificate_pem(&self) -> String {
        self.ca.cert_pem().to_string()
    }

    /// Where the public certificate of the local CA lives on disk.
    pub fn ca_certificate_path(&self) -> PathBuf {
        self.ca.cert_path().to_path_buf()
    }

    /// Address the proxy listens on (always `127.0.0.1`); port 0 while it
    /// could not listen (see `run_without_proxy`).
    pub fn local_addr(&self) -> SocketAddr {
        SocketAddr::from((server::LISTEN_IP, self.port.load(Ordering::Relaxed)))
    }

    /// Stops the core and waits for it to finish.
    pub fn shutdown(mut self) {
        let _ = self.commands.try_send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Entry point of the core.
pub struct Core;

impl Core {
    /// Starts the proxy on its own runtime thread. `notify` is called after
    /// every emitted event (a GUI uses it to request a repaint).
    pub fn start(
        config: ProxyConfig,
        notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<CoreHandle, StartError> {
        let store = Store::open(&config.data_dir, config.initial_set.as_deref())?;
        let upstream = Upstream::new(&config.extra_upstream_roots)?;
        let ca = Arc::new(LocalCa::load_or_create(&config.config_dir)?);
        let (event_tx, event_rx) = mpsc::channel();
        let emitter = Emitter::new(event_tx, notify);
        let shared = Arc::new(Shared {
            config_dir: config.config_dir.clone(),
            default_data_dir: config.default_data_dir.clone(),
            unavailable_data_dir: Mutex::new(config.unavailable_data_dir.clone()),
            mode: RwLock::new(config.initial_mode),
            store,
            upstream,
            ca,
            max_body_bytes: config.max_body_bytes,
            emitter,
            inspector: Inspector::default(),
            next_id: AtomicU64::new(1),
            listen_port: Arc::new(AtomicU16::new(0)),
            trust_runner: config
                .trust_runner
                .unwrap_or_else(|| Arc::new(SystemRunner::default())),
            trust_platform: config.trust_platform.unwrap_or_else(Platform::current),
            trust_busy: AtomicBool::new(false),
            simulations: Simulations::default(),
        });
        let (command_tx, command_rx) = tokio_mpsc::channel(COMMAND_QUEUE);
        let (ready_tx, ready_rx) = mpsc::channel();
        let port = config.port;
        let run_without_proxy = config.run_without_proxy;
        let listen_port = Arc::clone(&shared.listen_port);

        let ca = Arc::clone(&shared.ca);
        let thread = std::thread::Builder::new()
            .name("proxy-core".to_string())
            .spawn(move || run(shared, port, run_without_proxy, command_rx, ready_tx))
            .map_err(|e| StartError::Bind { port, source: e })?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(CoreHandle {
                commands: command_tx,
                events: event_rx,
                port: listen_port,
                ca,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => Err(StartError::Bind {
                port,
                source: std::io::Error::other("the core thread ended before binding"),
            }),
        }
    }
}

/// Opens the proxy listener; its real port is remembered when it works.
async fn listen(shared: &Shared, port: u16) -> std::io::Result<tokio::net::TcpListener> {
    let listener = server::bind(port).await?;
    let port = listener.local_addr()?.port();
    shared.listen_port.store(port, Ordering::Relaxed);
    Ok(listener)
}

fn bind_error(e: &std::io::Error) -> ProxyBindError {
    match e.kind() {
        std::io::ErrorKind::AddrInUse => ProxyBindError::InUse,
        _ => ProxyBindError::Other(e.to_string()),
    }
}

/// The two listeners, owned by the command loop.
struct Servers {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    /// The port the proxy was last asked to listen on.
    proxy_port: u16,
    mock: Option<mock_server::Running>,
}

impl Servers {
    fn proxy_running(&self) -> bool {
        self.shared.listen_port.load(Ordering::Relaxed) != 0
    }

    fn serve_proxy(&self, listener: tokio::net::TcpListener) {
        let port = self.shared.listen_port.load(Ordering::Relaxed);
        tokio::spawn(server::serve(
            listener,
            Arc::clone(&self.shared),
            self.stop.subscribe(),
        ));
        self.shared.emitter.emit(Event::Started { port });
    }

    async fn start_proxy(&mut self, port: u16) {
        if self.proxy_running() {
            return;
        }
        self.proxy_port = port;
        match listen(&self.shared, port).await {
            Ok(listener) => self.serve_proxy(listener),
            Err(e) => self.shared.emitter.emit(Event::ProxyFailed {
                port,
                error: bind_error(&e),
            }),
        }
    }

    /// Whether the simulated server may use `port`. The port the proxy could
    /// not open is kept for it, or trying again would fail.
    fn check_mock_port(&self, port: u16) -> Result<(), MockPortError> {
        let proxy = match self.shared.listen_port.load(Ordering::Relaxed) {
            0 => self.proxy_port,
            listening => listening,
        };
        mock::validate_port(port, (proxy != 0).then_some(proxy))
    }

    fn mock_port(&self) -> u16 {
        self.mock
            .as_ref()
            .map_or_else(|| mock::read_port(&self.shared.config_dir), |m| m.port)
    }

    fn report_mock(&self, port: u16, error: Option<MockPortError>) {
        self.shared.emitter.emit(Event::MockServer {
            port,
            running: self.mock.is_some(),
            error,
        });
    }

    fn remember_mock_port(&self, port: u16) {
        if let Err(e) = mock::write_port(&self.shared.config_dir, port) {
            self.shared
                .emitter
                .warn(WarningKind::CommandFailed, format!("save the port: {e}"));
        }
    }

    fn set_mock_port(&self, port: u16) {
        let mut error = None;
        if self.mock.is_none() {
            match self.check_mock_port(port) {
                Ok(()) => self.remember_mock_port(port),
                Err(e) => error = Some(e),
            }
        }
        self.report_mock(self.mock_port(), error);
    }

    async fn start_mock(&mut self, port: u16) {
        if self.mock.is_some() {
            return self.report_mock(self.mock_port(), None);
        }
        if let Err(e) = self.check_mock_port(port) {
            return self.report_mock(self.mock_port(), Some(e));
        }
        self.remember_mock_port(port);
        match mock_server::start(Arc::clone(&self.shared), port).await {
            Ok(running) => {
                self.mock = Some(running);
                self.report_mock(port, None);
            }
            Err(e) => self.report_mock(port, Some(e)),
        }
    }

    async fn stop_mock(&mut self) {
        if let Some(running) = self.mock.take() {
            running.stop().await;
        }
    }
}

fn run(
    shared: Arc<Shared>,
    port: u16,
    run_without_proxy: bool,
    mut commands: tokio_mpsc::Receiver<Command>,
    ready: mpsc::Sender<Result<(), StartError>>,
) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(source) => {
            let _ = ready.send(Err(StartError::Bind { port, source }));
            return;
        }
    };
    runtime.block_on(async {
        let listener = match listen(&shared, port).await {
            Ok(listener) => Ok(listener),
            Err(e) if run_without_proxy => Err(bind_error(&e)),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                let _ = ready.send(Err(StartError::PortInUse(port)));
                return;
            }
            Err(source) => {
                let _ = ready.send(Err(StartError::Bind { port, source }));
                return;
            }
        };
        let _ = ready.send(Ok(()));

        let mut servers = Servers {
            shared: Arc::clone(&shared),
            stop: watch::channel(false).0,
            proxy_port: port,
            mock: None,
        };
        match listener {
            Ok(listener) => servers.serve_proxy(listener),
            Err(error) => shared.emitter.emit(Event::ProxyFailed { port, error }),
        }

        while let Some(command) = commands.recv().await {
            match command {
                Command::Shutdown => break,
                Command::GetMockServer => servers.report_mock(servers.mock_port(), None),
                Command::SetMockPort(port) => servers.set_mock_port(port),
                Command::StartMock { port } => servers.start_mock(port).await,
                Command::StopMock => {
                    servers.stop_mock().await;
                    servers.report_mock(servers.mock_port(), None);
                }
                Command::StartProxy { port } => servers.start_proxy(port).await,
                other => handle_command(&shared, other),
            }
        }
        servers.stop_mock().await;
        let _ = servers.stop.send(true);
        shared.emitter.emit(Event::Stopped);
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
}
