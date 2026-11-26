//! Configuracion: opciones generales, audio, atajos y clips. Al final, el
//! nombre, la version y la firma discreta "by MAV".

use super::pages::GAP;
use super::theme::*;
use super::widgets::*;
use super::App;
use crate::config::Config;
use eframe::egui::{self, vec2, RichText, Sense, Ui};

impl App {
    pub(super) fn page_settings(&mut self, ui: &mut Ui, cfg: &mut Config) {
        // Columna centrada, como los ajustes de un sistema.
        let w = ui.available_width().min(760.0);
        let pad = ((ui.available_width() - w) / 2.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = GAP;

                card(ui, |ui| {
                    card_header(ui, "", "Audio", "Cómo trabaja Kyfa con tus dispositivos", |_| {});
                    toggle_row(
                        ui,
                        "Transmisión sin eco",
                        "Kyfa usa tus audífonos o bocina en exclusiva, así Discord y OBS no graban el audio dos veces",
                        &mut cfg.engine.exclusive,
                    );
                    ui.add_space(4.0);
                    toggle_row(
                        ui,
                        "Tu voz en los clips",
                        "Tu micrófono se mezcla con el audio de cada clip",
                        &mut cfg.mic.clip_audio,
                    );
                });

                self.hotkeys_card(ui, cfg);
                self.storage_card(ui, cfg);

                // Firma: nombre, version y "by MAV" (discreto, al final).
                ui.add_space(14.0);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                    ui.painter().rect_filled(r, egui::CornerRadius::same(12), SURFACE);
                    logo(ui.painter(), r.shrink(9.0), ACCENT);
                    ui.add_space(2.0);
                    ui.label(RichText::new("Kyfa").font(semibold(14.0)).color(TEXT));
                    ui.label(RichText::new(format!("Versión {}", env!("CARGO_PKG_VERSION"))).size(12.0).color(MUTED));
                    ui.add_space(8.0);
                    ui.label(RichText::new("by MAV").size(11.0).color(FAINT).extra_letter_spacing(1.6));
                });
            });
        });
    }
}
