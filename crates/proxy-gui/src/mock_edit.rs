//! State of the simulated back-end screen: the server, the endpoints, the one
//! being written and the requests received (spec 012). No drawing here.

use std::collections::VecDeque;

use proxy_core::api::{Command, MockRequest};
use proxy_core::mock::{
    same_id, suggested_path, MockEndpoint, MockError, MockId, MockMethod, MockPortError,
    PathProblem, DEFAULT_MOCK_PORT, MIN_MOCK_PORT,
};

/// Most requests kept in memory.
pub const MAX_REQUESTS: usize = 500;
/// Shown after a save.
pub const SAVED_NOTICE: &str = "Guardado. Se aplica desde la próxima petición.";

/// Which list the left column shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MockTab {
    #[default]
    Endpoints,
    Requests,
}

/// Spanish description of a refused save or delete.
pub fn describe_mock_error(error: MockError) -> &'static str {
    match error {
        MockError::PathInvalid(PathProblem::NoLeadingSlash) => "La ruta debe empezar por «/».",
        MockError::PathInvalid(PathProblem::BadCharacter) => {
            "La ruta no puede tener espacios, «?» ni «#»."
        }
        MockError::PathInvalid(PathProblem::EmptySegment) => "La ruta no puede tener «//».",
        MockError::PathInvalid(PathProblem::UnnamedParameter) => {
            "Cada «:» necesita un nombre, como «:id»."
        }
        MockError::StatusInvalid => "El estado debe ser un número entre 200 y 599.",
        MockError::Duplicated => "Ya existe un end-point con ese verbo y esa ruta.",
        MockError::NotFound => "El end-point ya no existe: se borró o cambió.",
    }
}

/// Spanish description of why `port` cannot be used.
pub fn describe_port_error(port: u16, error: &MockPortError) -> String {
    match error {
        MockPortError::OutOfRange => {
            format!("El puerto debe estar entre {MIN_MOCK_PORT} y 65535.")
        }
        MockPortError::UsedByProxy => format!("El puerto {port} ya lo usa el proxy."),
        MockPortError::InUse => {
            format!("El puerto {port} ya lo usa otro programa. Elige otro.")
        }
        MockPortError::Bind(reason) => format!("No se pudo abrir el puerto {port}: {reason}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Fields {
    method: MockMethod,
    path: String,
    status: String,
    body: String,
}

impl Fields {
    fn of(endpoint: &MockEndpoint) -> Self {
        Self {
            method: endpoint.method,
            path: endpoint.path.clone(),
            status: endpoint.status.to_string(),
            body: endpoint.body.clone(),
        }
    }
}

/// The endpoint open in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// The one being changed; `None` for a new one.
    pub original: Option<MockId>,
    pub method: MockMethod,
    pub path: String,
    /// As typed.
    pub status: String,
    pub body: String,
    baseline: Fields,
    /// Why the last save was not made.
    pub error: Option<String>,
    saved: bool,
    sent: bool,
    /// Tells one draft from the next, so their text fields share no history.
    pub serial: u64,
}

impl Draft {
    fn open(original: Option<MockId>, fields: Fields, serial: u64) -> Self {
        Self {
            original,
            method: fields.method,
            path: fields.path.clone(),
            status: fields.status.clone(),
            body: fields.body.clone(),
            baseline: fields,
            error: None,
            saved: false,
            sent: false,
            serial,
        }
    }

    /// An endpoint that does not exist yet.
    pub fn new(method: MockMethod, path: &str) -> Self {
        let fields = Fields {
            method,
            path: path.to_string(),
            status: "200".to_string(),
            body: String::new(),
        };
        Self::open(None, fields, 0)
    }

    /// One that exists.
    pub fn edit(endpoint: &MockEndpoint) -> Self {
        Self::open(Some(endpoint.id()), Fields::of(endpoint), 0)
    }

    fn fields(&self) -> Fields {
        Fields {
            method: self.method,
            path: self.path.clone(),
            status: self.status.clone(),
            body: self.body.clone(),
        }
    }

    /// A new one is unsaved from the start.
    pub fn is_dirty(&self) -> bool {
        self.original.is_none() || self.fields() != self.baseline
    }

    /// Whether to say that it was just saved.
    pub fn just_saved(&self) -> bool {
        self.saved && !self.is_dirty()
    }

    /// Back to what is stored.
    pub fn revert(&mut self) {
        let fields = self.baseline.clone();
        *self = Self::open(self.original.clone(), fields, self.serial + 1);
    }

    /// The command that saves what is written, unless the status is not a
    /// number. The core checks the rest.
    pub fn save(&mut self) -> Option<Command> {
        self.saved = false;
        let Ok(status) = self.status.trim().parse::<u16>() else {
            self.error = Some(describe_mock_error(MockError::StatusInvalid).to_string());
            return None;
        };
        self.error = None;
        self.sent = true;
        Some(Command::SaveMockEndpoint {
            original: self.original.clone(),
            endpoint: MockEndpoint {
                method: self.method,
                path: self.path.clone(),
                status,
                body: self.body.clone(),
            },
        })
    }

    /// The core saved what was sent.
    pub fn saved(&mut self, endpoint: &MockEndpoint) {
        if self.sent {
            let serial = self.serial;
            *self = Self::open(Some(endpoint.id()), Fields::of(endpoint), serial);
            self.saved = true;
        }
    }

    /// The core refused what was sent; what is written stays. Returns whether
    /// the refusal was for this draft.
    pub fn rejected(&mut self, error: MockError) -> bool {
        if !std::mem::take(&mut self.sent) {
            return false;
        }
        self.error = Some(describe_mock_error(error).to_string());
        true
    }
}

/// Everything the screen shows.
#[derive(Debug)]
pub struct MockUi {
    /// Port the core remembers, or listens on.
    pub port: u16,
    pub port_text: String,
    pub running: bool,
    pub port_error: Option<String>,
    /// The last port sent to the core, to name it if it is refused.
    asked: u16,
    pub endpoints: Vec<MockEndpoint>,
    pub draft: Option<Draft>,
    pub delete_confirm: Option<MockId>,
    pub tab: MockTab,
    /// Newest first.
    pub requests: VecDeque<MockRequest>,
    drafts_opened: u64,
}

impl Default for MockUi {
    fn default() -> Self {
        Self {
            port: DEFAULT_MOCK_PORT,
            port_text: DEFAULT_MOCK_PORT.to_string(),
            running: false,
            port_error: None,
            asked: DEFAULT_MOCK_PORT,
            endpoints: Vec::new(),
            draft: None,
            delete_confirm: None,
            tab: MockTab::default(),
            requests: VecDeque::new(),
            drafts_opened: 0,
        }
    }
}

impl MockUi {
    pub fn is_dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::is_dirty)
    }

    /// Closes the draft if it has changes that the user chose to lose.
    pub fn discard(&mut self) {
        if self.is_dirty() {
            self.draft = None;
        }
    }

    /// The endpoints are of another set or folder: show none of the old ones.
    pub fn forget_endpoints(&mut self) {
        self.endpoints.clear();
        self.draft = None;
        self.delete_confirm = None;
    }

    pub fn open(&mut self, id: &MockId) {
        if let Some(endpoint) = self.endpoints.iter().find(|e| &e.id() == id) {
            let mut draft = Draft::edit(endpoint);
            self.drafts_opened += 1;
            draft.serial = self.drafts_opened << 16;
            self.draft = Some(draft);
        }
    }

    pub fn open_new(&mut self, method: MockMethod, path: &str) {
        let mut draft = Draft::new(method, path);
        self.drafts_opened += 1;
        draft.serial = self.drafts_opened << 16;
        self.draft = Some(draft);
    }

    /// A list from the core. It never overwrites unsaved changes.
    pub fn listed(&mut self, endpoints: Vec<MockEndpoint>) {
        self.endpoints = endpoints;
        let Some(draft) = &mut self.draft else {
            return;
        };
        let Some(original) = draft.original.clone() else {
            return;
        };
        if draft.is_dirty() {
            return;
        }
        match self.endpoints.iter().find(|e| e.id() == original) {
            Some(stored) if Fields::of(stored) == draft.baseline => {}
            Some(stored) => {
                *draft = Draft::open(Some(original), Fields::of(stored), draft.serial + 1);
            }
            None => self.draft = None,
        }
    }

    pub fn server(&mut self, port: u16, running: bool, error: Option<MockPortError>) {
        self.running = running;
        self.port = port;
        match error {
            Some(error) => self.port_error = Some(describe_port_error(self.asked, &error)),
            None => {
                self.port_error = None;
                self.port_text = port.to_string();
                self.asked = port;
            }
        }
    }

    /// The port typed, or the error to show.
    fn typed_port(&mut self) -> Option<u16> {
        let port = self.port_text.trim().parse::<u16>().ok();
        match port {
            Some(port) => self.asked = port,
            None => {
                self.port_error = Some(describe_port_error(0, &MockPortError::OutOfRange));
            }
        }
        port
    }

    pub fn start(&mut self) -> Option<Command> {
        self.typed_port().map(|port| Command::StartMock { port })
    }

    /// The user left the port field.
    pub fn remember_port(&mut self) -> Option<Command> {
        let typed = self.port_text.trim();
        // egui may report the same loss of focus in two passes of a frame.
        if self.running || typed == self.port.to_string() || typed == self.asked.to_string() {
            return None;
        }
        self.typed_port().map(Command::SetMockPort)
    }

    /// The user confirmed the delete.
    pub fn confirm_delete(&mut self) -> Option<Command> {
        let id = self.delete_confirm.take()?;
        self.draft = None;
        Some(Command::DeleteMockEndpoint(id))
    }

    pub fn received(&mut self, request: MockRequest) {
        self.requests.push_front(request);
        self.requests.truncate(MAX_REQUESTS);
    }

    /// What «Crear end-point» would open for `request`, if it is offered.
    pub fn creatable(&self, request: &MockRequest) -> Option<(MockMethod, String)> {
        let method = MockMethod::parse(&request.method).filter(|_| !request.matched)?;
        let path = suggested_path(&request.path);
        let id = MockId {
            method,
            path: path.clone(),
        };
        let exists = self.endpoints.iter().any(|e| same_id(&e.id(), &id));
        (!exists).then_some((method, path))
    }
}
