//! Pagina "Audio del clip": que se graba en los clips.
//!
//! Dos modos:
//! - Dispositivos: todo lo que suena por las salidas elegidas ("Automatico"
//!   detecta SteelSeries Sonar y graba todos sus canales).
//! - Programas: por categoria ("apartados") y con reglas por programa
//!   (Auto / Siempre / Nunca), usando process loopback.

use super::pages::{category_icon, group_apps, AppRow, GAP};
use super::theme::*;
use super::widgets::*;
use super::{App, Page};
use crate::config::{AppRule, ClipAudioSource, Config};
use crate::core::ClipStatus;
use crate::model::{auto_outputs, Snapshot};
use eframe::egui::{
    self, vec2, Align, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, Sense, Stroke,
    StrokeKind, Ui,
};
use std::time::Duration;

impl App {
    pub(super) fn page_sources(
        &mut self,
        ui: &mut Ui,
        cfg: &mut Config,
        snap: &Snapshot,
        st: &ClipStatus,
        dt: f32,
    ) {
        self.live_card(ui, cfg, snap, st, dt);
        ui.add_space(GAP);

        eyebrow(ui, "¿Qué quieres grabar?");
        responsive_grid(ui, 2, 300.0, 12.0, |ui, i| {
            let (mode, icon, title, desc) = if i == 0 {
                (
                    ClipAudioSource::System,
                    "🎧",
                    "Dispositivos de salida",
                    "Todo lo que suena por las salidas que elijas. Lo más sencillo y confiable.",
                )
            } else {
                (
                    ClipAudioSource::Categories,
                    "🎮",
                    "Programas y categorías",
                    "Solo los programas o apartados que elijas (p. ej. el juego y Discord, sin la música).",
                )
            };
            if mode_card(ui, cfg.clip.audio_source == mode, icon, title, desc) {
                cfg.clip.audio_source = mode;
            }
        });
        ui.add_space(GAP);

        match cfg.clip.audio_source {
            ClipAudioSource::System => self.devices_card(ui, cfg, snap, dt),
            ClipAudioSource::Categories => {
                self.categories_card(ui, cfg, snap);
                ui.add_space(GAP);
                self.apps_card(ui, cfg, snap, dt);
            }
        }
        ui.add_space(GAP);
        self.mic_source_card(ui, cfg, snap, dt);
    }

    /// Medidor de lo que entra al clip + diagnostico.
    fn live_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, st: &ClipStatus, dt: f32) {
        let mix = self.level("mix", st.mix_peak, dt);
        card_tinted(ui, Some(if st.recording { CORAL } else { FAINT }), |ui| {
            ui.horizontal(|ui| {
                icon_badge(ui, "🔊", if st.recording { CORAL } else { FAINT }, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let title = if st.recording {
                        format!(
                            "Grabando {} fuente{} de audio",
                            st.audio_sources,
                            if st.audio_sources == 1 { "" } else { "s" }
                        )
                    } else {
                        "Los clips están desactivados".to_string()
                    };
                    ui.label(RichText::new(title).font(semibold(16.0)).color(TEXT));
                    ui.add(
                        egui::Label::new(muted(if st.recording {
                            "Este medidor es exactamente lo que se escuchará en el clip."
                        } else {
                            "Activa los clips para ver aquí lo que entraría en cada clip. Los cambios se aplican al instante."
                        }))
                        .wrap(),
                    );
                });
            });
            ui.add_space(6.0);
            meter(ui, mix, vec2(ui.available_width(), 12.0));

            if st.recording {
                // Mudo un rato mientras hay sonido en alguna salida que no se graba.
                let silent = self
                    .last_sound
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(6));
                let wanted = recorded_outputs(cfg, snap);
                let loud_elsewhere = snap
                    .outputs
                    .iter()
                    .filter(|d| d.peak > 0.02 && !wanted.contains(&d.id))
                    .max_by(|a, b| a.peak.total_cmp(&b.peak));
                if silent {
                    if let (Some(d), ClipAudioSource::System) = (loud_elsewhere, cfg.clip.audio_source) {
                        ui.add_space(6.0);
                        let id = d.id.clone();
                        notice(
                            ui,
                            "⚠",
                            &format!("Hay sonido en «{}», pero no entra al clip.", short_device(&d.name)),
                            YELLOW,
                        );
                        if button_sized(ui, &format!("＋ Grabar también «{}»", short_device(&d.name)), Kind::Primary, true, 30.0).clicked() {
                            if cfg.clip.devices.is_empty() {
                                cfg.clip.devices = auto_outputs(&snap.outputs);
                            }
                            cfg.clip.devices.push(id);
                        }
                    } else if st.audio_sources == 0 {
                        ui.add_space(6.0);
                        notice(ui, "⚠", "No hay ninguna fuente seleccionada: el clip saldría mudo.", YELLOW);
                    }
                }
            } else if !self.core.clips_on() && button_sized(ui, "Activar clips", Kind::Primary, true, 32.0).clicked() {
                cfg.clip.auto_start = true;
                self.commit(cfg);
                self.core.set_clips(true);
            }
        });
    }

    fn devices_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        let levels: Vec<f32> = snap
            .outputs
            .iter()
            .map(|d| self.level(&format!("out-{}", d.id), d.peak, dt))
            .collect();
        let has_sonar = snap.outputs.iter().any(|d| d.name.to_lowercase().contains("sonar"));
        card(ui, |ui| {
            card_header(ui, "🎧", "Dispositivos que se graban", "Marca las salidas cuyo audio quieres en el clip", |_| {});

            let mut auto = cfg.clip.devices.is_empty();
            let hint = if has_sonar {
                "Detectamos SteelSeries Sonar: se graban todos sus canales (Gaming, Chat, Media y Aux), así entra el juego, Discord y lo demás."
            } else {
                "Graba el dispositivo predeterminado de Windows y lo sigue si lo cambias."
            };
            if toggle_row(ui, "Automático (recomendado)", hint, &mut auto) {
                cfg.clip.devices = if auto { Vec::new() } else { auto_outputs(&snap.outputs) };
            }
            ui.add_space(6.0);

            let chosen = recorded_outputs(cfg, snap);
            for (k, d) in snap.outputs.iter().enumerate() {
                let on = chosen.contains(&d.id);
                let mut clicked = false;
                Frame::new()
                    .fill(if on { ACCENT_SOFT.gamma_multiply(0.7) } else { SURFACE_2 })
                    .stroke(Stroke::new(1.0, if on { ACCENT.gamma_multiply(0.3) } else { BORDER }))
                    .corner_radius(CornerRadius::same(RADIUS))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            clicked = checkbox(ui, on, true).clicked();
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                meter(ui, levels[k], vec2(if ui.available_width() > 360.0 { 110.0 } else { 54.0 }, 6.0));
                                if d.is_default {
                                    pill(ui, "Predeterminado", ACCENT_HI, ACCENT_SOFT);
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(short_device(&d.name))
                                                    .size(13.5)
                                                    .color(if on { TEXT } else { MUTED }),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&d.name);
                                        let det = device_detail(&d.name);
                                        if !det.is_empty() {
                                            ui.add(egui::Label::new(small_muted(det)).truncate());
                                        }
                                    });
                                });
                            });
                        });
                    });
                if clicked {
                    if cfg.clip.devices.is_empty() {
                        cfg.clip.devices = chosen.clone();
                    }
                    if on {
                        cfg.clip.devices.retain(|x| x != &d.id);
                    } else {
                        cfg.clip.devices.push(d.id.clone());
                    }
                    // Si se desmarca todo, la lista vacia equivale a "Automatico"
                    // (nunca queda un clip sin audio).
                }
                ui.add_space(-2.0);
            }
            if snap.outputs.is_empty() {
                ui.label(muted("Buscando dispositivos…"));
            }

            // Mezclar canales de Sonar con los audifonos reales duplica el audio.
            let picked: Vec<_> = snap.outputs.iter().filter(|d| chosen.contains(&d.id)).collect();
            if has_sonar && picked.iter().any(|d| d.is_virtual) && picked.iter().any(|d| !d.is_virtual) {
                ui.add_space(8.0);
                notice(
                    ui,
                    "ℹ",
                    "Marcaste canales de Sonar y también un dispositivo físico: Sonar ya envía su mezcla a tus audífonos, así que el sonido podría oírse doble (con eco) en el clip.",
                    ACCENT_HI,
                );
            }
            ui.add_space(10.0);
            eyebrow(ui, "Volumen de estas salidas en el clip");
            slider_pct(ui, &mut cfg.clip.system_gain, 2.0, ui.available_width());
        });
    }

    fn categories_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot) {
        let n = cfg.categories.len();
        let counts: Vec<usize> = (0..=n)
            .map(|i| snap.sessions.iter().filter(|s| s.category == i && !s.router && s.pid != 0).count())
            .collect();
        card(ui, |ui| {
            card_header(ui, "📁", "Apartados", "Activa las categorías que entran al clip", |_| {});
            responsive_grid(ui, n + 1, 250.0, 10.0, |ui, i| {
                let color = cat_color(i, n);
                let c = if i == n { &mut cfg.others } else { &mut cfg.categories[i] };
                Frame::new()
                    .fill(if c.clip_audio { color.gamma_multiply(0.08) } else { SURFACE_2 })
                    .stroke(Stroke::new(1.0, if c.clip_audio { color.gamma_multiply(0.35) } else { BORDER }))
                    .corner_radius(CornerRadius::same(RADIUS))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            icon_badge(ui, category_icon(&c.name), if c.clip_audio { color } else { FAINT }, 32.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(RichText::new(&c.name).font(semibold(14.5)).color(TEXT));
                                ui.label(small_muted(format!("{} programas ahora", counts[i])));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                toggle(ui, &mut c.clip_audio);
                            });
                        });
                        ui.add_enabled_ui(c.clip_audio, |ui| {
                            slider_pct(ui, &mut c.clip_gain, 2.0, ui.available_width());
                        });
                    });
            });
        });
    }

    fn apps_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        let n = cfg.categories.len();
        let apps: Vec<AppRow> = group_apps(&snap.sessions)
            .into_iter()
            .filter(|a| !a.system)
            .collect();
        let levels: Vec<f32> = apps
            .iter()
            .map(|a| self.level(&format!("app-{}", a.key), a.peak, dt))
            .collect();
        card(ui, |ui| {
            card_header(
                ui,
                "🎮",
                "Programas",
                "«Auto» sigue a su categoría; «Sí» o «No» lo fija para ese programa",
                |_| {},
            );
            if apps.is_empty() {
                ui.label(muted("Ningún programa ha abierto audio todavía. Abre el juego o la app y aparecerá aquí."));
            }
            let narrow = ui.available_width() < 600.0;
            for (k, a) in apps.iter().enumerate() {
                let color = cat_color(a.category, n);
                let included = cfg.clip_includes(&a.key, a.category, a.router);
                Frame::new()
                    .fill(if included { SURFACE_2 } else { SURFACE_2.gamma_multiply(0.55) })
                    .stroke(Stroke::new(1.0, if included { GREEN.gamma_multiply(0.25) } else { BORDER }))
                    .corner_radius(CornerRadius::same(RADIUS))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            activity_dot(ui, if a.active { levels[k] } else { 0.0 }, color);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !narrow {
                                    rule_control(ui, cfg, &a.key);
                                }
                                if included {
                                    pill(ui, "● En el clip", GREEN, GREEN.gamma_multiply(0.14));
                                } else {
                                    pill(ui, "Fuera", FAINT, SURFACE_3);
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&a.name).size(13.5).color(if a.active { TEXT } else { MUTED }),
                                            )
                                            .truncate(),
                                        );
                                        let cat_name = &cfg.cat(a.category).name;
                                        let sub = if a.router {
                                            "Enrutador: grabarlo incluye a todos los programas que pasan por él".to_string()
                                        } else {
                                            format!("{cat_name} · {}", a.devices.join(" · "))
                                        };
                                        ui.add(egui::Label::new(small_muted(sub)).truncate());
                                    });
                                });
                            });
                        });
                        if narrow {
                            rule_control(ui, cfg, &a.key);
                        }
                    });
                ui.add_space(-2.0);
            }

            // Reglas de programas que no estan abiertos ahora.
            let running: Vec<&str> = apps.iter().map(|a| a.key.as_str()).collect();
            let saved: Vec<(String, AppRule)> = cfg
                .clip
                .include_apps
                .iter()
                .map(|k| (k.clone(), AppRule::Always))
                .chain(cfg.clip.exclude_apps.iter().map(|k| (k.clone(), AppRule::Never)))
                .filter(|(k, _)| !running.contains(&k.as_str()))
                .collect();
            if !saved.is_empty() {
                ui.add_space(10.0);
                eyebrow(ui, "Reglas guardadas (programas cerrados)");
                ui.horizontal_wrapped(|ui| {
                    for (key, rule) in saved {
                        let txt = match rule {
                            AppRule::Always => format!("✔ siempre: {key}"),
                            _ => format!("✖ nunca: {key}"),
                        };
                        if button_sized(ui, &format!("{txt}   ✕"), Kind::Secondary, true, 28.0)
                            .on_hover_text("Quitar la regla (vuelve a «Auto»)")
                            .clicked()
                        {
                            cfg.clip.set_app_rule(&key, AppRule::Auto);
                        }
                    }
                });
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(small_muted(
                    "Se graba cada programa aunque suene por otro dispositivo (Sonar Chat, Media…). Requiere Windows 10 21H2 o Windows 11.",
                ))
                .wrap(),
            );
        });
    }

    fn mic_source_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        let lvl = self.level("mic", snap.mic_peak, dt);
        card(ui, |ui| {
            card_header(
                ui,
                "🎤",
                "Micrófono",
                if snap.mic_ok { &snap.mic_name } else { "No se detecta un micrófono" },
                |ui| {
                    toggle(ui, &mut cfg.mic.clip_audio).on_hover_text("Incluir tu voz en el clip");
                },
            );
            ui.add_enabled_ui(cfg.mic.clip_audio, |ui| {
                meter(ui, if cfg.mic.muted { 0.0 } else { lvl }, vec2(ui.available_width(), 6.0));
                slider_pct(ui, &mut cfg.mic.clip_gain, 2.0, ui.available_width());
            });
            ui.horizontal_wrapped(|ui| {
                if cfg.mic.muted {
                    pill(ui, "Silenciado: no se escuchará", RED, RED_SOFT);
                }
                if button_sized(ui, "Cambiar micrófono  →", Kind::Ghost, true, 28.0).clicked() {
                    self.page = Page::Devices;
                }
            });
        });
    }
}

/// Selector Auto / Si / No de un programa.
fn rule_control(ui: &mut Ui, cfg: &mut Config, key: &str) {
    let mut rule = cfg.clip.app_rule(key);
    if segmented(
        ui,
        &mut rule,
        &[(AppRule::Auto, "Auto"), (AppRule::Always, "Sí"), (AppRule::Never, "No")],
    ) {
        cfg.clip.set_app_rule(key, rule);
    }
}

/// Ids de salida que se graban ahora en modo dispositivos.
fn recorded_outputs(cfg: &Config, snap: &Snapshot) -> Vec<String> {
    if cfg.clip.audio_source != ClipAudioSource::System {
        return Vec::new();
    }
    let present: Vec<String> = cfg
        .clip
        .devices
        .iter()
        .filter(|id| snap.outputs.iter().any(|d| &d.id == *id))
        .cloned()
        .collect();
    if present.is_empty() {
        auto_outputs(&snap.outputs)
    } else {
        present
    }
}

/// Tarjeta grande seleccionable para elegir el modo.
fn mode_card(ui: &mut Ui, selected: bool, icon: &str, title: &str, desc: &str) -> bool {
    let resp = Frame::new()
        .fill(if selected { ACCENT_SOFT } else { SURFACE })
        .stroke(Stroke::new(if selected { 1.5 } else { 1.0 }, if selected { ACCENT } else { BORDER }))
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icon_badge(ui, icon, if selected { ACCENT_HI } else { MUTED }, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).font(semibold(15.5)).color(TEXT));
                        if selected {
                            pill(ui, "Activo", ACCENT_HI, ACCENT_SOFT);
                        }
                    });
                    ui.add(egui::Label::new(small_muted(desc)).wrap());
                });
            });
        })
        .response;
    let r = ui.interact(resp.rect, resp.id.with("mode"), Sense::click());
    if r.hovered() && !selected {
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(RADIUS),
            Stroke::new(1.0, BORDER_HI),
            StrokeKind::Inside,
        );
    }
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
