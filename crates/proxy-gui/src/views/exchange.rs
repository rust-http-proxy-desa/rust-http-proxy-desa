//! Inspector: the request and the response of the selected traffic entry.
//! Everything shown here comes from memory; nothing of it is stored.

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::inspector::{BodyNote, BodyView, Message, REDACTED};
use proxy_core::resend::ResendRequest;
use proxy_core::store::StoredResponse;

use super::body;
use super::{source_color, source_label, tone_color};
pub use crate::body_text::size_text;
use crate::body_text::{editor_kind, BodyKind};
use crate::exchange_edit::{request_blocked, response_blocked, Blocked, BodyEdit, Drafts};
use crate::saved_note::saved_note;
use crate::simulation_form::describe;
use crate::state::{AppState, ExchangeView, Inspected, Navigation};
use crate::theme;

/// Spanish text for the reason a body is not shown as it travelled.
pub fn describe_note(note: &BodyNote) -> String {
    match note {
        BodyNote::Decompressed(encoding) => {
            format!("Venía comprimido ({encoding}); se muestra descomprimido.")
        }
        BodyNote::UnsupportedEncoding(encoding) => {
            format!("Compresión «{encoding}» no soportada: no se puede mostrar el cuerpo.")
        }
        BodyNote::DecodeFailed(encoding) => format!(
            "Los datos comprimidos ({encoding}) están dañados o incompletos; se muestra lo que se pudo leer."
        ),
        BodyNote::DecodedTooLarge => {
            "El cuerpo descomprimido es demasiado grande; se muestra solo el principio.".to_string()
        }
        BodyNote::Binary => "Cuerpo binario: no hay texto que mostrar.".to_string(),
        BodyNote::NotUtf8 => {
            "El texto no es UTF-8 válido; los bytes no válidos se muestran como «�».".to_string()
        }
        BodyNote::CutAtCapture { kept, total } => format!(
            "Cuerpo demasiado grande: solo se conservan {} de {}.",
            size_text(*kept),
            size_text(*total)
        ),
    }
}

/// Headers as `name: value` lines; a value that was hidden says so.
pub fn headers_text(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .map(|(name, value)| {
            let value = if value == REDACTED {
                "«oculto»"
            } else {
                value
            };
            format!("{name}: {value}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the user asked for while the inspector was drawn. The state is borrowed
/// while drawing, so it is applied afterwards.
#[derive(Default)]
struct Actions {
    /// Key of the stored response to open.
    open_stored: Option<String>,
    /// Start editing the response.
    edit_response: bool,
    /// An edition ready to be saved.
    save: Option<StoredResponse>,
    /// Key whose edition was discarded.
    discard: Option<String>,
    /// Close the draft of the response.
    close_response: bool,
    /// Start editing the request to send it again.
    edit_request: bool,
    /// A request ready to be sent again.
    resend: Option<ResendRequest>,
    /// Close the draft of the request.
    close_request: bool,
}

/// Draws the inspector; returns the commands triggered.
pub fn show(ui: &mut egui::Ui, state: &mut AppState, drafts: &mut Drafts) -> Vec<Command> {
    let mut actions = Actions::default();
    match &state.inspected {
        Inspected::Nothing => {}
        Inspected::Loading(_) => {
            ui.weak("Cargando…");
        }
        Inspected::Gone(_) => {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("Esta petición ya no está disponible").size(16.0));
                ui.label(
                    egui::RichText::new(
                        "El inspector solo recuerda las peticiones más recientes y se vacía al cerrar la app.",
                    )
                    .weak(),
                );
            });
        }
        Inspected::Ready(view) => {
            let stored = view
                .exchange
                .key
                .as_deref()
                .filter(|key| state.responses.iter().any(|response| response.key == *key));
            let edition = state
                .inspected_detail
                .as_ref()
                .and_then(|detail| detail.edited.as_ref());
            egui::ScrollArea::vertical()
                .id_salt("exchange")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut context = Context {
                        view,
                        stored,
                        edition,
                        resent: state.resent.contains_key(&view.exchange.id),
                        resending: state.pending_resend.is_some(),
                        drafts: &mut *drafts,
                        actions: &mut actions,
                    };
                    show_ready(ui, &mut context);
                });
        }
    }
    apply(state, drafts, actions)
}

/// Carries out what the user asked for and returns the commands to send.
fn apply(state: &mut AppState, drafts: &mut Drafts, actions: Actions) -> Vec<Command> {
    let mut commands = Vec::new();
    if actions.close_response {
        drafts.response = None;
    }
    if actions.edit_response {
        if let Inspected::Ready(view) = &state.inspected {
            let edition = state
                .inspected_detail
                .as_ref()
                .and_then(|detail| detail.edited.as_ref());
            if drafts.open_response(view, edition).is_ok() {
                commands.extend(state.request_edition());
            }
        }
    }
    if actions.close_request {
        drafts.request = None;
        // Nobody waits for a result any more: it will only be marked.
        state.pending_resend = None;
    }
    if actions.edit_request {
        if let Inspected::Ready(view) = &state.inspected {
            // A request that cannot be resent never shows the button.
            let _ = drafts.open_request(view);
        }
    }
    if let Some(request) = actions.resend {
        commands.push(state.resend(request));
    }
    if let Some(edition) = actions.save {
        commands.push(state.save_override(edition));
    }
    if let Some(key) = actions.discard {
        commands.push(Command::DiscardOverride(key));
        drafts.response = None;
    }
    if let Some(key) = actions.open_stored {
        commands.extend(state.navigate(Navigation::Select(key)));
    }
    commands
}

/// Everything drawing a loaded exchange needs.
struct Context<'a> {
    view: &'a ExchangeView,
    /// Key of the stored response that has this request, if it is listed.
    stored: Option<&'a str>,
    /// The edition saved for this request, if the core already said so.
    edition: Option<&'a StoredResponse>,
    /// This entry is the result of a resend.
    resent: bool,
    /// A resend is waiting for its result.
    resending: bool,
    drafts: &'a mut Drafts,
    actions: &'a mut Actions,
}

/// Draws a loaded exchange.
fn show_ready(ui: &mut egui::Ui, context: &mut Context<'_>) {
    let view = context.view;
    let exchange = &view.exchange;
    ui.horizontal_wrapped(|ui| {
        theme::chip(ui, &exchange.method);
        let status = exchange
            .status
            .map_or_else(|| "Sin respuesta".to_string(), |s| format!("HTTP {s}"));
        theme::badge(ui, &status, theme::status_color(exchange.status));
        theme::badge(
            ui,
            source_label(exchange.source),
            source_color(exchange.source),
        );
        if let Some(note) = saved_note(exchange.mode, exchange.source, exchange.save) {
            theme::badge(ui, note.text, tone_color(ui, note.tone)).on_hover_text(note.hover);
        }
        if let Some(simulated) = exchange.simulated {
            theme::badge(ui, &describe(simulated), theme::WARNING);
        }
        if context.resent {
            theme::badge(ui, "reenviada", theme::ACCENT);
        }
    });
    ui.add(egui::Label::new(egui::RichText::new(&exchange.url).strong()).wrap());
    ui.label(egui::RichText::new(&exchange.at).small().weak());
    if let Some(key) = context.stored {
        if ui.button("Abrir en respuestas guardadas").clicked() {
            context.actions.open_stored = Some(key.to_string());
        }
    }
    ui.add_space(4.0);
    show_response_side(ui, context);
    show_request_side(ui, context);
}

/// The «Petición» side: the request, or the form to edit it and send it again.
fn show_request_side(ui: &mut egui::Ui, context: &mut Context<'_>) {
    let view = context.view;
    let blocked = request_blocked(view);
    let editing =
        context.drafts.exchange == Some(view.exchange.id) && context.drafts.request.is_some();
    let id = ui.make_persistent_id("exchange-request");
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            ui.label(egui::RichText::new("Petición").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !editing {
                    let button =
                        ui.add_enabled(blocked.is_none(), egui::Button::new("Editar y reenviar"));
                    if button.clicked() {
                        context.actions.edit_request = true;
                    }
                }
            });
        })
        .body(|ui| {
            if editing {
                show_request_form(ui, context);
                return;
            }
            if let Some(blocked) = &blocked {
                ui.label(
                    egui::RichText::new(blocked.describe())
                        .small()
                        .color(theme::WARNING),
                );
            }
            show_message(ui, "request", &view.exchange.request, &view.request_body);
        });
}

/// The form to edit the request and send it again (FR-019 to FR-024).
fn show_request_form(ui: &mut egui::Ui, context: &mut Context<'_>) {
    let view = context.view;
    let resending = context.resending;
    let Some(draft) = context.drafts.request.as_mut() else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label("Método:");
        ui.add(theme::field(&mut draft.method).desired_width(80.0));
        ui.label("Dirección:");
        ui.add(theme::field(&mut draft.url).desired_width(f32::INFINITY));
    });
    theme::caption(ui, "Cabeceras (una por línea, «nombre: valor»)");
    body::show_editor(
        ui,
        "request-draft-headers",
        &mut draft.headers,
        BodyKind::Plain,
    );
    if let Some(notice) = draft.omitted_notice() {
        ui.label(egui::RichText::new(notice).small().weak());
    }
    ui.add_space(4.0);
    theme::caption(ui, "Cuerpo");
    match &draft.body_edit {
        BodyEdit::Editable => {
            let kind = editor_kind(&draft.headers, &draft.body);
            body::show_json_tools(ui, "request-draft-body", &mut draft.body, kind);
            body::show_editor(ui, "request-draft-body", &mut draft.body, kind);
        }
        BodyEdit::Preserved(why) => {
            ui.label(
                egui::RichText::new(why.describe())
                    .small()
                    .color(theme::WARNING),
            );
            if !draft.body.is_empty() {
                body::show_viewer(ui, "request-draft-kept", &draft.body, BodyKind::Plain);
            }
        }
    }
    if let Some(error) = &draft.error {
        ui.colored_label(theme::DANGER, error);
    }
    ui.add_space(4.0);
    if draft.confirm_cancel {
        ui.colored_label(
            theme::WARNING,
            "Hay cambios sin guardar. Si sigues, se perderán.",
        );
        ui.horizontal(|ui| {
            if theme::danger_button(ui, "Descartar y continuar").clicked() {
                context.actions.close_request = true;
            }
            if ui.button("Seguir editando").clicked() {
                draft.confirm_cancel = false;
            }
        });
        return;
    }
    ui.horizontal(|ui| {
        if resending {
            ui.add_enabled(false, egui::Button::new("Reenviando…"));
        } else if theme::primary_button(ui, "Reenviar", true).clicked() {
            match draft.build(view.exchange.id) {
                Ok(request) => {
                    draft.error = None;
                    context.actions.resend = Some(request);
                }
                Err(message) => draft.error = Some(message),
            }
        }
        if ui.button("Cancelar").clicked() && draft.request_cancel() {
            context.actions.close_request = true;
        }
    });
}

/// The «Respuesta» side: the response, or the form to edit it.
fn show_response_side(ui: &mut egui::Ui, context: &mut Context<'_>) {
    let view = context.view;
    // With a saved edition there is something to start from even so.
    let blocked = response_blocked(view)
        .filter(|why| !(*why == Blocked::NoResponse && context.edition.is_some()));
    let editing =
        context.drafts.exchange == Some(view.exchange.id) && context.drafts.response.is_some();
    let id = ui.make_persistent_id("exchange-response");
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            ui.label(egui::RichText::new("Respuesta").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !editing {
                    let button =
                        ui.add_enabled(blocked.is_none(), egui::Button::new("Editar respuesta"));
                    if button.clicked() {
                        context.actions.edit_response = true;
                    }
                }
            });
        })
        .body(|ui| {
            if editing {
                show_response_form(ui, context);
                return;
            }
            if let Some(blocked) = &blocked {
                ui.label(
                    egui::RichText::new(blocked.describe())
                        .small()
                        .color(theme::WARNING),
                );
            }
            show_message(ui, "response", &view.exchange.response, &view.response_body);
        });
}

/// The form to edit the response (FR-007 to FR-013).
fn show_response_form(ui: &mut egui::Ui, context: &mut Context<'_>) {
    let view = context.view;
    let edition = context.edition;
    let Some(draft) = context.drafts.response.as_mut() else {
        return;
    };
    // The edition may arrive after the form was opened.
    if let Some(edition) = edition {
        draft.adopt_edition(view, edition);
    }
    if let Some(notice) = &draft.edition_notice {
        ui.label(egui::RichText::new(notice).small().color(theme::WARNING));
    }
    ui.horizontal(|ui| {
        ui.label("Estado HTTP:");
        ui.add(theme::field(&mut draft.status).desired_width(70.0));
    });
    theme::caption(ui, "Cabeceras (una por línea, «nombre: valor»)");
    body::show_editor(
        ui,
        "response-draft-headers",
        &mut draft.headers,
        BodyKind::Plain,
    );
    if let Some(notice) = draft.omitted_notice() {
        ui.label(egui::RichText::new(notice).small().weak());
    }
    ui.add_space(4.0);
    theme::caption(ui, "Cuerpo");
    match &draft.body_edit {
        BodyEdit::Editable => {
            let kind = editor_kind(&draft.headers, &draft.body);
            body::show_json_tools(ui, "response-draft-body", &mut draft.body, kind);
            body::show_editor(ui, "response-draft-body", &mut draft.body, kind);
        }
        BodyEdit::Preserved(why) => {
            ui.label(
                egui::RichText::new(why.describe())
                    .small()
                    .color(theme::WARNING),
            );
            if !draft.body.is_empty() {
                body::show_viewer(ui, "response-draft-kept", &draft.body, BodyKind::Plain);
            }
        }
    }
    if let Some(error) = &draft.error {
        ui.colored_label(theme::DANGER, error);
    }
    ui.add_space(4.0);
    if draft.confirm_cancel {
        ui.colored_label(
            theme::WARNING,
            "Hay cambios sin guardar. Si sigues, se perderán.",
        );
        ui.horizontal(|ui| {
            if theme::danger_button(ui, "Descartar y continuar").clicked() {
                context.actions.close_response = true;
            }
            if ui.button("Seguir editando").clicked() {
                draft.confirm_cancel = false;
            }
        });
        return;
    }
    ui.horizontal(|ui| {
        if theme::primary_button(ui, "💾 Guardar edición", true).clicked() {
            match draft.build() {
                Ok(edition) => {
                    draft.error = None;
                    context.actions.save = Some(edition);
                }
                Err(message) => draft.error = Some(message),
            }
        }
        if ui.button("Cancelar").clicked() && draft.request_cancel() {
            context.actions.close_response = true;
        }
        if let Some(key) = view.exchange.key.as_deref().filter(|_| edition.is_some()) {
            if theme::danger_button(ui, "✖ Descartar edición vigente").clicked() {
                context.actions.discard = Some(key.to_string());
            }
        }
    });
}

/// Headers and body of one side of the exchange.
fn show_message(ui: &mut egui::Ui, id: &str, message: &Message, body: &BodyView) {
    theme::caption(ui, &format!("Cabeceras ({})", message.headers.len()));
    if message.headers.is_empty() {
        ui.weak("Sin cabeceras.");
    } else {
        body::show_headers(
            ui,
            &format!("{id}-headers"),
            &headers_text(&message.headers),
        );
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        theme::caption(ui, "Cuerpo");
        ui.label(egui::RichText::new(size_text(body.size)).small().weak());
        if let Some(text) = body.text.as_ref().filter(|text| !text.is_empty()) {
            if ui.small_button("Copiar").clicked() {
                ui.ctx().copy_text(text.clone());
            }
        }
    });
    for note in &body.notes {
        ui.label(
            egui::RichText::new(describe_note(note))
                .small()
                .color(theme::WARNING),
        );
    }
    match body.text.as_deref() {
        Some("") => {
            ui.weak("Sin cuerpo.");
        }
        Some(text) => {
            body::show_viewer(
                ui,
                &format!("{id}-body"),
                text,
                BodyKind::from_view(body.json),
            );
        }
        None => {}
    }
    ui.add_space(8.0);
}
