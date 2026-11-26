//! Avisos: cambios de audio, clips guardados y errores en su propia seccion,
//! en lugar de ventanitas encima de la pantalla.

use super::theme::*;
use super::widgets::*;
use super::App;
use crate::core::{Level, LogEntry};
use eframe::egui::{self, pos2, Align, CornerRadius, Frame, Layout, Margin, Rect, RichText, Stroke, Ui};

/// "hace 5 s", "hace 3 min"...
fn ago(e: &LogEntry) -> String {
    let s = e.at.elapsed().as_secs();
    match s {
        0..=4 => "ahora".into(),
        5..=59 => format!("hace {s} s"),
        60..=3599 => format!("hace {} min", s / 60),
        _ => format!("hace {} h", s / 3600),
    }
}

fn tag(level: Level) -> (&'static str, egui::Color32) {
    match level {
        Level::Ok => ("LISTO", GREEN),
        Level::Info => ("INFO", MUTED),
        Level::Warn => ("AVISO", YELLOW),
        Level::Err => ("ERROR", RED),
    }
}

impl App {
    /// Cuenta los avisos sin leer (y si alguno es un error); al estar en la
    /// seccion, todo queda leido.
    pub(super) fn sync_unread(&mut self, log: &[LogEntry]) {
        let next = log.last().map(|e| e.id + 1).unwrap_or(0);
        if self.page == super::Page::Activity {
            self.seen_log = next;
        }
        // Solo cuentan los avisos que importan (errores, advertencias y clips
        // guardados), no cada confirmacion como "Clips activados".
        let unread = log.iter().filter(|e| {
            e.id >= self.seen_log
                && e.id >= self.cleared_log
                && (matches!(e.level, Level::Err | Level::Warn) || e.path.is_some())
        });
        self.unread = unread.clone().count();
        self.unread_err = unread.clone().any(|e| matches!(e.level, Level::Err | Level::Warn));
    }

    pub(super) fn page_activity(&mut self, ui: &mut Ui, log: &[LogEntry]) {
        let list: Vec<&LogEntry> = log.iter().rev().filter(|e| e.id >= self.cleared_log).collect();
        card(ui, |ui| {
            card_header(ui, "", "Avisos", "Lo último que pasó, del más nuevo al más viejo", |ui| {
                if !list.is_empty() && button_sized(ui, "Limpiar", Kind::Ghost, true, 28.0).clicked() {
                    self.cleared_log = log.last().map(|e| e.id + 1).unwrap_or(0);
                }
            });
            if list.is_empty() {
                ui.add_space(6.0);
                ui.label(muted("No hay avisos."));
                return;
            }
            for e in list {
                let (t, color) = tag(e.level);
                let resp = Frame::new()
                    .fill(SURFACE_2)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(RADIUS))
                    .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t).font(semibold(11.0)).color(color).extra_letter_spacing(1.3));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(small_muted(ago(e)));
                            });
                        });
                        ui.add(egui::Label::new(RichText::new(&e.msg).color(TEXT).size(13.5)).wrap());
                        if let Some(p) = &e.path {
                            ui.horizontal(|ui| {
                                if button_sized(ui, "Ver clip", Kind::Primary, true, 28.0).clicked() {
                                    crate::core::open_path(p);
                                }
                                if button_sized(ui, "Mostrar en carpeta", Kind::Secondary, true, 28.0).clicked() {
                                    crate::core::reveal_path(p);
                                }
                            });
                        }
                    });
                let r = resp.response.rect;
                ui.painter().rect_filled(
                    Rect::from_min_max(r.min, pos2(r.min.x + 3.0, r.max.y)),
                    CornerRadius { nw: RADIUS, sw: RADIUS, ne: 0, se: 0 },
                    color,
                );
                ui.add_space(6.0);
            }
        });
        // Para que "hace N s" avance.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }
}
