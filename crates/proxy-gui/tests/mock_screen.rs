//! The simulated back-end screen, drawn without a window (spec 012).

mod common;

use common::{position_exact, position_in, text_of};
use eframe::egui;
use proxy_core::api::{Command, Event, MockRequest};
use proxy_core::mock::{MockEndpoint, MockMethod, MockPortError};
use proxy_core::Mode;
use proxy_gui::state::{AppState, Screen};
use proxy_gui::views::mock;

const WIDTH: f32 = 860.0;

struct MockScreen {
    ctx: egui::Context,
    state: AppState,
    commands: Vec<Command>,
    copied: Vec<String>,
    last: egui::FullOutput,
}

impl MockScreen {
    fn new() -> Self {
        let mut state = AppState::new(Mode::Passthrough);
        state.apply(Event::SetsListed {
            sets: vec!["a".into()],
            active: "a".into(),
        });
        state.screen = Screen::Mock;
        let mut screen = Self {
            ctx: egui::Context::default(),
            state,
            commands: Vec::new(),
            copied: Vec::new(),
            last: egui::FullOutput::default(),
        };
        screen.frames(3);
        screen
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, 700.0),
            )),
            events,
            ..Default::default()
        };
        let (state, commands) = (&mut self.state, &mut self.commands);
        // As the app does before drawing.
        state.dirty = state.mock.is_dirty();
        let mut output = self
            .ctx
            .run_ui(input, |ui| commands.extend(mock::show(ui, state)));
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        output.textures_delta.clear();
        self.last = output;
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    fn apply(&mut self, event: Event) {
        self.state.apply(event);
        self.frames(3);
    }

    fn text(&self) -> String {
        text_of(&self.last)
    }

    fn shows(&self, needle: &str) -> bool {
        self.text().contains(needle)
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.frames(3);
    }

    /// Clicks the text that is exactly `label`.
    fn click(&mut self, label: &str) {
        let pos = position_exact(&self.last, label)
            .unwrap_or_else(|| panic!("no {label:?} in:\n{}", self.text()));
        self.click_at(pos);
    }

    fn take(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    fn list(&mut self, endpoints: Vec<MockEndpoint>) {
        self.apply(Event::MockEndpointsListed {
            set: "a".into(),
            endpoints,
        });
    }

    fn server(&mut self, running: bool, error: Option<MockPortError>) {
        self.apply(Event::MockServer {
            port: 3001,
            running,
            error,
        });
    }
}

fn endpoint(path: &str, status: u16, body: &str) -> MockEndpoint {
    MockEndpoint {
        method: MockMethod::Get,
        path: path.into(),
        status,
        body: body.into(),
    }
}

#[test]
fn the_server_bar_starts_stops_and_copies_the_address() {
    let mut screen = MockScreen::new();
    for text in ["Puerto:", "3001", "○ Detenido"] {
        assert!(screen.shows(text), "{text}");
    }
    screen.click("Iniciar servidor");
    assert!(matches!(
        screen.take().as_slice(),
        [Command::StartMock { port: 3001 }]
    ));
    screen.server(true, None);
    assert!(screen.shows("● Iniciado"));
    assert!(screen.shows("http://127.0.0.1:3001"));
    screen.click("Copiar");
    assert_eq!(screen.copied, ["http://127.0.0.1:3001"]);
    screen.click("Detener");
    assert!(matches!(screen.take().as_slice(), [Command::StopMock]));
}

#[test]
fn leaving_the_port_field_remembers_it() {
    let mut screen = MockScreen::new();
    screen.click("3001");
    screen.frame(vec![egui::Event::Text("0".into())]);
    screen.frames(2);
    assert!(screen.take().is_empty(), "still typing");
    screen.click("Elige un end-point de la lista");
    let typed: u16 = screen.state.mock.port_text.parse().unwrap();
    assert_ne!(typed, 3001);
    let commands = screen.take();
    assert!(matches!(
        commands.as_slice(),
        [Command::SetMockPort(port)] if *port == typed
    ));
}

#[test]
fn each_port_problem_has_its_words() {
    let mut screen = MockScreen::new();
    for (error, text) in [
        (
            MockPortError::OutOfRange,
            "El puerto debe estar entre 1024 y 65535.",
        ),
        (
            MockPortError::UsedByProxy,
            "El puerto 3001 ya lo usa el proxy.",
        ),
        (
            MockPortError::InUse,
            "El puerto 3001 ya lo usa otro programa. Elige otro.",
        ),
        (
            MockPortError::Bind("no".into()),
            "No se pudo abrir el puerto 3001: no",
        ),
    ] {
        screen.server(false, Some(error));
        assert!(screen.shows(text), "{text}\n{}", screen.text());
    }
}

#[test]
fn a_new_endpoint_is_written_saved_and_listed() {
    let mut screen = MockScreen::new();
    assert!(screen.shows("No hay end-points: el servidor responde 404 a todo."));
    assert!(screen.shows("Elige un end-point de la lista"));
    screen.click("+ Nuevo end-point");
    for text in ["200", "Guardar", "Cancelar"] {
        assert!(screen.shows(text), "{text}");
    }
    screen.click("Guardar");
    let commands = screen.take();
    let [Command::SaveMockEndpoint {
        original: None,
        endpoint: sent,
    }] = commands.as_slice()
    else {
        panic!("{commands:?}");
    };
    let sent = sent.clone();
    screen.apply(Event::MockEndpointSaved {
        endpoint: sent.clone(),
    });
    screen.list(vec![sent]);
    assert!(screen.shows("Guardado. Se aplica desde la próxima petición."));
    assert!(screen.shows("End-points (1)"));
}

#[test]
fn an_open_endpoint_shows_its_tools_and_warnings() {
    let mut screen = MockScreen::new();
    screen.list(vec![
        endpoint("/json", 204, "{mal"),
        endpoint("/u/:id", 200, ""),
    ]);
    screen.click("/json");
    assert!(screen.shows("Dar formato"));
    assert!(screen.shows("Con el estado 204 el cuerpo no se envía."));
    assert!(!screen.shows("acepta cualquier valor"));
    screen.click("Guardar");
    assert!(screen.take().is_empty(), "nothing changed");
    screen.click("/u/:id");
    assert!(screen.shows("por ejemplo, responde a /u/1."));
}

#[test]
fn invalid_json_does_not_stop_saving() {
    let mut screen = MockScreen::new();
    screen.click("+ Nuevo end-point");
    screen.state.mock.draft.as_mut().unwrap().body = "{mal".into();
    screen.frames(3);
    screen.click("Guardar");
    assert_eq!(screen.take().len(), 1);
}

#[test]
fn deleting_asks_with_the_verb_and_the_path() {
    let mut screen = MockScreen::new();
    screen.list(vec![endpoint("/a", 200, "")]);
    screen.click("/a");
    screen.click("Borrar end-point");
    assert!(screen.shows("GET /a"));
    screen.click("Cancelar");
    assert!(screen.take().is_empty());
    screen.click("Borrar end-point");
    screen.click("Borrar");
    assert!(matches!(
        screen.take().as_slice(),
        [Command::DeleteMockEndpoint(id)] if id.path == "/a"
    ));
    assert!(screen.state.mock.draft.is_none());
}

#[test]
fn requests_are_listed_and_the_missing_one_can_be_created() {
    let mut screen = MockScreen::new();
    screen.click("Peticiones (0)");
    assert!(screen.shows("Aún no hay peticiones."));
    for (path, matched) in [("/hay", true), ("/falta", false)] {
        screen.apply(Event::MockRequest(MockRequest {
            at: "2026-12-30T10:11:12Z".into(),
            method: "GET".into(),
            path: path.into(),
            status: if matched { 200 } else { 404 },
            matched,
        }));
    }
    let text = screen.text();
    assert!(text.contains("Peticiones (2)") && text.contains("10:11:12"));
    assert!(text.find("/falta") < text.find("/hay"), "newest first");
    assert_eq!(text.matches("⚠ Sin end-point").count(), 1);
    screen.click("Crear end-point");
    assert_eq!(screen.state.mock.draft.as_ref().unwrap().path, "/falta");
    screen.click("End-points (0)");
    assert!(screen.state.mock.draft.is_some());
    assert_eq!(screen.state.pending, None);
}

#[test]
fn nothing_is_cut_at_the_smallest_window() {
    let mut screen = MockScreen::new();
    screen.list(vec![endpoint(
        &format!("/{}", "largo/".repeat(20)),
        200,
        "",
    )]);
    screen.server(true, None);
    screen.click("+ Nuevo end-point");
    for needle in ["Copiar", "Estado", "Guardar"] {
        let pos = position_in(&screen.last, &needle.to_uppercase())
            .or_else(|| position_in(&screen.last, needle))
            .unwrap_or_else(|| panic!("{needle}"));
        assert!(pos.x < WIDTH, "{needle} at {pos:?}");
    }
    let right = screen
        .last
        .shapes
        .iter()
        .map(|clipped| {
            clipped
                .shape
                .visual_bounding_rect()
                .intersect(clipped.clip_rect)
                .max
                .x
        })
        .fold(0.0, f32::max);
    assert!(right <= WIDTH + 1.0, "{right}");
}

#[test]
fn the_server_bar_has_a_background_of_its_own() {
    let screen = MockScreen::new();
    let label = position_exact(&screen.last, "Puerto:").unwrap();
    let fill = screen.ctx.global_style().visuals.window_fill;
    let painted = screen.last.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::epaint::Shape::Rect(rect)
            if rect.fill == fill && rect.rect.contains(label) && rect.rect.width() >= WIDTH)
    });
    assert!(painted, "nothing is painted behind the bar");
}
