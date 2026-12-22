//! The brand in egui: fonts, colours, text styles.

use std::sync::Arc;

use egui::epaint::text::{FallbackRequest, FontInsert};
use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use wingmode_overlay::system_fonts;
use wingmode_theme::{Rgb, fonts, night};

pub const fn c(rgb: Rgb) -> Color32 {
    Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

pub const SURFACE_100: Color32 = c(night::SURFACE_100);
pub const SURFACE_200: Color32 = c(night::SURFACE_200);
pub const SURFACE_300: Color32 = c(night::SURFACE_300);
pub const LINE: Color32 = c(night::LINE);
pub const LINE_STRONG: Color32 = c(night::LINE_STRONG);
pub const INK: Color32 = c(night::INK);
pub const INK_MUTED: Color32 = c(night::INK_MUTED);
pub const ON_INK: Color32 = c(night::ON_INK);
pub const VOLT: Color32 = c(night::VOLT);
pub const ICE: Color32 = c(night::ICE);
pub const OK: Color32 = c(night::OK);
pub const AMBER: Color32 = c(night::AMBER);
pub const DANGER: Color32 = c(night::DANGER);
pub const ON_DANGER: Color32 = c(night::ON_DANGER);

pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}
pub fn sans_semibold() -> FontFamily {
    FontFamily::Name("sans-semibold".into())
}

pub fn sans(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn sans_bold(size: f32) -> FontId {
    FontId::new(size, sans_semibold())
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}
pub fn display_font(size: f32) -> FontId {
    FontId::new(size, display())
}

/// The brand's fonts; for a letter they lack, the system's.
fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::empty();
    for (family, name, bytes) in [
        (FontFamily::Proportional, "archivo", fonts::SANS_REGULAR),
        (sans_semibold(), "archivo-semibold", fonts::SANS_SEMIBOLD),
        (display(), "archivo-expanded", fonts::DISPLAY_EXTRABOLD),
        (FontFamily::Monospace, "geist-mono", fonts::MONO_REGULAR),
    ] {
        defs.font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
        defs.families.insert(family, vec![name.into()]);
    }
    ctx.set_fonts(defs);
    ctx.add_font_provider(Arc::new(|r: &FallbackRequest<'_>| {
        let bold = matches!(r.family, FontFamily::Name(_));
        let font = system_fonts::with(r.cluster.chars().next()?, bold)?;
        Some(FontInsert::new(
            font.name,
            FontData::from_static(font.bytes),
            Vec::new(),
        ))
    }));
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);

    let mut v = Visuals::dark();
    v.override_text_color = Some(INK);
    v.panel_fill = SURFACE_100;
    v.window_fill = SURFACE_200;
    v.extreme_bg_color = SURFACE_300;
    v.faint_bg_color = SURFACE_300;
    v.hyperlink_color = ICE;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(168, 216, 255, 70);
    v.selection.stroke = Stroke::new(1.0, ICE);
    v.text_cursor.stroke = Stroke::new(2.0, VOLT);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = SURFACE_200;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, INK);
    w.inactive.bg_fill = SURFACE_300;
    w.inactive.weak_bg_fill = SURFACE_300;
    w.inactive.bg_stroke = Stroke::new(1.0, LINE_STRONG);
    w.inactive.fg_stroke = Stroke::new(1.0, INK);
    w.hovered.bg_fill = SURFACE_300;
    w.hovered.weak_bg_fill = SURFACE_300;
    w.hovered.bg_stroke = Stroke::new(1.0, INK_MUTED);
    w.hovered.fg_stroke = Stroke::new(1.0, INK);
    w.active.bg_fill = SURFACE_300;
    w.active.weak_bg_fill = SURFACE_300;
    w.active.bg_stroke = Stroke::new(2.0, ICE);
    w.active.fg_stroke = Stroke::new(1.0, INK);
    w.open.bg_fill = SURFACE_300;
    w.open.weak_bg_fill = SURFACE_300;
    w.open.bg_stroke = Stroke::new(1.0, ICE);
    for wv in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        wv.corner_radius = egui::CornerRadius::same(10);
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, sans_bold(20.0)),
            (TextStyle::Body, sans(14.0)),
            (TextStyle::Button, sans_bold(14.0)),
            (TextStyle::Monospace, mono(13.0)),
            (TextStyle::Small, sans(12.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(7.0, 7.0);
        s.spacing.button_padding = egui::vec2(14.0, 8.0);
        s.spacing.interact_size.y = 28.0;
    });
}
