//! State of the interface and the rules to update it from core events.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use proxy_core::api::{
    Command, Event, ProxyBindError, ResponseSummary, SaveOutcome, Source, TrafficEntry, WarningKind,
};
use proxy_core::endpoints::Endpoint;
use proxy_core::inspector::{BodyView, Exchange};
use proxy_core::location::{Plan, Refusal};
use proxy_core::mock::{MockId, MockMethod};
use proxy_core::resend::{ResendError, ResendRequest};
use proxy_core::simulation::{Simulation, SimulationError};
use proxy_core::store::{ClearReport, StoredResponse};
use proxy_core::targets::{Target, TargetError};
use proxy_core::trust::Platform;
use proxy_core::{Mode, StartError};

use crate::ca_trust::TrustUi;
use crate::mock_edit::{describe_mock_error, MockUi};

/// Shown when the port typed for the proxy is not a number.
pub const BAD_PORT: &str = "El puerto debe ser un número entre 0 y 65535.";
/// Most traffic entries kept in memory.
pub const MAX_TRAFFIC: usize = 1000;
/// Most messages kept in memory.
pub const MAX_MESSAGES: usize = 50;

/// How serious a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// A message shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiMessage {
    pub severity: Severity,
    pub text: String,
}

/// Detail of the selected response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub key: String,
    pub recorded: Option<StoredResponse>,
    pub edited: Option<StoredResponse>,
}

/// What the active set holds, the responses that cannot be read included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreCount {
    pub total: usize,
    /// How many have an edit made by hand.
    pub edited: usize,
    /// How many are damaged, so they are not in the list.
    pub unreadable: usize,
}

/// A request and its response, with the bodies already turned into text so
/// that drawing a frame costs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExchangeView {
    pub exchange: Exchange,
    pub request_body: BodyView,
    pub response_body: BodyView,
}

impl ExchangeView {
    pub fn new(exchange: Exchange) -> Self {
        Self {
            request_body: exchange.request.view(),
            response_body: exchange.response.view(),
            exchange,
        }
    }
}

/// The traffic entry whose request and response are shown in the inspector.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Inspected {
    /// No traffic entry is selected.
    #[default]
    Nothing,
    /// Selected; the core has not answered yet.
    Loading(u64),
    Ready(Box<ExchangeView>),
    /// The core no longer remembers it.
    Gone(u64),
}

/// Something the user does that would leave what they are editing. It waits
/// in [`AppState::pending`] when there are unsaved changes (FR-014).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Navigation {
    /// Open a traffic entry in the inspector.
    Inspect(u64),
    /// Open a stored response.
    Select(String),
    /// Make another cache set the active one.
    SelectSet(String),
    /// Delete a cache set; it only asks when it is the active one.
    DeleteSet(String),
    /// Go to another screen.
    Screen(Screen),
    /// Forget the traffic list, the open entry included.
    ClearTraffic,
    /// Use another data folder, as the plan that was confirmed says.
    ChangeDataDir { path: PathBuf, plan: Plan },
    /// Open a simulated endpoint.
    OpenMock(MockId),
    /// Write a new simulated endpoint.
    NewMock { method: MockMethod, path: String },
}

/// What the interface knows about the data folder (spec 009).
#[derive(Debug, Default)]
pub struct DataFolder {
    /// The folder in use; `None` until the core says.
    pub path: Option<PathBuf>,
    pub is_default: bool,
    /// The folder used when none is chosen.
    pub default_dir: Option<PathBuf>,
    /// The chosen folder that was not found.
    pub unavailable: Option<PathBuf>,
    /// What is written in the field for another folder.
    pub typed: String,
    /// The change waiting for the user to confirm it.
    pub confirm: Option<(PathBuf, Plan)>,
    /// A confirmed change that has not finished.
    pub changing: bool,
    /// Why the last attempt was not made.
    pub refusal: Option<String>,
}

/// Spanish, user-facing reason why a folder cannot be chosen.
pub fn describe_refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::NotAbsolute => "Escribe la ruta completa de la carpeta.".to_string(),
        Refusal::Nested => {
            "No puede ser una carpeta que contenga a la actual ni estar dentro de ella.".to_string()
        }
        Refusal::Config => {
            "Esa carpeta se mezcla con la del certificado y expondría su clave privada.".to_string()
        }
        Refusal::Foreign => {
            "La carpeta ya tiene un «sets» o un «state.json» que no son de esta aplicación."
                .to_string()
        }
        Refusal::NotWritable(reason) => format!("No se puede escribir en la carpeta: {reason}."),
    }
}

/// What happened to an edition the user asked to save; the app uses it to
/// close or keep the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftEvent {
    /// The core stored the edition of this key.
    EditSaved { key: String },
    /// The core refused the edition of this key.
    EditRejected { key: String, reason: String },
    /// The core refused the resend that was waiting; `message` says why.
    ResendRejected { message: String },
    /// The resend that was waiting finished: its result is the entry `id`.
    ResendDone { id: u64 },
}

/// Which screen is shown below the mode bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Screen {
    /// Traffic, stored responses and the response editor.
    #[default]
    Main,
    /// Targets, cache sets and the HTTPS certificate.
    Settings,
    /// The simulated back-end.
    Mock,
}

/// The list shown in the left column of the main screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// Live traffic.
    Traffic,
    /// Stored responses of the active set.
    Responses,
}

impl Panel {
    /// The panel that suits `mode`: only replaying is about what is stored.
    pub fn for_mode(mode: Mode) -> Panel {
        match mode {
            Mode::ReplayOnly => Panel::Responses,
            Mode::Record
            | Mode::Passthrough
            | Mode::CacheFallback
            | Mode::Refresh
            | Mode::Selective => Panel::Traffic,
        }
    }
}

/// Whether a listing asked for because of traffic is on the way.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ListRefresh {
    #[default]
    Idle,
    Asked,
    /// Something changed after it was asked: ask again when it arrives.
    AskedAgain,
}

/// Everything the views need to draw.
#[derive(Debug)]
pub struct AppState {
    pub screen: Screen,
    pub mode: Mode,
    pub port: Option<u16>,
    pub sets: Vec<String>,
    pub active_set: String,
    pub traffic: Vec<TrafficEntry>,
    pub responses: Vec<ResponseSummary>,
    /// Counts of the active set, for the button that empties it.
    pub stored: StoreCount,
    /// The set whose emptying is being confirmed, if the window is open.
    pub clear_dialog: Option<String>,
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    /// The traffic entry open in the inspector; it replaces the stored
    /// response in the detail panel while it is set.
    pub inspected: Inspected,
    pub messages: Vec<UiMessage>,
    pub filter: String,
    /// The list the left column shows.
    pub panel: Panel,
    /// Filter text of the stored responses, independent from `filter`.
    pub responses_filter: String,
    /// Key of the stored response the list has to bring into view.
    pub reveal: Option<String>,
    /// Targets of the active set.
    pub targets: Vec<Target>,
    /// Marked endpoints of the active set.
    pub endpoints: Vec<Endpoint>,
    /// What is simulated for the targets of the active set, by prefix.
    pub simulations: Vec<(String, Simulation)>,
    /// How many target lists were applied; the form uses it to know that a
    /// save went through.
    pub target_listings: u64,
    /// How many target commands were refused; the form keeps what the user
    /// typed so it can be corrected.
    pub target_rejections: u64,
    /// What is stored for the entry open in the inspector, once the core has
    /// answered; it tells whether that request already has an edition.
    pub inspected_detail: Option<Detail>,
    /// Whether some draft or editor has changes that were not saved. The app
    /// sets it every frame from its drafts.
    pub dirty: bool,
    /// An action that waits for the user to decide what happens to the
    /// unsaved changes.
    pub pending: Option<Navigation>,
    /// The edition sent to the core, until the core confirms or refuses it.
    awaiting_override: Option<StoredResponse>,
    draft_events: Vec<DraftEvent>,
    /// Entries made by a resend, by their number, with the entry they were
    /// made from. It only lives while the session does.
    pub resent: HashMap<u64, u64>,
    /// The entry the resend that is in flight was made from.
    pub pending_resend: Option<u64>,
    /// The listing of stored responses that traffic is waiting for.
    list_refresh: ListRefresh,
    /// The open response that traffic has just changed.
    refreshed: Option<String>,
    /// Where the public certificate lives; the snippets quote it.
    pub ca_cert_path: Option<PathBuf>,
    /// What the certificate card remembers about the trust in the system.
    pub trust: TrustUi,
    pub data: DataFolder,
    /// The simulated back-end screen.
    pub mock: MockUi,
    /// Why the proxy is not listening, while the rest of the app works.
    pub proxy_error: Option<String>,
}

/// Address the app must use to reach the proxy.
pub fn app_address(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Spanish, user-facing reason why a target was refused.
pub fn describe_target_error(error: &TargetError) -> String {
    match error {
        TargetError::AddressInvalid => {
            "La dirección no es válida; escribe algo como https://api.ejemplo.com".to_string()
        }
        TargetError::AddressNotHttp => {
            "La dirección debe empezar por http:// o https://".to_string()
        }
        TargetError::AddressNoHost => "Falta el servidor en la dirección".to_string(),
        TargetError::AddressHasCredentials => {
            "La dirección no puede incluir usuario ni contraseña".to_string()
        }
        TargetError::AddressHasQueryOrFragment => {
            "La dirección no puede incluir parámetros (?) ni fragmento (#)".to_string()
        }
        TargetError::AddressPointsToProxy => {
            "La dirección apunta al propio proxy; usa la del servidor real".to_string()
        }
        TargetError::PrefixInvalid => {
            "El prefijo debe empezar por «/» y no puede llevar espacios, «?», «#» ni «//»"
                .to_string()
        }
        TargetError::PrefixDuplicated(prefix) => {
            format!("Ya existe un destino con el prefijo «{prefix}»")
        }
        TargetError::NotFound(prefix) => format!("No existe un destino con el prefijo «{prefix}»"),
    }
}

/// Spanish, user-facing reason why a resend was refused.
pub fn describe_resend_error(error: &ResendError) -> String {
    match error {
        ResendError::MethodInvalid => {
            "El método no es válido (por ejemplo GET, POST, PUT o DELETE; CONNECT no se admite)"
                .to_string()
        }
        ResendError::UrlInvalid => {
            "La dirección no es válida; escribe algo como https://api.ejemplo.com/ruta".to_string()
        }
        ResendError::UrlNotHttp => "La dirección debe empezar por http:// o https://".to_string(),
        ResendError::UrlNoHost => "Falta el servidor en la dirección".to_string(),
        ResendError::UrlHasCredentials => {
            "La dirección no puede incluir usuario ni contraseña".to_string()
        }
        ResendError::UrlHasFragment => {
            "La dirección no puede incluir fragmento (#): ningún cliente lo envía".to_string()
        }
        ResendError::UrlPointsToProxy => {
            "La dirección apunta al propio proxy; usa la del servidor real".to_string()
        }
        ResendError::HeaderInvalid(name) => {
            format!("La cabecera «{name}» no es válida en HTTP")
        }
    }
}

/// Spanish, user-facing reason why a simulation was refused.
pub fn describe_simulation_error(error: &SimulationError) -> String {
    match error {
        SimulationError::LatencyTooLong => "La latencia debe estar entre 0 y 60000 ms".to_string(),
        SimulationError::TimeoutOutOfRange => {
            "La espera debe estar entre 1 y 300 segundos".to_string()
        }
        SimulationError::TargetNotFound(prefix) => {
            format!("No existe un destino con el prefijo «{prefix}»")
        }
    }
}

/// Whether an entry passes a list filter: the text, without the spaces around
/// it, is part of «method address status», whatever the case.
pub fn matches_filter(filter: &str, method: &str, url: &str, status: Option<u16>) -> bool {
    let filter = filter.trim();
    filter.is_empty()
        || format!("{method} {url} {}", status.unwrap_or(0))
            .to_lowercase()
            .contains(&filter.to_lowercase())
}

/// What the interface asks for once the core is running.
fn initial_requests() -> Vec<Command> {
    vec![
        Command::ListSets,
        Command::ListResponses,
        Command::ListTargets,
        Command::ListEndpoints,
        Command::CaTrustStatus,
        Command::GetMockServer,
        Command::ListMockEndpoints,
    ]
}

/// The same words as [`describe_start_error`], for a proxy that could not
/// listen while the app runs.
fn describe_bind_error(port: u16, error: &ProxyBindError) -> String {
    match error {
        ProxyBindError::InUse => describe_start_error(&StartError::PortInUse(port)),
        ProxyBindError::Other(reason) => {
            format!("No se pudo escuchar en 127.0.0.1:{port}: {reason}")
        }
    }
}

/// Spanish, user-facing description of a start failure (FR-016).
pub fn describe_start_error(error: &StartError) -> String {
    match error {
        StartError::PortInUse(port) => format!(
            "El puerto {port} ya está en uso por otro programa. Elige otro puerto e inténtalo de nuevo."
        ),
        StartError::Bind { port, source } => {
            format!("No se pudo escuchar en 127.0.0.1:{port}: {source}")
        }
        StartError::Core(e) => format!("No se pudo iniciar el proxy: {e}"),
    }
}

impl AppState {
    pub fn new(mode: Mode) -> Self {
        Self {
            screen: Screen::default(),
            mode,
            port: None,
            sets: Vec::new(),
            active_set: String::new(),
            traffic: Vec::new(),
            responses: Vec::new(),
            stored: StoreCount::default(),
            clear_dialog: None,
            endpoints: Vec::new(),
            selected: None,
            detail: None,
            inspected: Inspected::Nothing,
            messages: Vec::new(),
            filter: String::new(),
            panel: Panel::for_mode(mode),
            responses_filter: String::new(),
            reveal: None,
            targets: Vec::new(),
            simulations: Vec::new(),
            target_listings: 0,
            target_rejections: 0,
            inspected_detail: None,
            dirty: false,
            pending: None,
            awaiting_override: None,
            draft_events: Vec::new(),
            resent: HashMap::new(),
            pending_resend: None,
            list_refresh: ListRefresh::Idle,
            refreshed: None,
            ca_cert_path: None,
            trust: TrustUi::new(Platform::current()),
            data: DataFolder::default(),
            mock: MockUi::default(),
            proxy_error: None,
        }
    }

    /// Whether the screen in view is replaced by the proxy error: the
    /// simulated back-end does not need the proxy.
    pub fn shows_proxy_error(&self) -> bool {
        self.proxy_error.is_some() && self.screen != Screen::Mock
    }

    /// «Reintentar»: listen for the proxy on the port typed, or say why not.
    pub fn retry_proxy(&mut self, typed: &str) -> Option<Command> {
        match typed.trim().parse::<u16>() {
            Ok(port) => Some(Command::StartProxy { port }),
            Err(_) => {
                self.proxy_error = Some(BAD_PORT.to_string());
                None
            }
        }
    }

    /// What is simulated for the target with this prefix.
    pub fn simulation_of(&self, prefix: &str) -> Simulation {
        self.simulations
            .iter()
            .find(|(p, _)| p == prefix)
            .map(|(_, simulation)| *simulation)
            .unwrap_or_default()
    }

    /// Targets of the active set that skip the certificate check, so the
    /// views can keep them in sight (SC-010).
    pub fn unverified_targets(&self) -> Vec<&Target> {
        self.targets.iter().filter(|t| !t.verify_tls).collect()
    }

    /// Adds a message, dropping the oldest ones beyond [`MAX_MESSAGES`].
    pub fn push_message(&mut self, severity: Severity, text: impl Into<String>) {
        self.messages.push(UiMessage {
            severity,
            text: text.into(),
        });
        if self.messages.len() > MAX_MESSAGES {
            self.messages.remove(0);
        }
    }

    /// Selects a response; returns the command that loads its detail.
    pub fn select(&mut self, key: &str) -> Command {
        self.selected = Some(key.to_string());
        self.detail = None;
        self.inspected = Inspected::Nothing;
        self.inspected_detail = None;
        Command::GetResponse(key.to_string())
    }

    /// Opens a traffic entry in the inspector; returns the command that loads
    /// its request and response.
    pub fn inspect(&mut self, id: u64) -> Command {
        self.selected = None;
        self.detail = None;
        self.inspected = Inspected::Loading(id);
        self.inspected_detail = None;
        Command::GetExchange(id)
    }

    /// Key of the request of the entry open in the inspector, when it is
    /// loaded and has one.
    pub fn inspected_key(&self) -> Option<&str> {
        match &self.inspected {
            Inspected::Ready(view) => view.exchange.key.as_deref(),
            _ => None,
        }
    }

    /// The command that asks what is stored for the open entry, so the editor
    /// knows whether it starts from an edition (FR-008).
    pub fn request_edition(&self) -> Option<Command> {
        self.inspected_key()
            .map(|key| Command::GetResponse(key.to_string()))
    }

    /// Sends an edition to the core and remembers it until the core answers.
    pub fn save_override(&mut self, response: StoredResponse) -> Command {
        self.awaiting_override = Some(response.clone());
        Command::SaveOverride {
            key: response.key.clone(),
            response: Box::new(response),
        }
    }

    /// Sends an edited request again and remembers which entry it came from,
    /// to know its result when it arrives.
    pub fn resend(&mut self, request: ResendRequest) -> Command {
        self.pending_resend = Some(request.from);
        Command::Resend(Box::new(request))
    }

    /// What happened to the editions saved since the last call.
    pub fn take_draft_events(&mut self) -> Vec<DraftEvent> {
        std::mem::take(&mut self.draft_events)
    }

    /// Whether `navigation` would leave what is open now.
    fn leaves(&self, navigation: &Navigation) -> bool {
        match navigation {
            Navigation::Inspect(id) => self.inspected_id() != Some(*id),
            Navigation::Select(key) => {
                self.selected.as_deref() != Some(key.as_str())
                    || !matches!(self.inspected, Inspected::Nothing)
            }
            Navigation::SelectSet(name) => *name != self.active_set,
            Navigation::DeleteSet(name) => *name == self.active_set,
            Navigation::Screen(screen) => *screen != self.screen,
            Navigation::ChangeDataDir { .. } | Navigation::NewMock { .. } => true,
            Navigation::OpenMock(id) => {
                self.mock.draft.as_ref().and_then(|d| d.original.as_ref()) != Some(id)
            }
            // A saved response that is open stays.
            Navigation::ClearTraffic => !matches!(self.inspected, Inspected::Nothing),
        }
    }

    /// Does what the user asked, unless it would lose unsaved changes: then it
    /// waits in [`AppState::pending`] and nothing happens yet (FR-014).
    pub fn navigate(&mut self, navigation: Navigation) -> Vec<Command> {
        if self.dirty && self.leaves(&navigation) {
            self.pending = Some(navigation);
            return Vec::new();
        }
        self.run(navigation)
    }

    /// The user chose to lose the changes: does the action that was waiting.
    pub fn confirm_pending(&mut self) -> Vec<Command> {
        let Some(navigation) = self.pending.take() else {
            return Vec::new();
        };
        self.dirty = false;
        self.run(navigation)
    }

    /// The user chose to keep editing: forgets the action that was waiting.
    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }

    fn run(&mut self, navigation: Navigation) -> Vec<Command> {
        // Going anywhere makes the result of a resend in flight nobody's business.
        self.pending_resend = None;
        match navigation {
            Navigation::Inspect(id) => vec![self.inspect(id)],
            Navigation::Select(key) => {
                // Coming from the inspector, the row may be anywhere in the
                // list; a click in the list itself must not move it.
                if !matches!(self.inspected, Inspected::Nothing) {
                    self.reveal = Some(key.clone());
                }
                self.panel = Panel::Responses;
                vec![self.select(&key)]
            }
            Navigation::SelectSet(name) => vec![Command::SelectSet(name)],
            Navigation::DeleteSet(name) => vec![Command::DeleteSet(name)],
            Navigation::Screen(screen) => {
                self.screen = screen;
                Vec::new()
            }
            Navigation::ClearTraffic => vec![Command::ClearTraffic],
            Navigation::ChangeDataDir { path, plan } => {
                self.data.changing = true;
                vec![Command::ChangeDataDir { path, plan }]
            }
            Navigation::OpenMock(id) => {
                self.mock.open(&id);
                Vec::new()
            }
            Navigation::NewMock { method, path } => {
                self.mock.open_new(method, &path);
                Vec::new()
            }
        }
    }

    /// Id of the traffic entry open in the inspector, if any.
    pub fn inspected_id(&self) -> Option<u64> {
        match &self.inspected {
            Inspected::Nothing => None,
            Inspected::Loading(id) | Inspected::Gone(id) => Some(*id),
            Inspected::Ready(view) => Some(view.exchange.id),
        }
    }

    /// Asks what choosing `path` would do.
    pub fn inspect_data_dir(&mut self, path: PathBuf) -> Command {
        self.data.refusal = None;
        Command::InspectDataDir { path }
    }

    /// The user confirmed the change of folder.
    pub fn confirm_data_dir(&mut self) -> Vec<Command> {
        match self.data.confirm.take() {
            Some((path, plan)) => self.navigate(Navigation::ChangeDataDir { path, plan }),
            None => Vec::new(),
        }
    }

    fn apply_data_dir_plan(&mut self, path: PathBuf, plan: Plan) -> Vec<Command> {
        match plan {
            // Choosing the folder in use is how a missing one is forgotten.
            Plan::Same if self.data.unavailable.is_some() => {
                return vec![Command::ChangeDataDir { path, plan }];
            }
            Plan::Same => self.data.typed.clear(),
            Plan::Refused(refusal) => self.data.refusal = Some(describe_refusal(&refusal)),
            Plan::Copy | Plan::UseExisting => self.data.confirm = Some((path, plan)),
        }
        Vec::new()
    }

    /// The data is now another: nothing open or filtered belongs to it.
    fn apply_data_dir_changed(&mut self) {
        self.data.changing = false;
        self.data.confirm = None;
        self.data.refusal = None;
        self.data.typed.clear();
        self.clear_selection();
        self.inspected_detail = None;
        self.clear_dialog = None;
        self.responses_filter.clear();
        self.reveal = None;
        self.mock.forget_endpoints();
    }

    /// Opens the confirmation to empty the active set. It sends nothing.
    pub fn open_clear_dialog(&mut self) {
        self.clear_dialog = Some(self.active_set.clone());
    }

    /// Whether emptying now would lose changes: only the editor of a stored
    /// response closes with it; a traffic entry and its drafts stay.
    pub fn clear_would_lose_edits(&self) -> bool {
        self.dirty && self.selected.is_some() && matches!(self.inspected, Inspected::Nothing)
    }

    /// Closes the confirmation without doing anything.
    pub fn cancel_clear(&mut self) {
        self.clear_dialog = None;
    }

    /// The user confirmed: empties the set the window named.
    pub fn confirm_clear(&mut self) -> Option<Command> {
        self.clear_dialog
            .take()
            .map(|set| Command::ClearResponses { set })
    }

    /// Tells how the emptying ended and forgets what no longer exists.
    fn apply_cleared(&mut self, set: &str, report: ClearReport) -> Vec<Command> {
        if report.remaining == 0 {
            self.push_message(
                Severity::Info,
                format!(
                    "Se {} del conjunto «{set}»",
                    match report.removed {
                        1 => "eliminó 1 respuesta".to_string(),
                        n => format!("eliminaron {n} respuestas"),
                    }
                ),
            );
        } else {
            self.push_message(
                Severity::Error,
                format!(
                    "Se eliminaron {}; quedaron {}: {}",
                    report.removed,
                    report.remaining,
                    report.reason.unwrap_or_default()
                ),
            );
        }
        if set != self.active_set {
            return Vec::new();
        }
        if report.remaining == 0 {
            self.clear_selection();
            self.inspected_detail = None;
            return Vec::new();
        }
        // The open response may have lost only one of its two files.
        let open = self
            .selected
            .clone()
            .or_else(|| self.inspected_key().map(str::to_string));
        open.map(Command::GetResponse).into_iter().collect()
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.detail = None;
    }

    /// Traffic entries matching the filter text (case-insensitive).
    pub fn visible_traffic(&self) -> Vec<&TrafficEntry> {
        self.traffic
            .iter()
            .filter(|t| matches_filter(&self.filter, &t.method, &t.url, t.status))
            .collect()
    }

    /// Stored responses matching their own filter text.
    pub fn visible_responses(&self) -> Vec<&ResponseSummary> {
        self.responses
            .iter()
            .filter(|r| matches_filter(&self.responses_filter, &r.method, &r.url, Some(r.status)))
            .collect()
    }

    /// Whether the selected response is in the list but the filter hides it.
    pub fn selected_hidden_by_filter(&self) -> bool {
        self.selected.as_ref().is_some_and(|key| {
            self.responses.iter().any(|r| &r.key == key)
                && !self.visible_responses().iter().any(|r| &r.key == key)
        })
    }

    /// Empties the filter of the stored responses and asks the list to bring
    /// the selected one into view.
    pub fn clear_responses_filter(&mut self) {
        self.responses_filter.clear();
        self.reveal = self.selected.clone();
    }

    /// Number of traffic entries served from the cache or an edit.
    pub fn hits(&self) -> usize {
        self.traffic
            .iter()
            .filter(|t| matches!(t.source, Source::Cache | Source::Override))
            .count()
    }

    /// Applies an event and returns the commands that should follow.
    pub fn apply(&mut self, event: Event) -> Vec<Command> {
        match event {
            Event::Started { port } => {
                self.port = Some(port);
                self.proxy_error = None;
                initial_requests()
            }
            Event::ProxyFailed { port, error } => {
                self.port = None;
                self.proxy_error = Some(describe_bind_error(port, &error));
                initial_requests()
            }
            Event::MockServer {
                port,
                running,
                error,
            } => {
                self.mock.server(port, running, error);
                Vec::new()
            }
            Event::MockEndpointsListed { set, endpoints } => {
                if set == self.active_set {
                    self.mock.listed(endpoints);
                }
                Vec::new()
            }
            Event::MockEndpointSaved { endpoint } => {
                if let Some(draft) = &mut self.mock.draft {
                    draft.saved(&endpoint);
                }
                Vec::new()
            }
            Event::MockEndpointRejected { id, error } => {
                let shown = self
                    .mock
                    .draft
                    .as_mut()
                    .is_some_and(|draft| draft.rejected(error));
                if !shown {
                    self.push_message(
                        Severity::Error,
                        format!(
                            "{} {}: {}",
                            id.method.as_str(),
                            id.path,
                            describe_mock_error(error)
                        ),
                    );
                }
                Vec::new()
            }
            Event::MockRequest(request) => {
                self.mock.received(request);
                Vec::new()
            }
            Event::ModeChanged(mode) => {
                // Hearing the same mode again keeps the panel the user picked.
                if mode != self.mode {
                    self.panel = Panel::for_mode(mode);
                }
                self.mode = mode;
                Vec::new()
            }
            Event::Traffic(entry) => self.apply_traffic(entry),
            Event::SetsListed { sets, active } => {
                let changed = active != self.active_set;
                self.sets = sets;
                self.active_set = active;
                let mut follow_up = vec![Command::ListResponses];
                if changed {
                    self.clear_selection();
                    self.inspected_detail = None;
                    self.stored = StoreCount::default();
                    self.clear_dialog = None;
                    // The targets belong to the set: show none until the new ones arrive.
                    self.targets.clear();
                    self.simulations.clear();
                    follow_up.push(Command::ListTargets);
                    self.endpoints.clear();
                    follow_up.push(Command::ListEndpoints);
                    self.mock.forget_endpoints();
                    follow_up.push(Command::ListMockEndpoints);
                }
                follow_up
            }
            Event::ResponsesListed(list) => {
                self.responses = list;
                if let Some(key) = &self.selected {
                    if !self.responses.iter().any(|r| &r.key == key) {
                        self.clear_selection();
                    }
                }
                let waiting = std::mem::take(&mut self.list_refresh) == ListRefresh::AskedAgain;
                if waiting {
                    self.ask_for_the_list().into_iter().collect()
                } else {
                    Vec::new()
                }
            }
            Event::StoreCounted {
                set,
                total,
                edited,
                unreadable,
            } => {
                if set == self.active_set {
                    self.stored = StoreCount {
                        total,
                        edited,
                        unreadable,
                    };
                }
                Vec::new()
            }
            Event::ResponsesCleared { set, report } => self.apply_cleared(&set, report),
            Event::ResponseDetail {
                key,
                recorded,
                edited,
            } => {
                let detail = Detail {
                    key,
                    recorded: recorded.map(|b| *b),
                    edited: edited.map(|b| *b),
                };
                if self.selected.as_deref() == Some(detail.key.as_str()) {
                    self.detail = Some(detail.clone());
                }
                if self.inspected_key() == Some(detail.key.as_str()) {
                    self.inspected_detail = Some(detail.clone());
                }
                self.confirm_saved(&detail);
                Vec::new()
            }
            Event::ExchangeDetail { id, exchange } => {
                // An answer for an entry the user has already left is ignored.
                if self.inspected_id() == Some(id) {
                    self.inspected = match exchange {
                        Some(exchange) => Inspected::Ready(Box::new(ExchangeView::new(*exchange))),
                        None => Inspected::Gone(id),
                    };
                }
                Vec::new()
            }
            Event::OverrideRejected { key, reason } => {
                self.push_message(Severity::Error, format!("Edición rechazada: {reason}"));
                if self
                    .awaiting_override
                    .as_ref()
                    .is_some_and(|sent| sent.key == key)
                {
                    self.awaiting_override = None;
                    self.draft_events
                        .push(DraftEvent::EditRejected { key, reason });
                }
                Vec::new()
            }
            Event::CaExported { path } => {
                self.push_message(
                    Severity::Info,
                    format!("Certificado exportado a {}", path.display()),
                );
                Vec::new()
            }
            Event::TrafficCleared => {
                self.traffic.clear();
                self.resent.clear();
                self.pending_resend = None;
                self.inspected = Inspected::Nothing;
                self.inspected_detail = None;
                Vec::new()
            }
            Event::DataDir {
                path,
                is_default,
                unavailable,
            } => {
                // Also the answer to choosing the folder already in use.
                if self.data.unavailable.is_some() && unavailable.is_none() {
                    self.data.typed.clear();
                }
                self.data.path = Some(path);
                self.data.is_default = is_default;
                self.data.unavailable = unavailable;
                self.data.changing = false;
                Vec::new()
            }
            Event::DataDirPlan { path, plan } => self.apply_data_dir_plan(path, plan),
            Event::DataDirChanged => {
                self.apply_data_dir_changed();
                Vec::new()
            }
            Event::DataDirRefused { reason } => {
                self.data.changing = false;
                let current = self.data.path.as_deref().unwrap_or(Path::new(""));
                self.data.refusal = Some(format!(
                    "No se cambió de carpeta: {reason}. Se sigue usando «{}».",
                    current.display()
                ));
                Vec::new()
            }
            Event::CaTrust(state) => {
                self.trust.apply_state(state);
                Vec::new()
            }
            Event::CaTrustOutcome { action, outcome } => {
                let (severity, text) = self.trust.apply_outcome(action, outcome);
                self.push_message(severity, text);
                Vec::new()
            }
            Event::EndpointsListed { set, endpoints } => {
                if set == self.active_set {
                    self.endpoints = endpoints;
                }
                Vec::new()
            }
            Event::TargetsListed { set, targets } => {
                if set == self.active_set {
                    self.targets = targets;
                    self.target_listings += 1;
                }
                Vec::new()
            }
            Event::TargetRejected { prefix, error } => {
                self.target_rejections += 1;
                self.push_message(
                    Severity::Error,
                    format!(
                        "Destino «{prefix}» rechazado: {}",
                        describe_target_error(&error)
                    ),
                );
                Vec::new()
            }
            Event::SimulationsListed { set, simulations } => {
                if set == self.active_set {
                    self.simulations = simulations;
                }
                Vec::new()
            }
            Event::SimulationRejected { prefix, error } => {
                self.push_message(
                    Severity::Error,
                    format!(
                        "Simulación de «{prefix}» rechazada: {}",
                        describe_simulation_error(&error)
                    ),
                );
                Vec::new()
            }
            Event::Warning { kind, message } => {
                // The listing that was awaited may be what failed.
                if kind == WarningKind::CommandFailed {
                    self.list_refresh = ListRefresh::Idle;
                }
                self.apply_warning(kind, &message);
                Vec::new()
            }
            Event::Resent { from, id } => {
                self.resent.insert(id, from);
                if self.pending_resend == Some(from) {
                    self.pending_resend = None;
                    self.draft_events.push(DraftEvent::ResendDone { id });
                }
                Vec::new()
            }
            Event::ResendRejected { error } => {
                let text = describe_resend_error(&error);
                self.push_message(Severity::Error, format!("Reenvío rechazado: {text}"));
                if self.pending_resend.take().is_some() {
                    self.draft_events
                        .push(DraftEvent::ResendRejected { message: text });
                }
                Vec::new()
            }
            Event::Stopped => {
                self.port = None;
                Vec::new()
            }
        }
    }

    /// Recognises the edition that was sent to the core when it comes back:
    /// the same response under the same key (the core only adds `edited_at`).
    fn confirm_saved(&mut self, detail: &Detail) {
        let confirmed = self.awaiting_override.as_ref().is_some_and(|sent| {
            sent.key == detail.key
                && detail
                    .edited
                    .as_ref()
                    .is_some_and(|stored| stored.response == sent.response)
        });
        if confirmed {
            self.awaiting_override = None;
            self.push_message(
                Severity::Info,
                format!("Edición guardada en el conjunto «{}»", self.active_set),
            );
            self.draft_events.push(DraftEvent::EditSaved {
                key: detail.key.clone(),
            });
        }
    }

    fn apply_traffic(&mut self, entry: TrafficEntry) -> Vec<Command> {
        // A fault the user asked for is not news, and an app that retries
        // would fill the messages with it.
        let asked_for = entry
            .simulated
            .is_some_and(|s| s.cancelled || s.simulation.fault.is_some());
        if entry.source == Source::Error && !asked_for {
            let text = match entry.status {
                Some(504) => format!("Sin respuesta en caché para {}", entry.url),
                Some(502) => format!("Fallo de red al pedir {}", entry.url),
                Some(404) => format!("Sin destino configurado para {}", entry.url),
                Some(508) => format!("El destino de {} apunta al propio proxy", entry.url),
                _ => format!("Error al procesar {}", entry.url),
            };
            self.push_message(Severity::Error, text);
        }
        // Only these change what is stored; the core writes before it emits
        // the entry, so what is asked for now already has it.
        let changed = matches!(
            entry.save,
            SaveOutcome::Stored
                | SaveOutcome::Updated
                | SaveOutcome::KeptAfterError
                | SaveOutcome::NotModified
        );
        let open = entry.key.as_deref().filter(|key| {
            changed
                && (self.selected.as_deref() == Some(*key) || self.inspected_key() == Some(*key))
        });
        if let Some(key) = open {
            self.refreshed = Some(key.to_string());
        }
        let mut commands: Vec<Command> = open
            .map(|key| Command::GetResponse(key.to_string()))
            .into_iter()
            .collect();
        self.traffic.push(entry);
        if self.traffic.len() > MAX_TRAFFIC {
            let gone = self.traffic.remove(0);
            self.resent.remove(&gone.id);
        }
        if changed {
            commands.extend(self.ask_for_the_list());
        }
        commands
    }

    /// The key of the open response that traffic changed since the last call.
    pub fn take_refreshed(&mut self) -> Option<String> {
        self.refreshed.take()
    }

    /// Listing reads every file of the set, so traffic has at most one listing
    /// on the way and one waiting.
    fn ask_for_the_list(&mut self) -> Option<Command> {
        match self.list_refresh {
            ListRefresh::Idle => {
                self.list_refresh = ListRefresh::Asked;
                Some(Command::ListResponses)
            }
            ListRefresh::Asked | ListRefresh::AskedAgain => {
                self.list_refresh = ListRefresh::AskedAgain;
                None
            }
        }
    }

    fn apply_warning(&mut self, kind: WarningKind, message: &str) {
        let (severity, text) = match kind {
            WarningKind::BodyTooLarge => (
                Severity::Warning,
                format!("Respuesta demasiado grande, no se guardó: {message}"),
            ),
            WarningKind::UrlLooksSecret => (
                Severity::Warning,
                format!("Dirección con parámetros que parecen secretos: {message}"),
            ),
            WarningKind::CaRejectedByClient => (
                Severity::Error,
                format!(
                    "La app rechazó el certificado del proxy; instálalo desde «Exportar certificado»: {message}"
                ),
            ),
            WarningKind::CorruptEntry => {
                (Severity::Warning, format!("Entrada de caché dañada, se ignora: {message}"))
            }
            WarningKind::CommandFailed => (Severity::Error, message.to_string()),
            WarningKind::CorruptTargets => (
                Severity::Warning,
                format!("Destinos dañados, se ignoran: {message}"),
            ),
            WarningKind::CorruptEndpoints => (
                Severity::Warning,
                format!("Marcas dañadas, se ignoran: {message}"),
            ),
            WarningKind::CorruptMockEndpoints => (
                Severity::Warning,
                format!("End-points simulados dañados, se ignoran: {message}"),
            ),
            WarningKind::UpstreamCertificateRejected => (
                Severity::Error,
                format!(
                    "El certificado del servidor no es de confianza; puedes marcar «No verificar el certificado» en ese destino: {message}"
                ),
            ),
        };
        self.push_message(severity, text);
    }
}
