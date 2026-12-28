//! Look of the app: palette, spacing and the small building blocks the views
//! share. It only draws; no state lives here.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Stroke, TextStyle,
    Ui,
};

/// Main colour: links, focus and the selected option.
pub const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);
/// Errors and destructive actions.
pub const DANGER: Color32 = Color32::from_rgb(220, 38, 38);
/// Things worth a second look.
pub const WARNING: Color32 = Color32::from_rgb(217, 119, 6);
/// Good state: listening, active.
pub const SUCCESS: Color32 = Color32::from_rgb(22, 163, 74);
/// Neutral grey for values that do not exist.
const NEUTRAL: Color32 = Color32::from_rgb(107, 114, 128);

const WIDGET_RADIUS: u8 = 6;
const CARD_RADIUS: u8 = 10;

/// Colours that change between the light and the dark theme.
struct Palette {
    page: Color32,
    card: Color32,
    border: Color32,
    field: Color32,
    control: Color32,
    control_hover: Color32,
    control_active: Color32,
    text: Color32,
    selected_bg: Color32,
    selected_text: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            page: Color32::from_rgb(17, 20, 26),
            card: Color32::from_rgb(27, 32, 41),
            border: Color32::from_rgb(52, 60, 73),
            field: Color32::from_rgb(20, 24, 31),
            control: Color32::from_rgb(40, 47, 59),
            control_hover: Color32::from_rgb(51, 59, 74),
            control_active: Color32::from_rgb(63, 73, 91),
            text: Color32::from_rgb(229, 231, 235),
            selected_bg: Color32::from_rgb(37, 70, 130),
            selected_text: Color32::from_rgb(191, 219, 254),
        }
    } else {
        Palette {
            page: Color32::from_rgb(244, 246, 249),
            card: Color32::from_rgb(255, 255, 255),
            border: Color32::from_rgb(218, 224, 232),
            field: Color32::from_rgb(255, 255, 255),
            control: Color32::from_rgb(236, 240, 245),
            control_hover: Color32::from_rgb(225, 231, 240),
            control_active: Color32::from_rgb(210, 219, 232),
            text: Color32::from_rgb(31, 41, 55),
            selected_bg: Color32::from_rgb(191, 219, 254),
            selected_text: Color32::from_rgb(30, 64, 175),
        }
    }
}

/// Applies the look to both the light and the dark theme; the system picks.
pub fn apply(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let p = palette(style.visuals.dark_mode);
        let round = CornerRadius::same(WIDGET_RADIUS);
        let border = Stroke::new(1.0, p.border);
        let hover_border = Stroke::new(1.0, ACCENT.gamma_multiply(0.6));

        let v = &mut style.visuals;
        v.panel_fill = p.page;
        v.window_fill = p.card;
        v.extreme_bg_color = p.field;
        v.faint_bg_color = p.page;
        v.window_stroke = border;
        v.window_corner_radius = CornerRadius::same(CARD_RADIUS);
        v.menu_corner_radius = CornerRadius::same(WIDGET_RADIUS);
        // The selected option, the focus ring of a field and the text highlight.
        v.selection.bg_fill = p.selected_bg;
        v.selection.stroke = Stroke::new(1.0, p.selected_text);
        v.hyperlink_color = ACCENT;

        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = border;
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        w.noninteractive.corner_radius = round;
        for (state, fill, stroke, text_width) in [
            (&mut w.inactive, p.control, border, 1.0),
            (&mut w.hovered, p.control_hover, hover_border, 1.0),
            (&mut w.active, p.control_active, hover_border, 1.0),
            (&mut w.open, p.control_active, hover_border, 1.0),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = stroke;
            state.fg_stroke = Stroke::new(text_width, p.text);
            state.corner_radius = round;
        }

        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.window_margin = Margin::same(16);
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(22.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(14.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(12.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}

/// Colour of an HTTP status: green for success, blue for redirects, amber
/// for the client's mistakes, red for the server's, grey when there is none.
pub fn status_color(status: Option<u16>) -> Color32 {
    match status {
        Some(200..=299) => SUCCESS,
        Some(300..=399) => ACCENT,
        Some(400..=499) => WARNING,
        Some(500..=599) => DANGER,
        _ => NEUTRAL,
    }
}

/// Colour of an HTTP method, so a list can be read at a glance: reading is
/// blue, creating green, changing amber and removing red. Any other is grey.
pub fn method_color(method: &str) -> Color32 {
    match method.to_ascii_uppercase().as_str() {
        "GET" => ACCENT,
        "POST" => SUCCESS,
        "PUT" | "PATCH" => WARNING,
        "DELETE" => DANGER,
        _ => NEUTRAL,
    }
}

/// A rounded panel that groups one topic, as wide as the space it has.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let fill = ui.visuals().window_fill;
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Title of a card with a line saying what it is for.
pub fn card_title(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(17.0).strong());
    ui.label(RichText::new(subtitle).weak());
    ui.add_space(6.0);
}

/// A row inside a card: slightly set back from it, to hold one item of a list.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let fill = ui.visuals().faint_bg_color;
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Groups options in a pill, like a segmented control. Put selectable labels
/// inside.
pub fn segmented<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let fill = ui.visuals().widgets.inactive.weak_bg_fill;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(add).inner
        })
        .inner
}

/// A small coloured pill with a short text. The response is the pill's, so a
/// caller can add a hover text to it.
pub fn badge(ui: &mut Ui, text: &str, color: Color32) -> Response {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.14))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        })
        .response
}

/// A value in code font, such as a path prefix.
pub fn chip(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .fill(ACCENT.gamma_multiply(0.12))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().color(ACCENT));
        });
}

/// A small, muted label in capitals that names a block of the screen.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(11.0)
            .strong()
            .color(ui.visuals().weak_text_color()),
    );
}

/// A single-line field with room to breathe.
pub fn field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(Margin::symmetric(8, 6))
}

/// A field that fills the line, with its action button at the right end.
/// Returns the response of the button.
pub fn field_with_button(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    button: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let response = button(ui);
            ui.add(
                field(text)
                    .hint_text(hint)
                    .desired_width(ui.available_width()),
            );
            response
        })
        .inner
    })
    .inner
}

/// The main action of a form, filled with the accent colour.
pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut w.inactive, ACCENT),
            (&mut w.hovered, ACCENT.gamma_multiply(0.85)),
            (&mut w.active, ACCENT.gamma_multiply(0.7)),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        }
        ui.add_enabled(enabled, egui::Button::new(text))
    })
    .inner
}

/// The destructive answer of a window that confirms: filled in red.
pub fn confirm_danger_button(ui: &mut Ui, text: &str) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut w.inactive, DANGER),
            (&mut w.hovered, DANGER.gamma_multiply(0.85)),
            (&mut w.active, DANGER.gamma_multiply(0.7)),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        }
        ui.add(egui::Button::new(text))
    })
    .inner
}

/// An action that destroys something: red text on a plain background.
pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            state.weak_bg_fill = Color32::TRANSPARENT;
            state.bg_stroke = Stroke::new(1.0, DANGER.gamma_multiply(0.5));
            state.fg_stroke = Stroke::new(1.0, DANGER);
        }
        ui.add(egui::Button::new(text))
    })
    .inner
}

/// Colours of the pieces of a JSON text. Every colour has a contrast of at
/// least 4.5:1 over the field of its theme (WCAG AA, SC-007): the tests
/// measure it, so a change here that makes text hard to read fails them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonPalette {
    pub key: Color32,
    pub string: Color32,
    pub number: Color32,
    pub boolean: Color32,
    pub null: Color32,
    pub punct: Color32,
}

impl JsonPalette {
    /// The colour of a kind of piece; blanks and broken pieces have none and
    /// are drawn with the colour of normal text.
    pub fn color(&self, kind: proxy_core::jsontext::TokenKind) -> Option<Color32> {
        use proxy_core::jsontext::TokenKind;
        match kind {
            TokenKind::Key => Some(self.key),
            TokenKind::String => Some(self.string),
            TokenKind::Number => Some(self.number),
            TokenKind::Bool => Some(self.boolean),
            TokenKind::Null => Some(self.null),
            TokenKind::Punct => Some(self.punct),
            TokenKind::Space | TokenKind::Invalid => None,
        }
    }
}

/// The JSON colours of the light or the dark theme.
pub fn json_palette(dark: bool) -> JsonPalette {
    if dark {
        JsonPalette {
            key: Color32::from_rgb(125, 180, 255),
            string: Color32::from_rgb(110, 215, 160),
            number: Color32::from_rgb(251, 191, 110),
            boolean: Color32::from_rgb(196, 160, 255),
            null: Color32::from_rgb(255, 140, 190),
            punct: Color32::from_rgb(156, 163, 175),
        }
    } else {
        JsonPalette {
            key: Color32::from_rgb(3, 102, 214),
            string: Color32::from_rgb(4, 120, 87),
            number: Color32::from_rgb(180, 83, 9),
            boolean: Color32::from_rgb(126, 34, 206),
            null: Color32::from_rgb(190, 24, 93),
            punct: Color32::from_rgb(75, 85, 99),
        }
    }
}
