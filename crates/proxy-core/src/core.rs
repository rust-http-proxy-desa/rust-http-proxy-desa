//! Starting the core and talking to it through channels (contracts/core-api.md).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::{mpsc as tokio_mpsc, watch};

use crate::api::{Command, Emitter, Event};
use crate::commands::handle_command;
use crate::config::ProxyConfig;
use crate::engine::Shared;
use crate::error::CoreError;
use crate::inspector::Inspector;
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
    addr: SocketAddr,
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

    /// Address the proxy listens on (always `127.0.0.1`).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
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
            listen_port: AtomicU16::new(0),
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

        let ca = Arc::clone(&shared.ca);
        let thread = std::thread::Builder::new()
            .name("proxy-core".to_string())
            .spawn(move || run(shared, port, command_rx, ready_tx))
            .map_err(|e| StartError::Bind { port, source: e })?;

        match ready_rx.recv() {
            Ok(Ok(addr)) => Ok(CoreHandle {
                commands: command_tx,
                events: event_rx,
                addr,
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

fn run(
    shared: Arc<Shared>,
    port: u16,
    mut commands: tokio_mpsc::Receiver<Command>,
    ready: mpsc::Sender<Result<SocketAddr, StartError>>,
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
        let listener = match server::bind(port).await {
            Ok(listener) => listener,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                let _ = ready.send(Err(StartError::PortInUse(port)));
                return;
            }
            Err(source) => {
                let _ = ready.send(Err(StartError::Bind { port, source }));
                return;
            }
        };
        let addr = match listener.local_addr() {
            Ok(addr) => addr,
            Err(source) => {
                let _ = ready.send(Err(StartError::Bind { port, source }));
                return;
            }
        };
        shared.listen_port.store(addr.port(), Ordering::Relaxed);
        let _ = ready.send(Ok(addr));
        shared.emitter.emit(Event::Started { port: addr.port() });

        let (stop_tx, stop_rx) = watch::channel(false);
        tokio::spawn(server::serve(listener, Arc::clone(&shared), stop_rx));

        while let Some(command) = commands.recv().await {
            if matches!(command, Command::Shutdown) {
                break;
            }
            handle_command(&shared, command);
        }
        let _ = stop_tx.send(true);
        shared.emitter.emit(Event::Stopped);
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
}
