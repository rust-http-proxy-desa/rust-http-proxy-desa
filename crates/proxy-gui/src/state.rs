//! State of the interface and the rules to update it from core events.

use proxy_core::api::{Command, Event, ResponseSummary, Source, TrafficEntry, WarningKind};
use proxy_core::inspector::{BodyView, Exchange};
use proxy_core::store::StoredResponse;
use proxy_core::targets::{Target, TargetError};
use proxy_core::{Mode, StartError};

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

/// Which screen is shown below the mode bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Screen {
    /// Traffic, stored responses and the response editor.
    #[default]
    Main,
    /// Targets, cache sets and the HTTPS certificate.
    Settings,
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
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    /// The traffic entry open in the inspector; it replaces the stored
    /// response in the detail panel while it is set.
    pub inspected: Inspected,
    pub messages: Vec<UiMessage>,
    pub filter: String,
    /// Targets of the active set.
    pub targets: Vec<Target>,
    /// How many target lists were applied; the form uses it to know that a
    /// save went through.
    pub target_listings: u64,
    /// How many target commands were refused; the form keeps what the user
    /// typed so it can be corrected.
    pub target_rejections: u64,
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
            selected: None,
            detail: None,
            inspected: Inspected::Nothing,
            messages: Vec::new(),
            filter: String::new(),
            targets: Vec::new(),
            target_listings: 0,
            target_rejections: 0,
        }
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
        Command::GetResponse(key.to_string())
    }

    /// Opens a traffic entry in the inspector; returns the command that loads
    /// its request and response.
    pub fn inspect(&mut self, id: u64) -> Command {
        self.selected = None;
        self.detail = None;
        self.inspected = Inspected::Loading(id);
        Command::GetExchange(id)
    }

    /// Id of the traffic entry open in the inspector, if any.
    pub fn inspected_id(&self) -> Option<u64> {
        match &self.inspected {
            Inspected::Nothing => None,
            Inspected::Loading(id) | Inspected::Gone(id) => Some(*id),
            Inspected::Ready(view) => Some(view.exchange.id),
        }
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.detail = None;
    }

    /// Traffic entries matching the filter text (case-insensitive).
    pub fn visible_traffic(&self) -> Vec<&TrafficEntry> {
        let filter = self.filter.to_lowercase();
        self.traffic
            .iter()
            .filter(|t| {
                filter.is_empty()
                    || format!("{} {} {}", t.method, t.url, t.status.unwrap_or(0))
                        .to_lowercase()
                        .contains(&filter)
            })
            .collect()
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
                vec![
                    Command::ListSets,
                    Command::ListResponses,
                    Command::ListTargets,
                ]
            }
            Event::ModeChanged(mode) => {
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
                    // The targets belong to the set: show none until the new ones arrive.
                    self.targets.clear();
                    follow_up.push(Command::ListTargets);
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
                Vec::new()
            }
            Event::ResponseDetail {
                key,
                recorded,
                edited,
            } => {
                if self.selected.as_deref() == Some(key.as_str()) {
                    self.detail = Some(Detail {
                        key,
                        recorded: recorded.map(|b| *b),
                        edited: edited.map(|b| *b),
                    });
                }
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
            Event::OverrideRejected { reason, .. } => {
                self.push_message(Severity::Error, format!("Edición rechazada: {reason}"));
                Vec::new()
            }
            Event::CaExported { path } => {
                self.push_message(
                    Severity::Info,
                    format!("Certificado exportado a {}", path.display()),
                );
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
            Event::Warning { kind, message } => {
                self.apply_warning(kind, &message);
                Vec::new()
            }
            Event::Stopped => {
                self.port = None;
                Vec::new()
            }
        }
    }

    fn apply_traffic(&mut self, entry: TrafficEntry) -> Vec<Command> {
        if entry.source == Source::Error {
            let text = match entry.status {
                Some(504) => format!("Sin respuesta en caché para {}", entry.url),
                Some(502) => format!("Fallo de red al pedir {}", entry.url),
                Some(404) => format!("Sin destino configurado para {}", entry.url),
                Some(508) => format!("El destino de {} apunta al propio proxy", entry.url),
                _ => format!("Error al procesar {}", entry.url),
            };
            self.push_message(Severity::Error, text);
        }
        let refresh = entry.source == Source::Network && entry.mode == Mode::Record;
        self.traffic.push(entry);
        if self.traffic.len() > MAX_TRAFFIC {
            self.traffic.remove(0);
        }
        if refresh {
            vec![Command::ListResponses]
        } else {
            Vec::new()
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
