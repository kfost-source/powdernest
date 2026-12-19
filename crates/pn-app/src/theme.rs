//! The dark theme: neutral surfaces, one accent colour, status colours used
//! only for status. Text colours meet WCAG AA against the panel colour.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(0x17, 0x18, 0x1b);
pub const PANEL: Color32 = Color32::from_rgb(0x1e, 0x20, 0x24);
pub const RAISED: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x33);
pub const RAISED_HOVER: Color32 = Color32::from_rgb(0x34, 0x38, 0x40);
pub const LINE: Color32 = Color32::from_rgb(0x3a, 0x3e, 0x46);
/// Primary text: 13.6:1 on PANEL.
pub const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xeb);
/// Secondary text: 7.2:1 on PANEL.
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xa8, 0xad, 0xb5);
pub const ACCENT: Color32 = Color32::from_rgb(0x4c, 0x9a, 0xff);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x2b, 0x5f, 0xb0);
/// Status colours, always paired with an icon and a word.
pub const OK: Color32 = Color32::from_rgb(0x56, 0xd3, 0x64);
pub const WARN: Color32 = Color32::from_rgb(0xe3, 0xb3, 0x41);
pub const BAD: Color32 = Color32::from_rgb(0xff, 0x7b, 0x72);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(11.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.indent = 14.0;
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = Color32::from_rgb(0x12, 0x13, 0x15);
        v.faint_bg_color = Color32::from_rgb(0x23, 0x25, 0x2a);
        v.override_text_color = Some(TEXT);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = BAD;
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.window_stroke = Stroke::new(1.0, LINE);
        let r = CornerRadius::same(5);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;
        w.inactive.bg_fill = RAISED;
        w.inactive.weak_bg_fill = RAISED;
        w.inactive.bg_stroke = Stroke::new(1.0, LINE);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;
        w.hovered.bg_fill = RAISED_HOVER;
        w.hovered.weak_bg_fill = RAISED_HOVER;
        w.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.hovered.corner_radius = r;
        w.active.bg_fill = ACCENT_DIM;
        w.active.weak_bg_fill = ACCENT_DIM;
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.active.corner_radius = r;
        w.open.bg_fill = RAISED;
        w.open.weak_bg_fill = RAISED;
        w.open.bg_stroke = Stroke::new(1.0, ACCENT);
        w.open.corner_radius = r;
    });
}
