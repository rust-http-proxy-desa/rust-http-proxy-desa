//! Public types exchanged between the core and its clients (GUI, CLI).
//! See contracts/core-api.md.

use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use crate::endpoints::Endpoint;
use crate::inspector::Exchange;
use crate::location::Plan;
use crate::mock::{MockEndpoint, MockError, MockId, MockPortError};
use crate::mode::Mode;
use crate::resend::{ResendError, ResendRequest};
use crate::simulation::{Simulated, Simulation, SimulationError};
use crate::store::{ClearReport, RefreshFailure, StoredResponse};
use crate::targets::{Target, TargetError};
use crate::trust::{TrustAction, TrustOutcome, TrustState};

/// Where the response of a request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Network,
    Cache,
    Override,
    Error,
    Tunnel,
}

impl Source {
    /// Short label for logs and the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Network => "network",
            Source::Cache => "cache",
            Source::Override => "override",
            Source::Error => "error",
            Source::Tunnel => "tunnel",
        }
    }
}

/// What happened to the stored copy of the response of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Nothing to store: the mode does not record, or the proxy answered by itself.
    NotRecording,
    /// The server answered and the response was stored now.
    Stored,
    /// Record mode: an edit or a recording answered; the network was not used.
    AlreadyStored,
    /// Refresh mode: the response replaced the recording.
    Updated,
    /// Refresh mode: the server answered with an error and the good recording
    /// was kept.
    KeptAfterError,
    /// Refresh mode: `304`, the recording is still what the server has.
    NotModified,
    /// Refresh mode: the network failed and an edit or the recording answered.
    ServedAfterFailure,
    /// Selective mode: the endpoint is not marked, so the request went to the
    /// server and the cache was not touched.
    NotMarked,
    /// Nothing was stored.
    NotStored(NotStoredReason),
}

/// Why the response of a request was not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotStoredReason {
    /// The body is larger than `max_body_bytes`.
    TooLarge,
    /// Writing to the cache failed.
    WriteFailed,
    /// The server did not answer, so there was nothing to store.
    NoResponse,
    /// `206`: only a piece of the response.
    Partial,
    /// `304` with no recording: the server did not send the data.
    NotModified,
}

/// One processed request, as shown in the traffic list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficEntry {
    pub id: u64,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub source: Source,
    pub mode: Mode,
    pub key: Option<String>,
    pub url_warning: bool,
    pub at: String,
    /// What happened to the stored copy of the response.
    pub save: SaveOutcome,
    /// The network problem simulated for this request, if any.
    pub simulated: Option<Simulated>,
}

/// Summary of one stored entry for the responses list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseSummary {
    pub key: String,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub has_override: bool,
    pub url_warning: bool,
    pub recorded_at: Option<String>,
    /// The mark of the recording, also when an edit is shown.
    pub refresh_failure: Option<RefreshFailure>,
}

/// Commands sent by a client to the core.
#[derive(Debug, Clone)]
pub enum Command {
    SetMode(Mode),
    ListSets,
    CreateSet(String),
    SelectSet(String),
    RenameSet {
        from: String,
        to: String,
    },
    DeleteSet(String),
    ListResponses,
    GetResponse(String),
    /// Asks for the request and response of the traffic entry with this id.
    GetExchange(u64),
    SaveOverride {
        key: String,
        response: Box<StoredResponse>,
    },
    DiscardOverride(String),
    DeleteResponse(String),
    /// Removes every recorded response and edit of `set` and nothing else.
    /// The set travels in the command so it is the one the user confirmed.
    ClearResponses {
        set: String,
    },
    ExportCa {
        path: PathBuf,
    },
    /// Asks whether the system trusts the local CA. Read-only; answered with
    /// [`Event::CaTrust`].
    CaTrustStatus,
    /// Makes the system trust the local CA for the current user. Answered with
    /// [`Event::CaTrustOutcome`] and then [`Event::CaTrust`]; it may wait for
    /// the user to authorize it, and meanwhile the core keeps answering.
    InstallCaTrust,
    /// Takes the trust in the local CA away from the current user. Like
    /// [`Command::InstallCaTrust`], and one at a time with it.
    RemoveCaTrust,
    /// Lists the targets of the active set.
    ListTargets,
    /// Lists the marked endpoints of the active set.
    ListEndpoints,
    /// Marks or unmarks an endpoint in the active set.
    SetEndpoint {
        endpoint: Endpoint,
        marked: bool,
    },
    /// Unmarks every endpoint of the active set.
    ClearEndpoints,
    /// Adds a target (`original_prefix: None`) or replaces the one whose prefix
    /// is `original_prefix`, which may also change its prefix.
    SaveTarget {
        original_prefix: Option<String>,
        target: Target,
    },
    /// Removes the target with this prefix from the active set.
    DeleteTarget(String),
    /// Sets what is simulated for the target of the active set with this
    /// prefix; an inactive simulation removes it.
    SetSimulation {
        prefix: String,
        simulation: Simulation,
    },
    /// Turns every simulation off, in every set.
    ClearSimulations,
    /// Sends an edited copy of a request through the proxy, like the app would
    /// (the active mode decides what happens). The answer is a new traffic
    /// entry followed by [`Event::Resent`], or [`Event::ResendRejected`].
    Resend(Box<ResendRequest>),
    /// Forgets the exchanges kept in memory. Nothing saved is touched.
    ClearTraffic,
    /// Asks which data folder is in use.
    GetDataDir,
    /// Asks what choosing this data folder would do. It changes nothing.
    InspectDataDir {
        path: PathBuf,
    },
    /// Changes the data folder. `plan` is what the user confirmed: if it is no
    /// longer what would happen, the change is refused.
    ChangeDataDir {
        path: PathBuf,
        plan: Plan,
    },
    /// Asks for the port and state of the simulated server.
    GetMockServer,
    /// Remembers the port of the simulated server; ignored while it runs.
    SetMockPort(u16),
    StartMock {
        port: u16,
    },
    StopMock,
    /// Lists the simulated endpoints of the active set.
    ListMockEndpoints,
    /// Creates an endpoint (`original: None`) or replaces that one.
    SaveMockEndpoint {
        original: Option<MockId>,
        endpoint: MockEndpoint,
    },
    DeleteMockEndpoint(MockId),
    /// Tries to listen for the proxy again; does nothing if it already does.
    StartProxy {
        port: u16,
    },
    Shutdown,
}

/// Kinds of non-fatal warnings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningKind {
    BodyTooLarge,
    UrlLooksSecret,
    CaRejectedByClient,
    CorruptEntry,
    CommandFailed,
    /// `targets.json` of the active set is unreadable or breaks the rules.
    CorruptTargets,
    /// `endpoints.json` of the active set is unreadable or breaks the rules.
    CorruptEndpoints,
    /// `mock-endpoints.json` of the active set is unreadable or invalid.
    CorruptMockEndpoints,
    /// A target with certificate verification on reached a server whose
    /// certificate is not trusted.
    UpstreamCertificateRejected,
}

/// Why the proxy could not listen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyBindError {
    InUse,
    Other(String),
}

/// One request received by the simulated server. It holds no header and
/// nothing of the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockRequest {
    pub at: String,
    pub method: String,
    /// With its query.
    pub path: String,
    pub status: u16,
    /// Whether an endpoint was defined for it.
    pub matched: bool,
}

/// Events emitted by the core.
#[derive(Debug, Clone)]
pub enum Event {
    Started {
        port: u16,
    },
    ModeChanged(Mode),
    Traffic(TrafficEntry),
    SetsListed {
        sets: Vec<String>,
        active: String,
    },
    ResponsesListed(Vec<ResponseSummary>),
    /// How many responses `set` holds, the ones that cannot be read included.
    /// It follows every [`Event::ResponsesListed`].
    StoreCounted {
        set: String,
        total: usize,
        edited: usize,
        unreadable: usize,
    },
    /// Answer to [`Command::ClearResponses`], also when something remained.
    ResponsesCleared {
        set: String,
        report: ClearReport,
    },
    ResponseDetail {
        key: String,
        recorded: Option<Box<StoredResponse>>,
        edited: Option<Box<StoredResponse>>,
    },
    /// Answer to [`Command::GetExchange`]; `None` when the exchange is no
    /// longer kept (the inspector only remembers the most recent ones).
    ExchangeDetail {
        id: u64,
        exchange: Option<Box<Exchange>>,
    },
    OverrideRejected {
        key: String,
        reason: String,
    },
    CaExported {
        path: PathBuf,
    },
    /// Whether the system trusts the local CA.
    CaTrust(TrustState),
    /// How an install or removal ended. It comes **before** the [`Event::CaTrust`]
    /// that carries the state checked afterwards.
    CaTrustOutcome {
        action: TrustAction,
        outcome: TrustOutcome,
    },
    /// Marked endpoints of `set` (the active one), sorted.
    EndpointsListed {
        set: String,
        endpoints: Vec<Endpoint>,
    },
    /// Targets of `set` (the active one), sorted by prefix.
    TargetsListed {
        set: String,
        targets: Vec<Target>,
    },
    /// A target command was refused; nothing changed. `prefix` is the one the
    /// user tried to save or delete, exactly as typed.
    TargetRejected {
        prefix: String,
        error: TargetError,
    },
    /// The simulations of the targets of `set` (the active one), by prefix.
    /// It follows every [`Event::TargetsListed`] and every change.
    SimulationsListed {
        set: String,
        simulations: Vec<(String, Simulation)>,
    },
    /// A simulation was refused; nothing changed.
    SimulationRejected {
        prefix: String,
        error: SimulationError,
    },
    Warning {
        kind: WarningKind,
        message: String,
    },
    /// A resend was sent and its result is the traffic entry `id` (already
    /// emitted as [`Event::Traffic`]).
    Resent {
        from: u64,
        id: u64,
    },
    /// A resend was refused before sending anything: no entry was made.
    ResendRejected {
        error: ResendError,
    },
    /// Answer to [`Command::ClearTraffic`]: every entry emitted before it is
    /// gone.
    TrafficCleared,
    DataDir {
        path: PathBuf,
        is_default: bool,
        /// The chosen folder that was not available at startup.
        unavailable: Option<PathBuf>,
    },
    /// Answer to [`Command::InspectDataDir`].
    DataDirPlan {
        path: PathBuf,
        plan: Plan,
    },
    /// The data folder changed; the new contents follow.
    DataDirChanged,
    /// The change was not made and nothing is different.
    DataDirRefused {
        reason: String,
    },
    /// Port and state of the simulated server; `error` says why the last
    /// request about it was refused.
    MockServer {
        port: u16,
        running: bool,
        error: Option<MockPortError>,
    },
    /// Simulated endpoints of `set` (the active one), sorted.
    MockEndpointsListed {
        set: String,
        endpoints: Vec<MockEndpoint>,
    },
    MockEndpointSaved {
        endpoint: MockEndpoint,
    },
    /// Nothing changed.
    MockEndpointRejected {
        id: MockId,
        error: MockError,
    },
    MockRequest(MockRequest),
    /// The proxy could not listen; only with `run_without_proxy`.
    ProxyFailed {
        port: u16,
        error: ProxyBindError,
    },
    Stopped,
}

/// Sends events to the client and wakes it up (e.g. to repaint a window).
#[derive(Clone)]
pub(crate) struct Emitter {
    tx: mpsc::Sender<Event>,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Emitter {
    pub(crate) fn new(
        tx: mpsc::Sender<Event>,
        notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self { tx, notify }
    }

    pub(crate) fn emit(&self, event: Event) {
        // The client may have gone away; that is not an error for the core.
        let _ = self.tx.send(event);
        if let Some(notify) = &self.notify {
            notify();
        }
    }

    pub(crate) fn warn(&self, kind: WarningKind, message: impl Into<String>) {
        self.emit(Event::Warning {
            kind,
            message: message.into(),
        });
    }
}
