//! The eframe application: owns the core handle and the interface state.

use std::sync::Arc;

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::{Core, CoreHandle, Mode, ProxyConfig};

use crate::editor::EditorState;
use crate::state::{describe_start_error, AppState};
use crate::views::sets::SetsPanel;
use crate::views::status::CaPanel;
use crate::views::{mode_bar, responses, status, traffic};

/// Default port when `PROXY_PORT` is not set.
const DEFAULT_PORT: u16 = 8080;

/// Application state held by eframe.
pub struct ProxyApp {
    ctx: egui::Context,
    handle: Option<CoreHandle>,
    start_error: Option<String>,
    port_text: String,
    state: AppState,
    sets_panel: SetsPanel,
    editor: EditorState,
    ca_panel: CaPanel,
}

impl ProxyApp {
    /// Creates the app and tries to start the core.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let port = std::env::var("PROXY_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_PORT);
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            handle: None,
            start_error: None,
            port_text: port.to_string(),
            state: AppState::new(Mode::Passthrough),
            sets_panel: SetsPanel::default(),
            editor: EditorState::default(),
            ca_panel: CaPanel::default(),
        };
        app.start(port);
        app
    }

    fn start(&mut self, port: u16) {
        let mut config = ProxyConfig::new(
            proxy_core::config::default_data_dir(),
            proxy_core::config::default_config_dir(),
        );
        config.port = port;
        config.initial_mode = self.state.mode;
        let ctx = self.ctx.clone();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
        match Core::start(config, Some(notify)) {
            Ok(handle) => {
                self.handle = Some(handle);
                self.start_error = None;
            }
            Err(e) => self.start_error = Some(describe_start_error(&e)),
        }
    }

    fn send(&self, commands: impl IntoIterator<Item = Command>) {
        if let Some(handle) = &self.handle {
            for command in commands {
                if let Err(e) = handle.send(command) {
                    eprintln!("could not send a command: {e}");
                }
            }
        }
    }

    fn drain_events(&mut self) {
        let mut follow_up = Vec::new();
        if let Some(handle) = &self.handle {
            while let Some(event) = handle.try_recv() {
                follow_up.extend(self.state.apply(event));
            }
        }
        self.send(follow_up);
        self.editor.sync(self.state.detail.as_ref());
    }

    fn show_start_error(&mut self, ui: &mut egui::Ui, message: String) {
        ui.heading("No se pudo iniciar el proxy");
        ui.colored_label(egui::Color32::from_rgb(226, 75, 74), message);
        ui.horizontal(|ui| {
            ui.label("Puerto:");
            ui.add(egui::TextEdit::singleline(&mut self.port_text).desired_width(70.0));
            if ui.button("Reintentar").clicked() {
                match self.port_text.trim().parse::<u16>() {
                    Ok(port) => self.start(port),
                    Err(_) => {
                        self.start_error =
                            Some("El puerto debe ser un número entre 0 y 65535.".to_string())
                    }
                }
            }
        });
    }
}

impl eframe::App for ProxyApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_events();
        let mut commands: Vec<Command> = Vec::new();

        egui::Panel::top("mode_bar").show(ui, |ui| {
            commands.extend(mode_bar::show(ui, &self.state));
        });
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            if status::show_messages(ui, &self.state) {
                self.state.messages.clear();
            }
            status::show_bar(ui, &self.state);
        });
        if let Some(message) = self.start_error.clone() {
            egui::CentralPanel::default().show(ui, |ui| self.show_start_error(ui, message));
            return;
        }
        egui::Panel::left("left")
            .default_size(320.0)
            .show(ui, |ui| {
                let height = ui.available_height();
                egui::Panel::top("traffic_panel")
                    .default_size(height * 0.55)
                    .show(ui, |ui| {
                        ui.strong("Tráfico");
                        traffic::show(ui, &mut self.state);
                    });
                ui.strong("Respuestas guardadas");
                commands.extend(responses::show_list(ui, &mut self.state));
            });
        egui::Panel::right("right")
            .default_size(220.0)
            .show(ui, |ui| {
                commands.extend(self.sets_panel.show(ui, &self.state));
                ui.separator();
                commands.extend(self.ca_panel.show(ui));
            });
        egui::CentralPanel::default().show(ui, |ui| {
            commands.extend(responses::show_detail(ui, &self.state, &mut self.editor));
        });
        self.send(commands);
    }

    fn on_exit(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }
}
