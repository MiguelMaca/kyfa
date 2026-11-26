//! Paleta, tipografia y estilo global de Kyfa (modo nocturno).
//!
//! Grafito con un toque azulado en capas (fondo, tarjetas, controles), texto
//! blanco suave, un solo acento lavanda y colores pastel por categoria. Esquinas
//! redondeadas, sin bordes duros ni degradados. Segoe UI en todo.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, Theme, ThemePreference, Vec2,
};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x15, 0x17, 0x1C);
/// Barra lateral.
pub const BAR: Color32 = Color32::from_rgb(0x1A, 0x1C, 0x22);
/// Tarjetas.
pub const SURFACE: Color32 = Color32::from_rgb(0x20, 0x23, 0x2A);
/// Controles dentro de una tarjeta (botones, menus, filas elegidas).
pub const SURFACE_2: Color32 = Color32::from_rgb(0x2A, 0x2E, 0x37);
pub const SURFACE_3: Color32 = Color32::from_rgb(0x34, 0x38, 0x44);
pub const BORDER: Color32 = Color32::from_rgb(0x26, 0x29, 0x31);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x3A, 0x3E, 0x48);
pub const TEXT: Color32 = Color32::from_rgb(0xE8, 0xE9, 0xEE);
pub const MUTED: Color32 = Color32::from_rgb(0x9E, 0xA3, 0xB0);
pub const FAINT: Color32 = Color32::from_rgb(0x7D, 0x82, 0x91);

/// Acento: lavanda suave.
pub const ACCENT: Color32 = Color32::from_rgb(0x8E, 0x9B, 0xFF);
pub const ACCENT_HI: Color32 = Color32::from_rgb(0xA9, 0xB3, 0xFF);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x2A, 0x2F, 0x4A);
/// Texto sobre el acento.
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x15, 0x17, 0x1C);
/// Grabacion.
pub const CORAL: Color32 = Color32::from_rgb(0xF0, 0x8A, 0x8A);
pub const CORAL_HI: Color32 = Color32::from_rgb(0xF5, 0xA3, 0xA3);

pub const GREEN: Color32 = Color32::from_rgb(0x8F, 0xD4, 0xB0);
pub const GREEN_SOFT: Color32 = Color32::from_rgb(0x1C, 0x2A, 0x25);
pub const YELLOW: Color32 = Color32::from_rgb(0xF2, 0xC9, 0x8A);
pub const RED: Color32 = Color32::from_rgb(0xF0, 0x8A, 0x8A);
pub const RED_SOFT: Color32 = Color32::from_rgb(0x3A, 0x22, 0x26);

/// Color de cada categoria (pasteles: no deslumbran de noche).
const CAT_COLORS: [Color32; 6] = [
    Color32::from_rgb(0x7D, 0xBB, 0xEA), // celeste
    Color32::from_rgb(0xF0, 0xA3, 0x7A), // durazno
    Color32::from_rgb(0xE3, 0x9B, 0xBB), // rosa
    Color32::from_rgb(0x8F, 0xD4, 0xB0), // salvia
    Color32::from_rgb(0xC9, 0xB3, 0xF2), // lila
    Color32::from_rgb(0xE8, 0xCF, 0x8A), // arena
];
pub const OTHER_COLOR: Color32 = Color32::from_rgb(0x9B, 0xA1, 0xB0);

pub fn cat_color(i: usize, n_categories: usize) -> Color32 {
    if i >= n_categories {
        OTHER_COLOR
    } else {
        CAT_COLORS[i % CAT_COLORS.len()]
    }
}

pub const RADIUS: u8 = 9;
/// Esquinas de las tarjetas.
pub const CARD_RADIUS: u8 = 14;
/// Familia de rotulos (Bahnschrift si existe).
pub const SEMIBOLD: &str = "label";
pub const MONO: &str = "mono";

/// Rotulo (Bahnschrift). Se conserva el nombre por compatibilidad.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Numeros y valores (Cascadia Mono / Consolas).
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MONO.into()))
}

/// Segoe UI para texto corrido, Bahnschrift para rotulos y Cascadia/Consolas
/// para numeros. Si alguna falta, se usan las de egui.
fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let mut add = |key: &str, files: &[&str]| -> bool {
        for f in files {
            if let Ok(b) = std::fs::read(dir.join(f)) {
                defs.font_data
                    .insert(key.into(), Arc::new(FontData::from_owned(b)));
                return true;
            }
        }
        false
    };
    let has_body = add("body", &["segoeui.ttf"]);
    // Kyfa: todo en Segoe UI (seminegrita para rotulos); sus cifras ya son tabulares.
    let has_label = add("din", &["seguisb.ttf", "segoeui.ttf"]);
    let has_mono = add("num", &["segoeui.ttf", "CascadiaMono.ttf", "consola.ttf"]);

    let base: Vec<String> = defs.families[&FontFamily::Proportional].clone();
    let mut prop = base.clone();
    if has_body {
        prop.insert(0, "body".into());
    }
    let mut label = prop.clone();
    if has_label {
        label.insert(0, "din".into());
    }
    let mut num = defs.families[&FontFamily::Monospace].clone();
    if has_mono {
        num.insert(0, "num".into());
    }
    // Los simbolos (flechas, ✔) vienen de las fuentes de egui al final de la lista.
    num.extend(base.iter().cloned());
    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(FontFamily::Name(SEMIBOLD.into()), label);
    defs.families.insert(FontFamily::Name(MONO.into()), num.clone());
    defs.families.insert(FontFamily::Monospace, num);
    defs
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(ThemePreference::Dark);
    ctx.style_mut_of(Theme::Dark, |style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, semibold(14.0)),
            (TextStyle::Heading, semibold(26.0)),
            (TextStyle::Monospace, mono(13.0)),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(8.0, 8.0);
        s.button_padding = Vec2::new(10.0, 5.0);
        s.interact_size = Vec2::new(36.0, 30.0);
        s.slider_rail_height = 5.0;
        s.menu_margin = Margin::same(6);
        s.window_margin = Margin::same(10);
        s.combo_height = 320.0;
        s.scroll.bar_width = 6.0;
        s.scroll.floating = true;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = BG;
        v.window_fill = SURFACE_2;
        v.window_stroke = Stroke::new(1.0, BORDER_HI);
        v.window_fill = SURFACE;
        v.window_corner_radius = CornerRadius::same(RADIUS);
        v.menu_corner_radius = CornerRadius::same(RADIUS);
        v.window_shadow = Shadow {
            offset: [0, 6],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(150),
        };
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(150),
        };
        v.extreme_bg_color = Color32::from_rgb(0x12, 0x14, 0x18);
        v.faint_bg_color = SURFACE_2;
        v.code_bg_color = SURFACE_2;
        v.hyperlink_color = ACCENT_HI;
        v.warn_fg_color = YELLOW;
        v.error_fg_color = RED;
        v.slider_trailing_fill = true;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, TEXT);

        let r = CornerRadius::same(RADIUS);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = SURFACE;
        w.noninteractive.weak_bg_fill = SURFACE;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;

        w.inactive.bg_fill = SURFACE_3;
        w.inactive.weak_bg_fill = SURFACE_2;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;

        w.hovered.bg_fill = ACCENT_HI;
        w.hovered.weak_bg_fill = SURFACE_3;
        w.hovered.bg_stroke = Stroke::NONE;
        w.hovered.fg_stroke = Stroke::new(1.5, TEXT);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = ACCENT;
        w.active.weak_bg_fill = ACCENT_SOFT;
        w.active.bg_stroke = Stroke::NONE;
        w.active.fg_stroke = Stroke::new(1.5, TEXT);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;

        w.open.bg_fill = SURFACE_3;
        w.open.weak_bg_fill = SURFACE_3;
        w.open.bg_stroke = Stroke::NONE;
        w.open.corner_radius = r;
    });
}
