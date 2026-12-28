//! The shape every modal window of the app shares: a header with a mark that
//! says what kind of question it is, the text, and a bar with the buttons at
//! the right, the main one last.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, Sense,
    Stroke, Ui,
};

use crate::theme;

const WIDTH: f32 = 440.0;
const PADDING: i8 = 20;

/// What the window is about; it picks the mark and its colour.
#[derive(Debug, Clone, Copy)]
pub enum Tone {
    /// A change to confirm.
    Question,
    /// Something may be lost.
    Caution,
    /// Something is destroyed.
    Danger,
}

/// Draws a window over a dimmed app. `body` fills the middle and `actions` the
/// bar, from right to left: the main button first, then the way out.
pub fn show(
    ctx: &egui::Context,
    id: egui::Id,
    tone: Tone,
    title: &str,
    body: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui),
) -> egui::ModalResponse<()> {
    modal(ctx, id, |ui| {
        section(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                mark(ui, tone);
                ui.label(RichText::new(title).size(18.0).strong());
            });
            ui.add_space(12.0);
            body(ui);
        });
        let line = ui.visuals().widgets.noninteractive.bg_stroke;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(rect.x_range(), rect.center().y, line);
        footer(ui, actions);
    })
}

/// The window shown while something runs: nothing to press.
pub fn busy(ctx: &egui::Context, id: egui::Id, text: &str) {
    modal(ctx, id, |ui| {
        section(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.add(egui::Spinner::new().size(22.0).color(theme::ACCENT));
                ui.label(RichText::new(text).size(15.0));
            });
        });
    });
}

/// A consequence that must not be missed.
pub fn callout(ui: &mut Ui, color: Color32, text: &str) {
    Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).strong());
        });
}

fn modal(ctx: &egui::Context, id: egui::Id, add: impl FnOnce(&mut Ui)) -> egui::ModalResponse<()> {
    let style = ctx.global_style();
    let frame = Frame::popup(&style)
        .inner_margin(Margin::ZERO)
        .corner_radius(CornerRadius::same(12));
    egui::Modal::new(id)
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(140))
        .show(ctx, |ui| {
            ui.set_width(WIDTH.min(ui.ctx().content_rect().width() - 48.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        })
}

fn section(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin::same(PADDING))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui);
        });
}

fn footer(ui: &mut Ui, actions: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(CornerRadius {
            nw: 0,
            ne: 0,
            sw: 12,
            se: 12,
        })
        .inner_margin(Margin::symmetric(PADDING, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 32.0;
                ui.spacing_mut().button_padding.x = 16.0;
                ui.with_layout(Layout::right_to_left(Align::Center), actions);
            });
        });
}

/// A round badge with a sign, tinted with the colour of the tone.
fn mark(ui: &mut Ui, tone: Tone) {
    let (sign, color) = match tone {
        Tone::Question => ("?", theme::ACCENT),
        Tone::Caution => ("!", theme::WARNING),
        Tone::Danger => ("!", theme::DANGER),
    };
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(32.0), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), 16.0, color.gamma_multiply(0.15));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        sign,
        FontId::proportional(18.0),
        color,
    );
}
