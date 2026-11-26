//! Componentes visuales de Kyfa (dibujados a mano).
//!
//! Reglas del estilo: tarjetas en capas sin bordes duros, esquinas redondeadas,
//! interruptores tipo pastilla, medidores lisos y los iconos de dispositivos
//! dibujados con lineas (no emojis).

use super::theme::*;
use crate::model::DevKind;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout,
    Margin, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

/// Quita el emoji inicial de un rotulo ("💾  Guardar clip" -> "Guardar clip").
/// Si el rotulo es solo un simbolo, se deja tal cual.
pub fn clean_label(text: &str) -> &str {
    let t = text.trim_start();
    if let Some((first, rest)) = t.split_once(char::is_whitespace) {
        let rest = rest.trim_start();
        if !first.chars().any(char::is_alphanumeric) && rest.chars().any(char::is_alphanumeric) {
            return rest;
        }
    }
    t
}

fn radius() -> CornerRadius {
    CornerRadius::same(RADIUS)
}

/// Panel: superficie con borde fino que ocupa todo el ancho.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_tinted(ui, None, add)
}

/// Tarjeta; con `tint`, un borde suave de ese color (estado: en vivo, silenciado...).
pub fn card_tinted<R>(ui: &mut Ui, tint: Option<Color32>, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(SURFACE)
        .stroke(match tint {
            Some(c) => Stroke::new(1.0, c.gamma_multiply(0.45)),
            None => Stroke::NONE,
        })
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Se conserva por compatibilidad: el estilo nuevo no usa brillos.
#[allow(dead_code)]
pub fn vertical_glow(_p: &egui::Painter, _rect: Rect, _color: Color32) {}

/// Cabecera de panel: rotulo en mayusculas + descripcion, contenido a la derecha.
pub fn card_header(ui: &mut Ui, _icon: &str, title: &str, subtitle: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .font(semibold(16.0))
                                .color(TEXT),
                        )
                        .truncate(),
                    );
                    if !subtitle.is_empty() {
                        ui.add(egui::Label::new(RichText::new(subtitle).size(12.5).color(MUTED)).wrap())
                            .on_hover_text(subtitle);
                    }
                });
            });
        });
    });
    ui.add_space(12.0);
}

/// LED cuadrado del color dado (sustituye a los iconos en cajitas).
pub fn icon_badge(ui: &mut Ui, _icon: &str, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size.min(14.0), size.min(14.0)), Sense::hover());
    led(ui.painter(), rect.center(), 4.0, color, true);
}

/// Punto de estado: encendido con un halo suave.
pub fn led(p: &egui::Painter, c: Pos2, half: f32, color: Color32, on: bool) {
    if on {
        p.circle_filled(c, half + 2.5, color.gamma_multiply(0.18));
        p.circle_filled(c, half, color);
    } else {
        p.circle_filled(c, half, SURFACE_3);
    }
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(MUTED)
}

pub fn small_muted(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).size(12.0).color(MUTED)
}

/// Titulo de seccion (encima de un grupo de tarjetas).
pub fn eyebrow(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).font(semibold(13.5)).color(Color32::from_rgb(0xC9, 0xCC, 0xD5)));
}

/// Convierte un pico lineal (0..1) a una escala de -60..0 dB (0..1).
pub fn level_to_norm(level: f32) -> f32 {
    if level <= 0.001 {
        return 0.0;
    }
    ((20.0 * level.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn meter_color(t: f32, base: Color32) -> Color32 {
    if t < 0.85 {
        base
    } else if t < 0.95 {
        YELLOW
    } else {
        RED
    }
}

/// Medidor horizontal liso (escala dB) en el color del acento.
pub fn meter(ui: &mut Ui, level: f32, size: Vec2) -> Response {
    meter_colored(ui, level, size, ACCENT)
}

/// Medidor horizontal liso en un color (amarillo/rojo cerca del maximo).
pub fn meter_colored(ui: &mut Ui, level: f32, size: Vec2, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    paint_hmeter(ui.painter(), rect, level, color);
    resp
}

pub fn paint_hmeter(p: &egui::Painter, rect: Rect, level: f32, color: Color32) {
    let r = CornerRadius::same((rect.height() / 2.0).min(255.0) as u8);
    p.rect_filled(rect, r, SURFACE_2);
    let n = level_to_norm(level);
    if n > 0.0 {
        let fill = Rect::from_min_size(rect.min, vec2((rect.width() * n).max(rect.height()), rect.height()));
        p.rect_filled(fill, r, meter_color(n, color));
    }
}

/// Fader vertical (0..max) con ranura, escala y tapa. Doble clic = `default`.
pub fn vfader(
    ui: &mut Ui,
    value: &mut f32,
    max: f32,
    default: f32,
    size: Vec2,
    color: Color32,
    enabled: bool,
) -> Response {
    let (rect, mut resp) =
        ui.allocate_exact_size(size, if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let track = Rect::from_center_size(rect.center(), vec2(4.0, rect.height() - 22.0));
    if enabled {
        if resp.double_clicked() {
            *value = default;
            resp.mark_changed();
        } else if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((track.bottom() - pos.y) / track.height()).clamp(0.0, 1.0);
                let nv = (t * max * 100.0).round() / 100.0;
                if (nv - *value).abs() > f32::EPSILON {
                    *value = nv;
                    resp.mark_changed();
                }
            }
        }
    }
    let t = (*value / max).clamp(0.0, 1.0);
    let y = track.bottom() - track.height() * t;
    let p = ui.painter();
    // Escala discreta: marcas cada 25 %.
    for i in 0..=4 {
        let ty = track.bottom() - track.height() * i as f32 / 4.0;
        p.line_segment([pos2(track.left() - 10.0, ty), pos2(track.left() - 5.0, ty)], Stroke::new(1.0, BORDER_HI));
        p.line_segment([pos2(track.right() + 5.0, ty), pos2(track.right() + 10.0, ty)], Stroke::new(1.0, BORDER_HI));
    }
    let col = if enabled { color } else { FAINT };
    let rail = Rect::from_center_size(track.center(), vec2(6.0, track.height()));
    p.rect_filled(rail, CornerRadius::same(3), SURFACE_2);
    // Relleno desde el valor por defecto (0 dB en el EQ) hasta el valor actual.
    let y0 = if default > 0.0 && default < max { track.bottom() - track.height() * default / max } else { track.bottom() };
    let (a, b) = if y < y0 { (y, y0) } else { (y0, y) };
    p.rect_filled(Rect::from_min_max(pos2(rail.left(), a), pos2(rail.right(), b)), CornerRadius::same(3), col.gamma_multiply(if enabled { 0.85 } else { 0.4 }));
    if default > 0.0 && default < max {
        p.line_segment([pos2(rail.left() - 3.0, y0), pos2(rail.right() + 3.0, y0)], Stroke::new(1.0, MUTED));
    }
    // Perilla.
    let hov = enabled && (resp.hovered() || resp.dragged());
    let knob = Rect::from_center_size(pos2(track.center().x, y), vec2(size.x.min(30.0), 16.0));
    p.rect_filled(knob, CornerRadius::same(8), if !enabled { SURFACE_3 } else if hov { Color32::WHITE } else { Color32::from_rgb(0xE8, 0xE9, 0xEE) });
    if enabled {
        resp.on_hover_cursor(CursorIcon::ResizeVertical)
    } else {
        resp
    }
}

/// LED de actividad (encendido si hay sonido).
pub fn activity_dot(ui: &mut Ui, level: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    led(ui.painter(), rect.center(), 3.0, color, level > 0.01);
}

/// Interruptor tipo pastilla.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    toggle_sized(ui, on, 1.0)
}

/// Interruptor a otra escala (1.0 = 42x24).
pub fn toggle_sized(ui: &mut Ui, on: &mut bool, scale: f32) -> Response {
    let size = vec2(42.0, 24.0) * scale;
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.14);
    let p = ui.painter();
    let off = if resp.hovered() { Color32::from_rgb(0x44, 0x48, 0x54) } else { Color32::from_rgb(0x3A, 0x3E, 0x48) };
    let half = size.y / 2.0;
    p.rect_filled(rect, CornerRadius::same(half as u8), lerp_color(off, ACCENT, t));
    let x = egui::lerp((rect.left() + half)..=(rect.right() - half), t);
    let knob = half - 2.0 * scale;
    p.circle_filled(pos2(x, rect.center().y + 1.0), knob, Color32::from_black_alpha(40));
    p.circle_filled(pos2(x, rect.center().y), knob, Color32::from_rgb(0xF4, 0xF5, 0xF8));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Fila con texto a la izquierda y un interruptor a la derecha.
pub fn toggle_row(ui: &mut Ui, label: &str, hint: &str, on: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed = toggle(ui, on).changed();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(RichText::new(label).color(TEXT)).wrap());
                    if !hint.is_empty() {
                        ui.add(egui::Label::new(small_muted(hint)).wrap());
                    }
                });
            });
        });
    });
    changed
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Control segmentado: grupo de opciones donde solo una esta elegida.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(SURFACE_2)
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                for (k, (v, label)) in options.iter().enumerate() {
                    let selected = *value == *v;
                    if key_button(ui, label, selected, k == 0, k + 1 == options.len()).clicked() && !selected {
                        *value = *v;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Opcion de un control segmentado.
fn key_button(ui: &mut Ui, label: &str, selected: bool, _first: bool, _last: bool) -> Response {
    let label = clean_label(label);
    let font = semibold(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 28.0), Sense::click());
    let hov = resp.hovered();
    let (bg, fg) = if selected {
        (Color32::from_rgb(0x44, 0x49, 0x57), TEXT)
    } else if hov {
        (SURFACE_3, TEXT)
    } else {
        (Color32::TRANSPARENT, MUTED)
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS - 2), bg);
    p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Opcion suelta (preajustes, etc.).
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let label = clean_label(label);
    let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(13.0), TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 30.0), Sense::click());
    let (bg, fg) = if selected {
        (ACCENT, ON_ACCENT)
    } else if resp.hovered() {
        (SURFACE_3, TEXT)
    } else {
        (SURFACE_2, MUTED)
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(15), bg);
    p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

#[allow(dead_code)]
pub fn chip_colored(ui: &mut Ui, label: &str, selected: bool, _color: Color32) -> Response {
    chip(ui, label, selected)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Record,
    Secondary,
    Danger,
    Ghost,
}

/// Boton con estilo propio.
pub fn button(ui: &mut Ui, text: &str, kind: Kind, enabled: bool) -> Response {
    button_sized(ui, text, kind, enabled, 34.0)
}

pub fn button_sized(ui: &mut Ui, text: &str, kind: Kind, enabled: bool, height: f32) -> Response {
    button_impl(ui, text, kind, enabled, height, 0.0)
}

fn button_impl(ui: &mut Ui, text: &str, kind: Kind, enabled: bool, height: f32, min_w: f32) -> Response {
    let text = clean_label(text);
    let font = semibold(13.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, TEXT);
    let pad = if galley.size().x < 16.0 { 18.0 } else { 26.0 };
    let size = vec2((galley.size().x + pad).max(min_w), height);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hov = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (bg, fg, stroke) = match kind {
        Kind::Primary => (if hov { ACCENT_HI } else { ACCENT }, ON_ACCENT, Stroke::NONE),
        Kind::Record => (if hov { CORAL_HI } else { CORAL }, ON_ACCENT, Stroke::NONE),
        Kind::Danger => (
            if hov { Color32::from_rgb(0x4A, 0x2A, 0x30) } else { RED_SOFT },
            RED,
            Stroke::NONE,
        ),
        Kind::Secondary => (if hov { SURFACE_3 } else { SURFACE_2 }, TEXT, Stroke::NONE),
        Kind::Ghost => (
            if hov { SURFACE_2 } else { Color32::TRANSPARENT },
            if hov { ACCENT_HI } else { ACCENT },
            Stroke::NONE,
        ),
    };
    let (bg, fg) = if enabled {
        (bg, fg)
    } else {
        (bg.gamma_multiply(0.35), fg.gamma_multiply(0.45))
    };
    let draw = if pressed { rect.translate(vec2(0.0, 1.0)) } else { rect };
    let p = ui.painter();
    p.rect_filled(draw, radius(), bg);
    if stroke != Stroke::NONE {
        p.rect_stroke(draw, radius(), stroke, StrokeKind::Inside);
    }
    p.galley_with_override_text_color(draw.center() - galley.size() / 2.0, galley, fg);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Etiqueta de estado: fondo suave del color y texto del color.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, _bg: Color32) -> Response {
    let text = clean_label(text).to_string();
    let galley = ui.painter().layout_no_wrap(text, semibold(11.5), fg);
    let size = vec2(galley.size().x + 16.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(11), lerp_color(SURFACE, fg, 0.16));
    p.galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

/// Deslizador horizontal que ocupa `width` puntos, con el valor en % al lado.
pub fn slider_pct(ui: &mut Ui, v: &mut f32, max: f32, width: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = (width - 62.0).max(60.0);
        changed = ui
            .add(egui::Slider::new(v, 0.0..=max).show_value(false))
            .changed();
        ui.label(RichText::new(format!("{:>3.0}%", *v * 100.0)).size(13.5).color(MUTED));
    });
    changed
}

/// Aviso: fondo suave del color, un punto y el texto.
pub fn notice(ui: &mut Ui, _icon: &str, text: &str, color: Color32) {
    Frame::new()
        .fill(lerp_color(SURFACE, color, 0.10))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin { left: 14, right: 14, top: 11, bottom: 11 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, color);
                ui.add(egui::Label::new(RichText::new(text).color(TEXT).size(13.0)).wrap());
            });
        });
}

/// Distribuye `n` elementos en una cuadricula que se adapta al ancho disponible.
pub fn responsive_grid(
    ui: &mut Ui,
    n: usize,
    min_w: f32,
    gap: f32,
    mut item: impl FnMut(&mut Ui, usize),
) {
    let avail = ui.available_width();
    let cols = (((avail + gap) / (min_w + gap)).floor() as usize).clamp(1, n.max(1));
    let w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let mut i = 0;
    while i < n {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for _ in 0..cols {
                if i >= n {
                    break;
                }
                ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(w);
                    item(ui, i);
                });
                i += 1;
            }
        });
        if i < n {
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
    }
}

/// Texto centrado dentro de un rectangulo.
pub fn centered_text(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

/// Arco de progreso circular (0..1) empezando arriba, en sentido horario.
#[allow(dead_code)]
pub fn ring(p: &egui::Painter, center: Pos2, radius: f32, frac: f32, width: f32, color: Color32) {
    p.circle_stroke(center, radius, Stroke::new(width, SURFACE_3));
    let frac = frac.clamp(0.0, 1.0);
    if frac <= 0.0 {
        return;
    }
    let n = (64.0 * frac).ceil().max(2.0) as usize;
    let start = -std::f32::consts::FRAC_PI_2;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = start + std::f32::consts::TAU * frac * i as f32 / n as f32;
            center + vec2(a.cos(), a.sin()) * radius
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(width, color)));
}

/// Casilla cuadrada.
pub fn checkbox(ui: &mut Ui, on: bool, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let r = CornerRadius::same(5);
    if on {
        p.rect_filled(rect, r, if enabled { ACCENT } else { ACCENT.gamma_multiply(0.45) });
        let c = rect.center();
        p.add(Shape::line(
            vec![c + vec2(-4.5, 0.0), c + vec2(-1.5, 3.0), c + vec2(4.5, -3.5)],
            Stroke::new(2.0, ON_ACCENT),
        ));
    } else {
        p.rect_filled(rect, r, if resp.hovered() { SURFACE_3 } else { SURFACE_2 });
        p.rect_stroke(rect, r, Stroke::new(1.0, BORDER_HI), StrokeKind::Inside);
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Icono de dispositivo dibujado con lineas (audifonos, bocina, pantalla, cable, micro).
pub fn device_glyph(p: &egui::Painter, rect: Rect, kind: DevKind, color: Color32) {
    let s = Stroke::new(1.6, color);
    let c = rect.center();
    let u = rect.width().min(rect.height()) / 20.0;
    match kind {
        DevKind::Headphones => {
            // Arco de diadema + dos copas.
            let n = 18;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / n as f32);
                    c + vec2(a.cos() * 7.0 * u, a.sin() * 7.0 * u + 1.0 * u)
                })
                .collect();
            p.add(Shape::line(pts, s));
            for x in [-7.0, 7.0] {
                let cup = Rect::from_center_size(c + vec2(x * u, 4.0 * u), vec2(3.6 * u, 6.0 * u));
                p.rect_filled(cup, CornerRadius::same(1), color);
            }
        }
        DevKind::Speakers => {
            // Cono + dos ondas.
            let body = [
                c + vec2(-8.0 * u, -2.5 * u),
                c + vec2(-4.5 * u, -2.5 * u),
                c + vec2(0.0, -6.5 * u),
                c + vec2(0.0, 6.5 * u),
                c + vec2(-4.5 * u, 2.5 * u),
                c + vec2(-8.0 * u, 2.5 * u),
            ];
            p.add(Shape::closed_line(body.to_vec(), s));
            for (r, k) in [(4.0, 0.9), (7.5, 0.6)] {
                let pts: Vec<Pos2> = (0..=10)
                    .map(|i| {
                        let a = -0.8 + 1.6 * i as f32 / 10.0;
                        c + vec2(1.0 * u + a.cos() * r * u, a.sin() * r * u)
                    })
                    .collect();
                p.add(Shape::line(pts, Stroke::new(1.6, color.gamma_multiply(k))));
            }
        }
        DevKind::Display => {
            let scr = Rect::from_center_size(c + vec2(0.0, -1.5 * u), vec2(16.0 * u, 10.0 * u));
            p.rect_stroke(scr, CornerRadius::same(1), s, StrokeKind::Middle);
            p.line_segment([c + vec2(-4.0 * u, 6.5 * u), c + vec2(4.0 * u, 6.5 * u)], s);
            p.line_segment([c + vec2(0.0, 3.5 * u), c + vec2(0.0, 6.5 * u)], s);
        }
        DevKind::Virtual => {
            // Kyfa senoidal dentro de un marco: un "cable" de software.
            let box_ = Rect::from_center_size(c, vec2(16.0 * u, 12.0 * u));
            p.rect_stroke(box_, CornerRadius::same(1), Stroke::new(1.2, color.gamma_multiply(0.6)), StrokeKind::Middle);
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    pos2(box_.left() + 2.0 * u + t * 12.0 * u, c.y + (t * std::f32::consts::TAU).sin() * 3.0 * u)
                })
                .collect();
            p.add(Shape::line(pts, s));
        }
        DevKind::Mic => {
            let cap = Rect::from_center_size(c + vec2(0.0, -3.0 * u), vec2(6.0 * u, 10.0 * u));
            p.rect_stroke(cap, CornerRadius::same((3.0 * u) as u8), s, StrokeKind::Middle);
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 12.0;
                    c + vec2(a.cos() * 5.5 * u, a.sin() * 5.0 * u - 1.0 * u)
                })
                .collect();
            p.add(Shape::line(pts, s));
            p.line_segment([c + vec2(0.0, 4.0 * u), c + vec2(0.0, 7.5 * u)], s);
        }
    }
}

/// Simbolo de Kyfa: tres barras de nivel y la «K». Geometria en unidades del
/// alto del simbolo (la misma que usa packaging/make_icons.py).
const LOGO_W: f32 = 1.227;
const LOGO_BAR_W: f32 = 0.12;
const LOGO_BARS: [(f32, f32, f32); 3] = [(0.060, 0.335, 0.661), (0.285, 0.172, 0.824), (0.502, 0.0, 1.0)];
/// La «K» es concava: se dibuja en dos mitades convexas.
const LOGO_K_TOP: [(f32, f32); 5] = [(0.648, 0.335), (0.940, 0.039), (1.227, 0.039), (0.841, 0.494), (0.648, 0.494)];
const LOGO_K_BOT: [(f32, f32); 5] = [(0.648, 0.490), (0.844, 0.490), (1.227, 0.944), (0.948, 0.944), (0.648, 0.644)];
const LOGO_BAR: Color32 = Color32::from_rgb(0x7D, 0x71, 0xFA);
const LOGO_K: Color32 = Color32::from_rgb(0xE8, 0xE6, 0xFD);

/// Logotipo (solo el simbolo), centrado y ajustado a `rect`.
pub fn logo(p: &egui::Painter, rect: Rect) {
    let unit = (rect.width() / LOGO_W).min(rect.height());
    let origin = rect.center() - vec2(LOGO_W * unit, unit) / 2.0;
    let at = |(x, y): (f32, f32)| origin + vec2(x * unit, y * unit);
    for (cx, top, bot) in LOGO_BARS {
        let r = Rect::from_min_max(at((cx - LOGO_BAR_W / 2.0, top)), at((cx + LOGO_BAR_W / 2.0, bot)));
        p.rect_filled(r, CornerRadius::same((r.width() / 2.0) as u8), LOGO_BAR);
    }
    for half in [&LOGO_K_TOP, &LOGO_K_BOT] {
        p.add(Shape::convex_polygon(half.iter().map(|&q| at(q)).collect(), LOGO_K, Stroke::NONE));
    }
}

/// Icono de la app: cuadro oscuro con borde violeta y el simbolo.
pub fn app_icon(p: &egui::Painter, rect: Rect) {
    let side = rect.width().min(rect.height());
    let sq = Rect::from_center_size(rect.center(), vec2(side, side));
    let radius = CornerRadius::same((side * 0.235) as u8);
    p.rect_filled(sq, radius, Color32::from_rgb(0x17, 0x15, 0x2C));
    p.rect_stroke(sq, radius, Stroke::new((side * 0.02).max(1.0), Color32::from_rgb(0x6A, 0x5E, 0xE0)), egui::StrokeKind::Inside);
    logo(p, Rect::from_center_size(sq.center(), vec2(side * 0.56, side * 0.56)));
}

pub fn fmt_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    }
}

pub fn fmt_ago(t: std::time::SystemTime) -> String {
    let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=59 => "hace un momento".into(),
        60..=3599 => format!("hace {} min", s / 60),
        3600..=86_399 => format!("hace {} h", s / 3600),
        _ => format!("hace {} d", s / 86_400),
    }
}

/// Nombre corto de un dispositivo: "Sonar - Chat" en vez de
/// "SteelSeries Sonar - Chat (SteelSeries Sonar Virtual Audio Device)".
pub fn short_device(name: &str) -> String {
    let base = match name.find(" (") {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    };
    base.trim_start_matches("SteelSeries ").to_string()
}

/// Detalle de un dispositivo (lo que va entre parentesis).
pub fn device_detail(name: &str) -> String {
    match (name.find(" ("), name.rfind(')')) {
        (Some(a), Some(b)) if b > a + 2 => name[a + 2..b].to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombres_cortos_de_dispositivo() {
        let n = "SteelSeries Sonar - Chat (SteelSeries Sonar Virtual Audio Device)";
        assert_eq!(short_device(n), "Sonar - Chat");
        assert_eq!(device_detail(n), "SteelSeries Sonar Virtual Audio Device");
        assert_eq!(short_device("Speakers"), "Speakers");
        assert_eq!(device_detail("Speakers"), "");
    }

    #[test]
    fn rotulos_sin_emoji() {
        assert_eq!(clean_label("💾  Guardar clip"), "Guardar clip");
        assert_eq!(clean_label("⏺  Iniciar buffer"), "Iniciar buffer");
        assert_eq!(clean_label("📁"), "📁");
        assert_eq!(clean_label("Fuentes  →"), "Fuentes  →");
        assert_eq!(clean_label("15 s"), "15 s");
    }
}
