//! The eframe application: owns the core handle and the interface state.

use std::sync::Arc;

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::{Core, CoreHandle, Mode, ProxyConfig};

use crate::editor::EditorState;
use crate::exchange_edit::{finish_resend, Drafts};
use crate::state::{describe_start_error, AppState, Inspected, Screen};
use crate::theme;
use crate::views::sets::SetsPanel;
use crate::views::status::CaPanel;
use crate::views::targets::TargetsPanel;
use crate::views::{exchange, mode_bar, responses, status, traffic};

/// Widest the settings page grows; beyond that the margins do.
const SETTINGS_WIDTH: f32 = 720.0;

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
    targets_panel: TargetsPanel,
    editor: EditorState,
    drafts: Drafts,
    ca_panel: CaPanel,
}

/// Frame of the top and bottom bars: raised over the page, no border.
fn bar_frame(ui: &egui::Ui, vertical: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(ui.visuals().window_fill)
        .inner_margin(egui::Margin::symmetric(16, vertical))
}

impl ProxyApp {
    /// Creates the app and tries to start the core.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let graphics = cc.wgpu_render_state.as_ref().map_or_else(
            || "unknown graphics".to_string(),
            |state| {
                let info = state.adapter.get_info();
                format!("{:?} on {}", info.backend, info.name)
            },
        );
        crate::report::note(
            "init",
            &format!("window and graphics ready ({graphics}); creating the app"),
        );
        let port = std::env::var("PROXY_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_PORT);
        theme::apply(&cc.egui_ctx);
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            handle: None,
            start_error: None,
            port_text: port.to_string(),
            state: AppState::new(Mode::Passthrough),
            sets_panel: SetsPanel::default(),
            targets_panel: TargetsPanel::default(),
            editor: EditorState::default(),
            drafts: Drafts::default(),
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
                crate::report::note("core", &format!("listening on {}", handle.local_addr()));
                self.handle = Some(handle);
                self.start_error = None;
            }
            Err(e) => {
                let message = describe_start_error(&e);
                crate::report::note("core", &format!("could not start: {message}"));
                self.start_error = Some(message);
            }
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
        self.sync_drafts();
    }

    /// Keeps the drafts in step with the entry that is open and tells the
    /// state whether something would be lost by leaving (FR-014).
    fn sync_drafts(&mut self) {
        self.drafts.sync_with(self.state.inspected_id());
        let events = self.state.take_draft_events();
        let key = self.state.inspected_key().map(str::to_string);
        let finished = self.drafts.apply_events(events, key.as_deref());
        // The result of a resend opens, unless that would lose something.
        let mut commands = Vec::new();
        for id in finished {
            commands.extend(finish_resend(&mut self.state, &mut self.drafts, id));
        }
        self.send(commands);
        self.state.dirty = self.drafts.is_dirty() || self.editor.is_dirty();
    }

    /// The warning that appears when an action would lose unsaved changes.
    fn show_unsaved_warning(&mut self, ui: &egui::Ui) -> Vec<Command> {
        if self.state.pending.is_none() {
            return Vec::new();
        }
        let id = ui.make_persistent_id("unsaved-changes");
        let mut keep_editing = false;
        let mut discard = false;
        let modal = egui::Modal::new(id).show(ui.ctx(), |ui| {
            ui.set_width(320.0);
            ui.heading("Cambios sin guardar");
            ui.add_space(6.0);
            ui.label("Hay cambios sin guardar. Si sigues, se perderán.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if theme::danger_button(ui, "Descartar y continuar").clicked() {
                    discard = true;
                }
                if ui.button("Seguir editando").clicked() {
                    keep_editing = true;
                }
            });
        });
        if discard {
            self.drafts.clear();
            self.editor.revert();
            self.state.dirty = false;
            return self.state.confirm_pending();
        }
        if keep_editing || modal.should_close() {
            self.state.cancel_pending();
        }
        Vec::new()
    }

    /// Traffic and stored responses on the left, the selected response in the middle.
    fn show_main(&mut self, ui: &mut egui::Ui, commands: &mut Vec<Command>) {
        egui::Panel::left("left")
            .default_size(320.0)
            .show(ui, |ui| {
                let height = ui.available_height();
                egui::Panel::top("traffic_panel")
                    .default_size(height * 0.55)
                    .show(ui, |ui| {
                        ui.strong("Tráfico");
                        commands.extend(traffic::show(ui, &mut self.state));
                    });
                ui.strong("Respuestas guardadas");
                commands.extend(responses::show_list(ui, &mut self.state));
            });
        egui::CentralPanel::default().show(ui, |ui| {
            if matches!(self.state.inspected, Inspected::Nothing) {
                commands.extend(responses::show_detail(
                    ui,
                    &mut self.state,
                    &mut self.editor,
                ));
            } else {
                commands.extend(exchange::show(ui, &mut self.state, &mut self.drafts));
            }
        });
    }

    /// Targets, cache sets and the HTTPS certificate: a centered page of cards.
    fn show_settings(&mut self, ui: &mut egui::Ui, commands: &mut Vec<Command>) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let available = ui.available_width();
                    let width = available.min(SETTINGS_WIDTH);
                    let side = ((available - width) / 2.0 - ui.spacing().item_spacing.x).max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(side);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.add_space(8.0);
                            ui.heading("Configuración");
                            ui.label(
                                egui::RichText::new(
                                    "Adónde va el proxy, dónde guarda y cómo habla HTTPS.",
                                )
                                .weak(),
                            );
                            ui.add_space(8.0);
                            theme::card(ui, |ui| {
                                theme::card_title(
                                    ui,
                                    "Destinos",
                                    "A qué servidor reenvía el proxy las peticiones de tu app.",
                                );
                                commands.extend(self.targets_panel.show(ui, &self.state));
                            });
                            theme::card(ui, |ui| {
                                theme::card_title(
                                    ui,
                                    "Conjuntos",
                                    "Cada conjunto guarda sus propias respuestas y destinos.",
                                );
                                commands.extend(self.sets_panel.show(ui, &mut self.state));
                            });
                            theme::card(ui, |ui| {
                                theme::card_title(
                                    ui,
                                    "Certificado HTTPS",
                                    "Instálalo y confía en él para que la app acepte el HTTPS del proxy.",
                                );
                                commands.extend(self.ca_panel.show(ui));
                            });
                            ui.add_space(8.0);
                        });
                    });
                });
        });
    }

    fn show_start_error(&mut self, ui: &mut egui::Ui, message: String) {
        ui.heading("No se pudo iniciar el proxy");
        ui.colored_label(crate::theme::DANGER, message);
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
        crate::report::first_frame();
        self.drain_events();
        let mut commands: Vec<Command> = Vec::new();

        egui::Panel::top("mode_bar")
            .frame(bar_frame(ui, 10))
            .show(ui, |ui| {
                commands.extend(mode_bar::show(ui, &mut self.state));
            });
        egui::Panel::bottom("status_bar")
            .frame(bar_frame(ui, 6))
            .show(ui, |ui| {
                if status::show_messages(ui, &self.state) {
                    self.state.messages.clear();
                }
                status::show_bar(ui, &self.state);
            });
        if let Some(message) = self.start_error.clone() {
            egui::CentralPanel::default().show(ui, |ui| self.show_start_error(ui, message));
            return;
        }
        match self.state.screen {
            Screen::Main => self.show_main(ui, &mut commands),
            Screen::Settings => self.show_settings(ui, &mut commands),
        }
        commands.extend(self.show_unsaved_warning(ui));
        self.send(commands);
    }

    fn on_exit(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }
}
