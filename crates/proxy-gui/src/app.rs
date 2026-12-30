//! The eframe application: owns the core handle and the interface state.

use std::sync::Arc;

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::{Core, CoreHandle, Mode, ProxyConfig};

use crate::editor::EditorState;
use crate::exchange_edit::{finish_resend, Drafts};
use crate::state::{describe_start_error, AppState, Inspected, Screen, BAD_PORT};
use crate::theme;
use crate::views::dialog::{self, Tone};
use crate::views::settings::SettingsPanels;
use crate::views::{
    clear_cache, data_dir, exchange, left_column, mock, mode_bar, responses, settings, simulation,
    status,
};

/// Default port when `PROXY_PORT` is not set.
const DEFAULT_PORT: u16 = 8080;

/// Application state held by eframe.
pub struct ProxyApp {
    ctx: egui::Context,
    handle: Option<CoreHandle>,
    start_error: Option<String>,
    port_text: String,
    state: AppState,
    settings: SettingsPanels,
    editor: EditorState,
    drafts: Drafts,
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
            settings: SettingsPanels::default(),
            editor: EditorState::default(),
            drafts: Drafts::default(),
        };
        app.start(port);
        app
    }

    fn start(&mut self, port: u16) {
        let config_dir = proxy_core::config::default_config_dir();
        let default_dir = proxy_core::config::default_data_dir();
        let resolved = proxy_core::location::resolve(&config_dir, &default_dir);
        let mut config = ProxyConfig::new(resolved.dir, config_dir);
        config.default_data_dir = default_dir.clone();
        config.unavailable_data_dir = resolved.unavailable;
        self.state.data.default_dir = Some(default_dir);
        config.port = port;
        // The simulated back-end works although the proxy cannot listen.
        config.run_without_proxy = true;
        config.initial_mode = self.state.mode;
        let ctx = self.ctx.clone();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
        match Core::start(config, Some(notify)) {
            Ok(handle) => {
                let address = handle.local_addr();
                if address.port() == 0 {
                    crate::report::note("core", "started; the proxy could not listen");
                } else {
                    crate::report::note("core", &format!("listening on {address}"));
                }
                self.state.ca_cert_path = Some(handle.ca_certificate_path());
                self.handle = Some(handle);
                self.start_error = None;
                self.send([Command::GetDataDir]);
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
        if let Some(key) = self.state.take_refreshed() {
            self.editor.expect_refresh(&key);
        }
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
        self.state.dirty =
            self.drafts.is_dirty() || self.editor.is_dirty() || self.state.mock.is_dirty();
    }

    /// The warning that appears when an action would lose unsaved changes.
    fn show_unsaved_warning(&mut self, ui: &egui::Ui) -> Vec<Command> {
        if self.state.pending.is_none() {
            return Vec::new();
        }
        let id = ui.make_persistent_id("unsaved-changes");
        let mut keep_editing = false;
        let mut discard = false;
        let modal = dialog::show(
            ui.ctx(),
            id,
            Tone::Caution,
            "Cambios sin guardar",
            |ui| {
                ui.label("Hay cambios sin guardar. Si sigues, se perderán.");
            },
            |ui| {
                discard = theme::confirm_danger_button(ui, "Descartar y continuar").clicked();
                keep_editing = ui.button("Seguir editando").clicked();
            },
        );
        if discard {
            self.drafts.clear();
            self.editor.revert();
            self.state.mock.discard();
            self.state.dirty = false;
            return self.state.confirm_pending();
        }
        if keep_editing || modal.should_close() {
            self.state.cancel_pending();
        }
        Vec::new()
    }

    /// Traffic or stored responses on the left, the selected one in the middle.
    fn show_main(&mut self, ui: &mut egui::Ui, commands: &mut Vec<Command>) {
        egui::Panel::left("left")
            .default_size(320.0)
            .show(ui, |ui| {
                commands.extend(left_column::show(ui, &mut self.state));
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

    /// Targets, cache sets and the HTTPS certificate, in columns.
    fn show_settings(&mut self, ui: &mut egui::Ui, commands: &mut Vec<Command>) {
        egui::CentralPanel::default().show(ui, |ui| {
            commands.extend(settings::show(ui, &mut self.settings, &mut self.state));
        });
    }

    /// The proxy could not listen; the rest of the app works.
    fn show_proxy_error(&mut self, ui: &mut egui::Ui, commands: &mut Vec<Command>) {
        ui.heading("No se pudo iniciar el proxy");
        if let Some(message) = &self.state.proxy_error {
            ui.colored_label(crate::theme::DANGER, message);
        }
        ui.horizontal(|ui| {
            ui.label("Puerto:");
            ui.add(egui::TextEdit::singleline(&mut self.port_text).desired_width(70.0));
            if ui.button("Reintentar").clicked() {
                commands.extend(self.state.retry_proxy(&self.port_text));
            }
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
                    Err(_) => self.start_error = Some(BAD_PORT.to_string()),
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
        // Under the mode bar on every screen, and only while something is on.
        if !self.state.simulations.is_empty() {
            egui::Panel::top("simulation_bar")
                .frame(bar_frame(ui, 4))
                .show(ui, |ui| {
                    commands.extend(simulation::show(ui, &mut self.state));
                });
        }
        // Likewise while the chosen data folder is missing.
        if self.state.data.unavailable.is_some() {
            egui::Panel::top("data_dir_bar")
                .frame(bar_frame(ui, 4))
                .show(ui, |ui| {
                    commands.extend(data_dir::show_banner(ui, &mut self.state));
                });
        }
        egui::Panel::bottom("status_bar")
            .frame(bar_frame(ui, 6))
            .show(ui, |ui| {
                if status::show_messages(ui, &self.state) {
                    self.state.messages.clear();
                }
                commands.extend(status::show_bar(ui, &mut self.state));
            });
        if let Some(message) = self.start_error.clone() {
            egui::CentralPanel::default().show(ui, |ui| self.show_start_error(ui, message));
            return;
        }
        if self.state.shows_proxy_error() {
            egui::CentralPanel::default().show(ui, |ui| self.show_proxy_error(ui, &mut commands));
        } else {
            match self.state.screen {
                Screen::Main => self.show_main(ui, &mut commands),
                Screen::Settings => self.show_settings(ui, &mut commands),
                Screen::Mock => commands.extend(mock::show(ui, &mut self.state)),
            }
        }
        commands.extend(self.show_unsaved_warning(ui));
        commands.extend(clear_cache::show(ui, &mut self.state));
        commands.extend(data_dir::show_confirm(ui, &mut self.state));
        self.send(commands);
    }

    fn on_exit(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }
}
