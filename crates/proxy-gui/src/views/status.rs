//! Status bar and messages.

use eframe::egui;

use proxy_core::api::Command;
use proxy_core::snippets::{self, quote_posix, Shell, Snippet, SnippetError};
use proxy_core::trust::{Platform, TrustAction, TrustState};

use crate::ca_trust::{self, Offer, TrustUi};
use crate::snippet_text;
use crate::state::{app_address, AppState, Navigation, Severity};
use crate::theme;
use crate::views::dialog::{self, Tone};

/// Draws the status bar; returns the commands triggered (the set picked in
/// its selector goes through the same guard as the one in the settings).
pub fn show_bar(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let mut picked = None;
    ui.horizontal(|ui| {
        match state.port {
            Some(port) => {
                ui.colored_label(theme::SUCCESS, "●");
                ui.label(format!("Escuchando en 127.0.0.1:{port}"));
                ui.separator();
                let address = app_address(port);
                ui.label("Usa en tu app:");
                ui.label(egui::RichText::new(&address).monospace().strong());
                if ui.small_button("Copiar").clicked() {
                    ui.ctx().copy_text(address);
                }
            }
            None => {
                ui.colored_label(ui.visuals().weak_text_color(), "●");
                ui.label("Detenido");
            }
        }
        ui.separator();
        ui.label("Conjunto:");
        picked = show_set_selector(ui, state);
        let unverified = state.unverified_targets().len();
        if unverified > 0 {
            ui.separator();
            ui.colored_label(
                theme::DANGER,
                format!("⚠ {unverified} destino(s) sin verificar certificado"),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Right to left: the version is the last thing on the bar.
            ui.label(egui::RichText::new(format!("v{}", crate::VERSION)).weak());
            ui.separator();
            ui.label(
                egui::RichText::new(format!(
                    "{} peticiones · {} desde caché",
                    state.traffic.len(),
                    state.hits()
                ))
                .weak(),
            );
        });
    });
    picked
        .map(|name| state.navigate(Navigation::SelectSet(name)))
        .unwrap_or_default()
}

/// The selector of the active set: closed it shows the active one, open it
/// lists them all. Returns the name of the one picked, if it is another.
fn show_set_selector(ui: &mut egui::Ui, state: &AppState) -> Option<String> {
    let mut picked = None;
    let active = if state.active_set.is_empty() {
        "—"
    } else {
        state.active_set.as_str()
    };
    egui::ComboBox::from_id_salt("status-set")
        .selected_text(egui::RichText::new(active).strong())
        .show_ui(ui, |ui| {
            for name in &state.sets {
                if ui
                    .selectable_label(*name == state.active_set, name)
                    .clicked()
                {
                    picked = Some(name.clone());
                }
            }
        })
        .response
        .on_hover_text("Cambiar el conjunto de respuestas guardadas");
    picked.filter(|name| *name != state.active_set)
}

/// Draws the most recent messages; returns true if the user cleared them.
pub fn show_messages(ui: &mut egui::Ui, state: &AppState) -> bool {
    let mut clear = false;
    if state.messages.is_empty() {
        return clear;
    }
    ui.horizontal(|ui| {
        ui.strong("Avisos");
        if ui.small_button("Limpiar").clicked() {
            clear = true;
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("messages")
        .max_height(90.0)
        .show(ui, |ui| {
            for message in state.messages.iter().rev().take(10) {
                let color = match message.severity {
                    Severity::Info => ui.visuals().weak_text_color(),
                    Severity::Warning => theme::WARNING,
                    Severity::Error => theme::DANGER,
                };
                ui.colored_label(color, &message.text);
            }
        });
    clear
}

/// Panel to export the public certificate of the local CA (HTTPS support).
#[derive(Debug)]
pub struct CaPanel {
    pub path: String,
    /// The syntax the snippets are written in.
    pub shell: Shell,
}

impl Default for CaPanel {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        Self {
            path: format!("{home}/http-proxy-ca.pem"),
            shell: Shell::current(),
        }
    }
}

impl CaPanel {
    /// Draws the panel; returns the commands the user asked for.
    pub fn show(&mut self, ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
        let mut commands = Vec::new();
        show_trust(ui, state);
        ui.add_space(10.0);
        theme::caption(ui, "Guardar el certificado público en");
        let can_export = !self.path.trim().is_empty();
        if theme::field_with_button(ui, &mut self.path, "Ruta del archivo .pem", |ui| {
            ui.add_enabled(can_export, egui::Button::new("Exportar certificado"))
        })
        .clicked()
        {
            commands.push(Command::ExportCa {
                path: self.path.trim().into(),
            });
        }
        ui.add_space(10.0);
        self.show_snippets(ui, state);
        show_limits(ui);
        let id = ui.make_persistent_id("ca-trust-confirm");
        commands.extend(show_confirmation(ui.ctx(), id, &mut state.trust));
        commands
    }

    /// The snippets for the tools that do not read the system trust store.
    fn show_snippets(&self, ui: &mut egui::Ui, state: &AppState) {
        egui::CollapsingHeader::new("Otras herramientas")
            .default_open(true)
            .show(ui, |ui| {
                let (Some(port), Some(cert)) = (state.port, state.ca_cert_path.as_deref()) else {
                    ui.label(egui::RichText::new("El proxy no está en marcha").weak());
                    return;
                };
                match snippets::generate(self.shell, cert, port) {
                    Ok(snippets) => {
                        ui.label(
                            egui::RichText::new(snippet_text::interpreter_note(self.shell)).weak(),
                        );
                        for snippet in &snippets {
                            show_snippet(ui, snippet);
                        }
                    }
                    Err(SnippetError::UnsupportedPath) => {
                        ui.label(snippet_text::unsupported_path());
                    }
                }
            });
    }
}

/// One snippet: its title, the text in a box to copy, and what it affects.
fn show_snippet(ui: &mut egui::Ui, snippet: &Snippet) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(snippet_text::title(snippet.tool)).strong());
        if ui.small_button("Copiar").clicked() {
            ui.ctx().copy_text(snippet.text.clone());
        }
    });
    let fill = ui.visuals().extreme_bg_color;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(egui::RichText::new(&snippet.text).monospace())
                    .wrap()
                    .selectable(true),
            );
        });
    ui.label(
        egui::RichText::new(snippet_text::scope_note())
            .weak()
            .small(),
    );
    for caveat in &snippet.caveats {
        ui.label(
            egui::RichText::new(snippet_text::caveat(*caveat))
                .weak()
                .small(),
        );
    }
}

/// What installing the certificate in the system does not cover.
fn show_limits(ui: &mut egui::Ui) {
    ui.add_space(10.0);
    ui.label(
        egui::RichText::new(
            "Firefox y las aplicaciones Java usan su propio almacén de certificados: instalar el \
             certificado en el sistema no los cubre. Instálalo allí a mano.",
        )
        .weak(),
    );
    ui.label(
        egui::RichText::new(
            "Node, Python y curl no usan el almacén del sistema: para ellos, usa los fragmentos.",
        )
        .weak(),
    );
}

const INSTALL_BUTTON: &str = "Instalar certificado en el sistema";
const REMOVE_BUTTON: &str = "Quitar certificado del sistema";

/// The first three blocks of the card: the state, what can be done about it
/// (a button, the wait, or the manual steps of Linux) and the last result.
fn show_trust(ui: &mut egui::Ui, state: &mut AppState) {
    let platform = state.trust.platform;
    show_state_line(ui, &state.trust);

    if state.trust.pending.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Esperando la autorización del sistema…");
        });
    } else if let Offer::Install = state.trust.offered() {
        if theme::primary_button(ui, INSTALL_BUTTON, true).clicked() {
            state.trust.request(TrustAction::Install);
        }
    } else if let Offer::Remove = state.trust.offered() {
        if theme::danger_button(ui, REMOVE_BUTTON).clicked() {
            state.trust.request(TrustAction::Remove);
        }
    } else if matches!(state.trust.state, Some(TrustState::Unknown(_))) {
        // No button without a state: the way to do it by hand instead.
        for step in ca_trust::manual_steps(platform, TrustAction::Install) {
            ui.label(egui::RichText::new(step).weak());
        }
    }
    if platform == Platform::Other {
        show_linux_steps(ui, state);
    }
    show_last_result(ui, &state.trust);
}

/// One line saying whether the system trusts the certificate. Linux has none:
/// it is not asked.
fn show_state_line(ui: &mut egui::Ui, trust: &TrustUi) {
    if trust.platform == Platform::Other {
        return;
    }
    let weak = ui.visuals().weak_text_color();
    match &trust.state {
        None => {
            ui.colored_label(weak, "Comprobando…");
        }
        Some(TrustState::Installed) => {
            ui.colored_label(theme::SUCCESS, "● Instalado y de confianza en este sistema");
        }
        Some(TrustState::NotInstalled) => {
            ui.colored_label(
                weak,
                "○ No instalado: las apps de este sistema aún no confían en el proxy",
            );
        }
        Some(TrustState::Unknown(reason)) => {
            ui.colored_label(theme::WARNING, format!("? No se pudo comprobar: {reason}"));
        }
        Some(TrustState::Unsupported) => {}
    }
}

/// What the last install or removal said, with how to do it by hand if it failed.
fn show_last_result(ui: &mut egui::Ui, trust: &TrustUi) {
    let Some(notice) = &trust.notice else {
        return;
    };
    ui.add_space(4.0);
    let color = match notice.severity {
        Severity::Info => ui.visuals().text_color(),
        Severity::Warning => theme::WARNING,
        Severity::Error => theme::DANGER,
    };
    ui.colored_label(color, &notice.text);
    for step in &notice.manual {
        ui.label(egui::RichText::new(*step).weak());
    }
}

/// Linux: there is no button, the certificate is installed by hand with
/// administrator rights, so the lines are shown ready to copy.
fn show_linux_steps(ui: &mut egui::Ui, state: &AppState) {
    ui.label(egui::RichText::new("En Linux el certificado se instala a mano.").strong());
    ui.label(
        "Cada distribución lo hace distinto y requiere permisos de administrador. Elige la tuya:",
    );
    let path = state
        .ca_cert_path
        .as_deref()
        .and_then(|path| path.to_str())
        .filter(|path| !path.chars().any(|c| c < ' ' || c == '\u{7f}'));
    match (state.ca_cert_path.is_some(), path) {
        (_, Some(path)) => {
            for step in ca_trust::linux_steps(&quote_posix(path)) {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(step.family).strong());
                show_code_line(ui, &step.command);
            }
        }
        (true, None) => {
            ui.label(snippet_text::unsupported_path());
        }
        (false, None) => {
            ui.label(egui::RichText::new("El proxy no está en marcha").weak());
        }
    }
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(
            "Node, Python y curl pueden no leer ese almacén: usa también los fragmentos de abajo.",
        )
        .weak(),
    );
}

/// A line of code in a box, with its «Copiar» button.
fn show_code_line(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_top(|ui| {
        if ui.small_button("Copiar").clicked() {
            ui.ctx().copy_text(text.to_string());
        }
        let fill = ui.visuals().extreme_bg_color;
        egui::Frame::new()
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(text).monospace())
                        .wrap()
                        .selectable(true),
                );
            });
    });
}

/// The window that asks before changing what the system trusts. Opening it
/// sends nothing: only its main button does, and Cancel, Escape or a click
/// outside close it without leaving a message.
fn show_confirmation(ctx: &egui::Context, id: egui::Id, trust: &mut TrustUi) -> Option<Command> {
    let action = trust.confirming?;
    let (mut confirmed, mut cancelled) = (false, false);
    let tone = match action {
        TrustAction::Install => Tone::Question,
        TrustAction::Remove => Tone::Danger,
    };
    let modal = dialog::show(
        ctx,
        id,
        tone,
        ca_trust::confirm_title(action),
        |ui| {
            for paragraph in ca_trust::confirm_paragraphs(action) {
                ui.label(paragraph);
            }
        },
        |ui| {
            let pressed = match action {
                TrustAction::Install => theme::primary_button(ui, "Instalar", true),
                TrustAction::Remove => theme::confirm_danger_button(ui, "Quitar"),
            };
            confirmed = pressed.clicked();
            cancelled = ui.button("Cancelar").clicked();
        },
    );
    if confirmed {
        return trust.confirm();
    }
    if cancelled || modal.should_close() {
        trust.cancel();
    }
    None
}
