//! Inspector: the request and the response of the selected traffic entry.
//! Everything shown here comes from memory; nothing of it is stored.

use eframe::egui;
use proxy_core::api::Command;
use proxy_core::inspector::{BodyNote, BodyView, Message, REDACTED};

use super::{source_color, source_label};
use crate::state::{AppState, ExchangeView, Inspected};
use crate::theme;

/// Height after which a body scrolls.
const BODY_MAX_HEIGHT: f32 = 380.0;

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
        BodyNote::CutForDisplay { shown, total } => format!(
            "Solo se muestran los primeros {} de {}.",
            size_text(*shown),
            size_text(*total)
        ),
    }
}

/// A size in bytes as a short text: `512 B`, `3.4 KB`, `1.2 MB`.
pub fn size_text(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KB {
        format!("{bytes} B")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / (KB * KB))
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

/// Draws the inspector; returns the commands triggered.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) -> Vec<Command> {
    let mut open_stored = None;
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
            egui::ScrollArea::vertical()
                .id_salt("exchange")
                .auto_shrink([false, false])
                .show(ui, |ui| open_stored = show_ready(ui, view, stored));
        }
    }
    open_stored
        .map(|key| state.select(&key))
        .into_iter()
        .collect()
}

/// Draws a loaded exchange. Returns the key of the stored response the user
/// asked to open, if any.
fn show_ready(ui: &mut egui::Ui, view: &ExchangeView, stored: Option<&str>) -> Option<String> {
    let exchange = &view.exchange;
    let mut open = None;
    ui.horizontal_wrapped(|ui| {
        theme::chip(ui, &exchange.method);
        theme::badge(
            ui,
            &format!("HTTP {}", exchange.status),
            theme::status_color(Some(exchange.status)),
        );
        theme::badge(
            ui,
            source_label(exchange.source),
            source_color(exchange.source),
        );
    });
    ui.add(egui::Label::new(egui::RichText::new(&exchange.url).strong()).wrap());
    ui.label(egui::RichText::new(&exchange.at).small().weak());
    if let Some(key) = stored {
        if ui.button("Abrir en respuestas guardadas").clicked() {
            open = Some(key.to_string());
        }
    }
    ui.add_space(4.0);
    egui::CollapsingHeader::new(egui::RichText::new("Respuesta").strong())
        .id_salt("exchange-response")
        .default_open(true)
        .show(ui, |ui| {
            show_message(ui, "response", &exchange.response, &view.response_body);
        });
    egui::CollapsingHeader::new(egui::RichText::new("Petición").strong())
        .id_salt("exchange-request")
        .default_open(true)
        .show(ui, |ui| {
            show_message(ui, "request", &exchange.request, &view.request_body);
        });
    open
}

/// Headers and body of one side of the exchange.
fn show_message(ui: &mut egui::Ui, id: &str, message: &Message, body: &BodyView) {
    theme::caption(ui, &format!("Cabeceras ({})", message.headers.len()));
    if message.headers.is_empty() {
        ui.weak("Sin cabeceras.");
    } else {
        read_only(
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
            egui::ScrollArea::vertical()
                .id_salt(format!("{id}-body-scroll"))
                .max_height(BODY_MAX_HEIGHT)
                .show(ui, |ui| read_only(ui, &format!("{id}-body"), text));
        }
        None => {}
    }
    ui.add_space(8.0);
}

/// Text the user can select and copy but not change.
fn read_only(ui: &mut egui::Ui, id: &str, text: &str) {
    let mut shown = text;
    ui.add(
        egui::TextEdit::multiline(&mut shown)
            .id_salt(id)
            .code_editor()
            .desired_width(f32::INFINITY)
            .desired_rows(1),
    );
}
