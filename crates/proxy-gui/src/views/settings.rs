//! The settings page: targets, cache sets and the HTTPS certificate, in as
//! many columns as the window has room for.

use eframe::egui;
use proxy_core::api::Command;

use super::data_dir;
use super::endpoints::EndpointsPanel;
use super::sets::SetsPanel;
use super::status::CaPanel;
use super::targets::TargetsPanel;
use crate::settings_layout::{arrange, column_widths, columns_for, Card, GAP};
use crate::state::AppState;
use crate::theme;

/// What each card of the page remembers between frames.
#[derive(Debug, Default)]
pub struct SettingsPanels {
    pub targets: TargetsPanel,
    pub sets: SetsPanel,
    pub ca: CaPanel,
    pub endpoints: EndpointsPanel,
}

/// Draws the page; returns the commands triggered.
pub fn show(ui: &mut egui::Ui, panels: &mut SettingsPanels, state: &mut AppState) -> Vec<Command> {
    let mut commands = Vec::new();
    egui::ScrollArea::vertical()
        .id_salt("settings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(8.0);
            ui.heading("Configuración");
            ui.label(
                egui::RichText::new("Adónde va el proxy, dónde guarda y cómo habla HTTPS.").weak(),
            );
            ui.add_space(8.0);

            let available = ui.available_width();
            let columns = columns_for(available);
            let widths = column_widths(available, columns, GAP);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for (cards, width) in arrange(columns).into_iter().zip(widths) {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        for card in cards {
                            show_card(ui, card, panels, state, &mut commands);
                        }
                    });
                }
            });
            ui.add_space(8.0);
        });
    commands
}

/// One card: its title and what it is for, then its panel.
fn show_card(
    ui: &mut egui::Ui,
    card: Card,
    panels: &mut SettingsPanels,
    state: &mut AppState,
    commands: &mut Vec<Command>,
) {
    let (title, subtitle) = match card {
        Card::Targets => (
            "Destinos",
            "A qué servidor reenvía el proxy las peticiones de tu app.",
        ),
        Card::Sets => (
            "Conjuntos",
            "Cada conjunto guarda sus propias respuestas y destinos.",
        ),
        Card::DataDir => (
            "Carpeta de datos",
            "Dónde se guardan las respuestas, las ediciones y los destinos.",
        ),
        Card::Certificate => (
            "Certificado HTTPS",
            "Instálalo y confía en él para que la app acepte el HTTPS del proxy.",
        ),
        Card::Endpoints => (
            "End-points marcados",
            "En modo Selectivo, estos salen del caché; el resto va al servidor.",
        ),
    };
    theme::card(ui, |ui| {
        theme::card_title(ui, title, subtitle);
        match card {
            Card::Targets => commands.extend(panels.targets.show(ui, state)),
            Card::Sets => commands.extend(panels.sets.show(ui, state)),
            Card::DataDir => commands.extend(data_dir::show(ui, state)),
            Card::Certificate => commands.extend(panels.ca.show(ui, state)),
            Card::Endpoints => commands.extend(panels.endpoints.show(ui, state)),
        }
    });
}
