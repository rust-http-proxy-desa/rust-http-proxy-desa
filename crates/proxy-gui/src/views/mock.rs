//! The simulated back-end: its server, its endpoints and what it receives
//! (specs/012-mock-backend, contracts/ui-behavior.md).

use eframe::egui::{self, Margin, RichText, Ui};
use proxy_core::api::Command;
use proxy_core::mock::MockMethod;

use super::dialog::{self, Tone};
use super::{body, method_text};
use crate::body_text::BodyKind;
use crate::mock_edit::{MockTab, SAVED_NOTICE};
use crate::state::{AppState, Navigation};
use crate::theme;

const EMPTY_ENDPOINTS: &str = "No hay end-points: el servidor responde 404 a todo.";
const EMPTY_REQUESTS: &str = "Aún no hay peticiones.";
const NOTHING_OPEN: &str = "Elige un end-point de la lista";

/// Draws the screen; returns the commands the user triggered.
pub fn show(ui: &mut Ui, state: &mut AppState) -> Vec<Command> {
    let mut commands = Vec::new();
    egui::Panel::top("mock_server_bar")
        // A frame of its own has no fill: without one the bar is black.
        .frame(
            egui::Frame::new()
                .fill(ui.visuals().window_fill)
                .inner_margin(Margin::symmetric(16, 8)),
        )
        .show(ui, |ui| server_bar(ui, state, &mut commands));
    egui::Panel::left("mock_left")
        .default_size(320.0)
        .show(ui, |ui| left_column(ui, state, &mut commands));
    egui::CentralPanel::default().show(ui, |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| editor(ui, state, &mut commands));
    });
    delete_confirmation(ui, state, &mut commands);
    commands
}

fn server_bar(ui: &mut Ui, state: &mut AppState, commands: &mut Vec<Command>) {
    let mock = &mut state.mock;
    ui.horizontal_wrapped(|ui| {
        ui.label("Puerto:");
        let field = ui.add_enabled(
            !mock.running,
            theme::field(&mut mock.port_text).desired_width(60.0),
        );
        if field.lost_focus() {
            commands.extend(mock.remember_port());
        }
        if mock.running {
            if ui.button("Detener").clicked() {
                commands.push(Command::StopMock);
            }
            ui.label(RichText::new("● Iniciado").color(theme::SUCCESS));
            let address = format!("http://127.0.0.1:{}", mock.port);
            ui.label(RichText::new(&address).monospace());
            if ui.button("Copiar").clicked() {
                ui.ctx().copy_text(address);
            }
        } else {
            if theme::primary_button(ui, "Iniciar servidor", true).clicked() {
                commands.extend(mock.start());
            }
            ui.label(RichText::new("○ Detenido").weak());
        }
        if let Some(error) = &mock.port_error {
            ui.label(RichText::new(error).color(theme::DANGER));
        }
    });
}

fn left_column(ui: &mut Ui, state: &mut AppState, commands: &mut Vec<Command>) {
    let tabs = [
        (
            MockTab::Endpoints,
            format!("End-points ({})", state.mock.endpoints.len()),
        ),
        (
            MockTab::Requests,
            format!("Peticiones ({})", state.mock.requests.len()),
        ),
    ];
    theme::segmented(ui, |ui| {
        for (tab, name) in tabs {
            if ui.selectable_label(state.mock.tab == tab, name).clicked() {
                state.mock.tab = tab;
            }
        }
    });
    ui.add_space(6.0);
    let go_to = match state.mock.tab {
        MockTab::Endpoints => endpoint_list(ui, state),
        MockTab::Requests => request_list(ui, state),
    };
    if let Some(navigation) = go_to {
        commands.extend(state.navigate(navigation));
    }
}

fn endpoint_list(ui: &mut Ui, state: &AppState) -> Option<Navigation> {
    let mut go_to = None;
    if ui.button("+ Nuevo end-point").clicked() {
        go_to = Some(Navigation::NewMock {
            method: MockMethod::Get,
            path: "/".to_string(),
        });
    }
    ui.add_space(4.0);
    if state.mock.endpoints.is_empty() {
        ui.label(RichText::new(EMPTY_ENDPOINTS).weak());
        return go_to;
    }
    let open = state
        .mock
        .draft
        .as_ref()
        .and_then(|draft| draft.original.as_ref());
    egui::ScrollArea::vertical()
        .id_salt("mock_endpoints")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for endpoint in &state.mock.endpoints {
                let id = endpoint.id();
                ui.horizontal(|ui| {
                    ui.label(method_text(endpoint.method.as_str()));
                    ui.label(
                        RichText::new(endpoint.status.to_string())
                            .color(theme::status_color(Some(endpoint.status))),
                    );
                    let path = RichText::new(&endpoint.path).monospace();
                    let row = egui::Button::selectable(open == Some(&id), path).truncate();
                    if ui.add(row).clicked() {
                        go_to = Some(Navigation::OpenMock(id.clone()));
                    }
                });
            }
        });
    go_to
}

/// The time of day of an RFC 3339 instant.
fn time_of(at: &str) -> &str {
    at.get(11..19).unwrap_or(at)
}

fn request_list(ui: &mut Ui, state: &AppState) -> Option<Navigation> {
    let mut go_to = None;
    if state.mock.requests.is_empty() {
        ui.label(RichText::new(EMPTY_REQUESTS).weak());
        return go_to;
    }
    egui::ScrollArea::vertical()
        .id_salt("mock_requests")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for request in &state.mock.requests {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(time_of(&request.at)).weak().small());
                    ui.label(method_text(&request.method));
                    ui.label(
                        RichText::new(request.status.to_string())
                            .color(theme::status_color(Some(request.status))),
                    );
                    ui.add(egui::Label::new(RichText::new(&request.path).monospace()).truncate());
                });
                if !request.matched {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("⚠ Sin end-point")
                                .small()
                                .color(theme::WARNING),
                        );
                        if let Some((method, path)) = state.mock.creatable(request) {
                            if ui.small_button("Crear end-point").clicked() {
                                go_to = Some(Navigation::NewMock { method, path });
                            }
                        }
                    });
                }
            }
        });
    go_to
}

/// What a path with parameters accepts, with an example; `None` without them.
fn parameter_hint(path: &str) -> Option<String> {
    let is_parameter = |segment: &str| segment.len() > 1 && segment.starts_with(':');
    if !path.split('/').any(is_parameter) {
        return None;
    }
    let example: Vec<&str> = path
        .split('/')
        .map(|segment| if is_parameter(segment) { "1" } else { segment })
        .collect();
    Some(format!(
        "Cada «:nombre» acepta cualquier valor de un segmento; por ejemplo, responde a {}.",
        example.join("/")
    ))
}

fn editor(ui: &mut Ui, state: &mut AppState, commands: &mut Vec<Command>) {
    let Some(draft) = &mut state.mock.draft else {
        ui.label(RichText::new(NOTHING_OPEN).weak());
        return;
    };
    ui.horizontal(|ui| {
        theme::caption(ui, "Verbo");
        theme::segmented(ui, |ui| {
            for method in MockMethod::ALL {
                let name = RichText::new(method.as_str())
                    .monospace()
                    .color(theme::method_color(method.as_str()));
                if ui.selectable_label(draft.method == method, name).clicked() {
                    draft.method = method;
                }
            }
        });
    });
    ui.horizontal(|ui| {
        theme::caption(ui, "Ruta");
        let width = (ui.available_width() - 140.0).max(120.0);
        ui.add(
            theme::field(&mut draft.path)
                .id_salt(("mock-path", draft.serial))
                .code_editor()
                .desired_width(width),
        );
        theme::caption(ui, "Estado");
        ui.add(
            theme::field(&mut draft.status)
                .id_salt(("mock-status", draft.serial))
                .desired_width(44.0),
        );
    });
    if let Some(hint) = parameter_hint(&draft.path) {
        ui.label(RichText::new(hint).small().weak());
    }
    ui.add_space(6.0);
    theme::caption(ui, "Cuerpo de respuesta");
    let status = draft.status.trim();
    if matches!(status, "204" | "304") && !draft.body.is_empty() {
        ui.label(
            RichText::new(format!("⚠ Con el estado {status} el cuerpo no se envía."))
                .color(theme::WARNING),
        );
    }
    let kind = if draft.body.trim_start().starts_with(['{', '[']) {
        BodyKind::Json
    } else {
        BodyKind::Plain
    };
    let id = format!("mock-body-{}", draft.serial);
    body::show_json_tools(ui, &id, &mut draft.body, kind);
    body::show_editor(ui, &id, &mut draft.body, kind);
    ui.add_space(6.0);

    let dirty = draft.is_dirty();
    let new = draft.original.is_none();
    let mut close = false;
    let mut delete = None;
    ui.horizontal_wrapped(|ui| {
        if theme::primary_button(ui, "Guardar", dirty).clicked() {
            commands.extend(draft.save());
        }
        let back = if new { "Cancelar" } else { "Revertir cambios" };
        if ui.add_enabled(dirty, egui::Button::new(back)).clicked() {
            if new {
                close = true;
            } else {
                draft.revert();
            }
        }
        if draft.original.is_some() && theme::danger_button(ui, "Borrar end-point").clicked() {
            delete = draft.original.clone();
        }
    });
    if let Some(error) = &draft.error {
        ui.label(RichText::new(error).color(theme::DANGER));
    }
    if draft.just_saved() {
        ui.label(RichText::new(SAVED_NOTICE).color(theme::SUCCESS));
    }
    if close {
        state.mock.draft = None;
    }
    if delete.is_some() {
        state.mock.delete_confirm = delete;
    }
}

fn delete_confirmation(ui: &mut Ui, state: &mut AppState, commands: &mut Vec<Command>) {
    let Some(id) = &state.mock.delete_confirm else {
        return;
    };
    let named = format!("{} {}", id.method.as_str(), id.path);
    let mut confirm = false;
    let mut cancel = false;
    let id = ui.make_persistent_id("delete-mock");
    let modal = dialog::show(
        ui.ctx(),
        id,
        Tone::Danger,
        "Borrar end-point",
        |ui| {
            ui.label("Se borrará este end-point:");
            ui.label(RichText::new(&named).monospace().strong());
        },
        |ui| {
            confirm = theme::confirm_danger_button(ui, "Borrar").clicked();
            cancel = ui.button("Cancelar").clicked();
        },
    );
    if confirm {
        commands.extend(state.mock.confirm_delete());
    } else if cancel || modal.should_close() {
        state.mock.delete_confirm = None;
    }
}
