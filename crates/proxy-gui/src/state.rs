//! State of the interface and the rules to update it from core events.

use proxy_core::api::{Command, Event, ResponseSummary, Source, TrafficEntry, WarningKind};
use proxy_core::store::StoredResponse;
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

/// Everything the views need to draw.
#[derive(Debug)]
pub struct AppState {
    pub mode: Mode,
    pub port: Option<u16>,
    pub sets: Vec<String>,
    pub active_set: String,
    pub traffic: Vec<TrafficEntry>,
    pub responses: Vec<ResponseSummary>,
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    pub messages: Vec<UiMessage>,
    pub filter: String,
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
            mode,
            port: None,
            sets: Vec::new(),
            active_set: String::new(),
            traffic: Vec::new(),
            responses: Vec::new(),
            selected: None,
            detail: None,
            messages: Vec::new(),
            filter: String::new(),
        }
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
        Command::GetResponse(key.to_string())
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
                vec![Command::ListSets, Command::ListResponses]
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
                if changed {
                    self.clear_selection();
                }
                vec![Command::ListResponses]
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
        };
        self.push_message(severity, text);
    }
}
