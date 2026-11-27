//! Paginas: Mezcla, Microfono, Ecualizador y Clips.

use super::theme::*;
use super::widgets::*;
use super::{pulse, App, HotkeyField, Page};
use crate::clips::{resolve_encoder, Vendor};
use crate::config::{Config, EqCfg, HotkeyCfg, EQ_FREQS};
use crate::core::ClipStatus;
use crate::hotkey_parse;
use crate::model::{app_key, SessionInfo, Snapshot};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout,
    Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
};

pub(super) const GAP: f32 = 16.0;

pub(super) fn category_icon(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.contains("discord") || n.contains("chat") || n.contains("voz") {
        "💬"
    } else if n.contains("juego") || n.contains("game") {
        "🎮"
    } else if n.contains("music") || n.contains("músic") {
        "🎵"
    } else if n.contains("otro") {
        "📦"
    } else {
        "🔊"
    }
}

/// Programa unico (varias sesiones del mismo .exe se agrupan).
pub(super) struct AppRow {
    pub key: String,
    pub name: String,
    pub category: usize,
    pub peak: f32,
    pub active: bool,
    pub router: bool,
    pub devices: Vec<String>,
    pub system: bool,
}

pub(super) fn group_apps(sessions: &[SessionInfo]) -> Vec<AppRow> {
    let mut rows: Vec<AppRow> = Vec::new();
    for s in sessions {
        let key = if s.pid == 0 { "#system".to_string() } else { app_key(&s.exe) };
        let dev = short_device(&s.device);
        match rows.iter_mut().find(|r| r.key == key) {
            Some(r) => {
                r.peak = r.peak.max(s.peak);
                r.active |= s.active;
                if !r.devices.contains(&dev) {
                    r.devices.push(dev);
                }
            }
            None => rows.push(AppRow {
                name: s.exe.trim_end_matches(".exe").trim_end_matches(".EXE").to_string(),
                category: s.category,
                peak: s.peak,
                active: s.active,
                router: s.router,
                devices: vec![dev],
                system: s.pid == 0,
                key,
            }),
        }
    }
    // Primero los que suenan; luego por nombre.
    rows.sort_by(|a, b| b.active.cmp(&a.active).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    rows
}

impl App {
    // ------------------------------------------------------------------ Mezcla

    pub(super) fn page_mixer(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        if let Some(e) = &snap.error {
            notice(ui, "", e, YELLOW);
            ui.add_space(10.0);
        }
        if let Some(e) = &snap.route_error {
            notice(ui, "", &format!("No se pudo mandar {e}"), YELLOW);
            ui.add_space(10.0);
        }
        // Ventana ancha: Actividad a la derecha, como una columna fija.
        let avail = ui.available_width();
        if avail >= 980.0 {
            let side = 300.0;
            let gap = 22.0;
            let main_w = avail - side - gap;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(vec2(main_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(main_w);
                    self.mixer_main(ui, cfg, snap, dt);
                });
                ui.allocate_ui_with_layout(vec2(side, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(side);
                    self.activity_side(ui, cfg);
                });
            });
        } else {
            self.mixer_main(ui, cfg, snap, dt);
            ui.add_space(GAP);
            self.activity_side(ui, cfg);
        }
    }

    fn mixer_main(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        self.output_card(ui, cfg, snap);
        ui.add_space(GAP + 6.0);

        let n = cfg.categories.len();
        if self.pattern_text.len() != n {
            self.pattern_text = cfg.categories.iter().map(|c| c.patterns.join(", ")).collect();
        }
        let peaks: Vec<f32> = (0..=n)
            .map(|i| self.level(&format!("cat{i}"), snap.cat_peaks.get(i).copied().unwrap_or(0.0), dt))
            .collect();
        let apps = group_apps(&snap.sessions);
        let app_levels: Vec<f32> = apps
            .iter()
            .map(|a| self.level(&format!("app-{}", a.key), a.peak, dt))
            .collect();
        let routes = self.route_choices(cfg, snap);

        eyebrow(ui, "Canales");
        ui.add_space(2.0);
        responsive_grid(ui, n + 1, 290.0, 12.0, |ui, i| {
            self.channel_card(ui, cfg, i, peaks[i], &apps, &routes);
        });
        ui.add_space(4.0);
        ui.label(small_muted("Cambia la categoría de un programa abajo, en «Programas con audio»."));

        ui.add_space(GAP);
        self.programs_card(ui, cfg, &apps, &app_levels);
    }

    /// "Ahora suena por": salida actual, cambiarla y volumen general.
    fn output_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot) {
        let cur = self.current_output(snap);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(14), SURFACE_2);
                let kind = cur
                    .as_ref()
                    .map(|(_, n)| crate::model::device_kind(n, false))
                    .unwrap_or(crate::model::DevKind::Speakers);
                device_glyph(ui.painter(), r.shrink(13.0), kind, ACCENT_HI);
                ui.add_space(4.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, "Cambiar", Kind::Secondary, true, 34.0).clicked() {
                        self.page = Page::Devices;
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new("Ahora suena por").size(12.0).color(MUTED));
                        let (name, detail) = match &cur {
                            Some((_, n)) => (short_device(n), device_detail(n)),
                            None => ("Sin salida".to_string(), String::new()),
                        };
                        ui.add(egui::Label::new(RichText::new(name).font(semibold(21.0)).color(TEXT)).truncate());
                        if !detail.is_empty() {
                            ui.add(egui::Label::new(muted(detail)).truncate());
                        }
                    });
                });
            });
            ui.add_space(12.0);
            if cfg.engine.enabled {
                ui.horizontal(|ui| {
                    let muted_now = cfg.engine.muted;
                    if speaker_button(ui, muted_now, "general").clicked() {
                        cfg.engine.muted = !cfg.engine.muted;
                    }
                    ui.spacing_mut().slider_width = (ui.available_width() - 62.0).max(60.0);
                    ui.add(egui::Slider::new(&mut cfg.engine.master, 0.0..=1.0).show_value(false))
                        .on_hover_text("Volumen general de Kyfa");
                    ui.label(
                        RichText::new(if muted_now { "Mudo".to_string() } else { format!("{:.0}%", cfg.engine.master * 100.0) })
                            .size(13.5)
                            .color(if muted_now { FAINT } else { MUTED }),
                    );
                });
            } else {
                ui.add(
                    egui::Label::new(small_muted(
                        "Con el dispositivo Kyfa activo (en Dispositivos) tendrás aquí el volumen general.",
                    ))
                    .wrap(),
                );
            }
        });
    }

    /// Columna de Actividad en Mezcla: lo ultimo que paso y el estado de la transmision.
    fn activity_side(&mut self, ui: &mut Ui, cfg: &Config) {
        let log = self.core.log.entries();
        ui.horizontal(|ui| {
            eyebrow(ui, "Actividad");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button_sized(ui, "Ver todo", Kind::Ghost, true, 28.0).clicked() {
                    self.page = Page::Activity;
                }
            });
        });
        ui.add_space(2.0);
        card(ui, |ui| {
            let recent: Vec<&crate::core::LogEntry> =
                log.iter().rev().filter(|e| e.id >= self.cleared_log).take(5).collect();
            if recent.is_empty() {
                ui.label(muted("Sin novedades."));
            }
            for (k, e) in recent.iter().enumerate() {
                if k > 0 {
                    ui.add_space(4.0);
                }
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, level_color(e.level));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(RichText::new(&e.msg).size(13.0).color(TEXT)).wrap());
                        ui.label(small_muted(fmt_since(e.at)));
                        if let Some(p) = &e.path {
                            if button_sized(ui, "Ver clip", Kind::Ghost, true, 26.0).clicked() {
                                crate::core::open_path(p);
                            }
                        }
                    });
                });
            }
        });
        if cfg.engine.enabled && self.engine.running {
            ui.add_space(12.0);
            let ok = self.engine.exclusive;
            Frame::new()
                .fill(if ok { GREEN_SOFT } else { lerp_color(SURFACE, YELLOW, 0.10) })
                .corner_radius(CornerRadius::same(CARD_RADIUS))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, if ok { GREEN } else { YELLOW });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(if ok { "Transmisión sin eco" } else { "Puede oírse doble al transmitir" }).font(semibold(13.5)).color(TEXT));
                            ui.add(
                                egui::Label::new(small_muted(if ok {
                                    "Discord y OBS oyen cada sonido una sola vez."
                                } else {
                                    "Otro programa usa tu salida directamente. Revísalo en Dispositivos."
                                }))
                                .wrap(),
                            );
                        });
                    });
                });
        }
    }

    /// Opciones de "sale por" de una categoria: (id, nombre). El id vacio es
    /// "lo de siempre" (predeterminado de Windows o canal principal de Kyfa).
    fn route_choices(&self, cfg: &Config, snap: &Snapshot) -> Vec<(String, String)> {
        let mut v = vec![(String::new(), "Predeterminado".to_string())];
        for d in &snap.outputs {
            // Con el motor activo, las categorias van a canales (virtuales).
            if cfg.engine.enabled && !d.is_virtual {
                continue;
            }
            if d.id == cfg.engine.mic_out {
                continue;
            }
            v.push((d.id.clone(), short_device(&d.name)));
        }
        v
    }

    /// Tarjeta de un canal: color e icono, programas, volumen, nivel, silencio y salida.
    fn channel_card(&mut self, ui: &mut Ui, cfg: &mut Config, i: usize, peak: f32, apps: &[AppRow], routes: &[(String, String)]) {
        let n = cfg.categories.len();
        let color = cat_color(i, n);
        let names: Vec<&str> = apps
            .iter()
            .filter(|a| a.category == i && !a.router)
            .map(|a| a.name.as_str())
            .collect();
        let cat = if i == n { &mut cfg.others } else { &mut cfg.categories[i] };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(11), if cat.muted { SURFACE_3 } else { color });
                category_glyph(ui.painter(), r.shrink(10.0), &cat.name, if cat.muted { MUTED } else { ON_ACCENT });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if speaker_button(ui, cat.muted, &cat.name).clicked() {
                        cat.muted = !cat.muted;
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(RichText::new(&cat.name).font(semibold(15.5)).color(TEXT)).truncate());
                        let sub = match names.len() {
                            0 => "Sin programas".to_string(),
                            1..=3 => names.join(", "),
                            k => format!("{}, {} y {} más", names[0], names[1], k - 2),
                        };
                        ui.add(egui::Label::new(small_muted(sub)).truncate());
                    });
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.visuals_mut().selection.bg_fill = if cat.muted { SURFACE_3 } else { color };
                ui.spacing_mut().slider_width = (ui.available_width() - 50.0).max(60.0);
                ui.add(egui::Slider::new(&mut cat.volume, 0.0..=1.0).show_value(false));
                ui.label(RichText::new(if cat.muted { "Mudo".to_string() } else { format!("{:.0}%", cat.volume * 100.0) }).size(13.5).color(if cat.muted { FAINT } else { MUTED }));
            });
            let w = ui.available_width();
            let (bar, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
            paint_hmeter(ui.painter(), bar, if cat.muted { 0.0 } else { peak }, color);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(small_muted("Sale por"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cur = routes
                        .iter()
                        .find(|(id, _)| *id == cat.device)
                        .map(|(_, n)| n.clone())
                        .unwrap_or_else(|| "Desconectado".into());
                    let mut sel = cat.device.clone();
                    egui::ComboBox::from_id_salt(("route", i))
                        .width((ui.available_width() - 8.0).min(190.0))
                        .selected_text(RichText::new(cur).size(12.5))
                        .show_ui(ui, |ui| {
                            for (id, name) in routes {
                                ui.selectable_value(&mut sel, id.clone(), name);
                            }
                        })
                        .response
                        .on_hover_text("Manda los programas de esta categoría a otro dispositivo");
                    if sel != cat.device {
                        cat.device = sel;
                    }
                });
            });
        });
    }

    fn programs_card(&mut self, ui: &mut Ui, cfg: &mut Config, apps: &[AppRow], levels: &[f32]) {
        let n = cfg.categories.len();
        let names: Vec<String> = cfg
            .categories
            .iter()
            .map(|c| c.name.clone())
            .chain(std::iter::once(cfg.others.name.clone()))
            .collect();
        let mut moves: Vec<(String, usize)> = Vec::new();
        card(ui, |ui| {
            card_header(
                ui,
                "🎮",
                "Programas con audio",
                "Cambia la categoría de cualquier programa; se recuerda para la próxima vez",
                |_| {},
            );
            if apps.is_empty() {
                ui.label(muted("Ningún programa ha abierto audio todavía."));
            }
            let narrow = ui.available_width() < 560.0;
            for (k, a) in apps.iter().enumerate() {
                let color = cat_color(a.category, n);
                Frame::new()
                    .fill(SURFACE_2.gamma_multiply(if k % 2 == 0 { 1.0 } else { 0.6 }))
                    .corner_radius(CornerRadius::same(RADIUS))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            activity_dot(ui, if a.active { levels[k] } else { 0.0 }, color);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if a.router {
                                    pill(ui, "Enrutador", MUTED, SURFACE_3).on_hover_text(
                                        "Este programa reparte el audio de los demás (p. ej. SteelSeries Sonar o el motor de Kyfa). \
                                         Kyfa no le cambia el volumen para no bajar todo.",
                                    );
                                } else if !a.system {
                                    let mut sel = a.category;
                                    egui::ComboBox::from_id_salt(("cat-of", &a.key))
                                        .width(if narrow { 96.0 } else { 130.0 })
                                        .selected_text(RichText::new(&names[sel.min(n)]).color(color))
                                        .show_ui(ui, |ui| {
                                            for (ci, cname) in names.iter().enumerate() {
                                                ui.selectable_value(&mut sel, ci, cname);
                                            }
                                        });
                                    if sel != a.category {
                                        moves.push((a.key.clone(), sel));
                                    }
                                }
                                if !narrow {
                                    meter(ui, if a.active { levels[k] } else { 0.0 }, vec2(70.0, 5.0));
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&a.name)
                                                    .size(13.5)
                                                    .color(if a.active { TEXT } else { MUTED }),
                                            )
                                            .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(small_muted(a.devices.join(" · ")))
                                                .truncate(),
                                        );
                                    });
                                });
                            });
                        });
                    });
                ui.add_space(-4.0);
            }
            ui.add_space(10.0);
            egui::CollapsingHeader::new(RichText::new("Reglas de cada categoría (avanzado)").size(13.0).color(MUTED))
                .id_salt("patterns")
                .show(ui, |ui| {
                    ui.label(small_muted(
                        "Parte del nombre del .exe, separados por coma. Lo que no coincide va a «Otros».",
                    ));
                    for i in 0..n {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, cat_color(i, n));
                            ui.label(RichText::new(&cfg.categories[i].name).font(semibold(13.0)).color(TEXT));
                        });
                        let resp = ui.add(
                            egui::TextEdit::multiline(&mut self.pattern_text[i])
                                .hint_text("discord, spotify, …")
                                .desired_rows(1)
                                .desired_width(f32::INFINITY),
                        );
                        if resp.changed() {
                            cfg.categories[i].patterns = self.pattern_text[i]
                                .split([',', '\n'])
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                        }
                    }
                });
        });
        for (key, to) in moves {
            cfg.move_app(&key, to);
            self.pattern_text = cfg.categories.iter().map(|c| c.patterns.join(", ")).collect();
        }
    }

    // ------------------------------------------------------------------ Ecualizador

    pub(super) fn page_eq(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot) {
        let live = cfg.engine.enabled && self.engine.running;
        if live {
            notice(
                ui,
                "",
                "El motor de Kyfa está activo: el ecualizador se aplica al instante, directo en Kyfa \
                 (salida general a todo lo que pasa por Kyfa; micrófono al micrófono virtual).",
                GREEN,
            );
        } else if !cfg!(windows) {
            notice(
                ui,
                "",
                "En Linux, Kyfa guarda tus bandas pero no las aplica: para ecualizar el micrófono y la salida \
                 usa EasyEffects (PipeWire) con los mismos valores.",
                MUTED,
            );
        } else {
            notice(
                ui,
                "",
                "Sin el motor de Kyfa, el ecualizador usa Equalizer APO, que filtra por dispositivo (no por programa): \
                 se aplica al micrófono y a toda la salida. Instálalo y marca tus dispositivos en su Configurator. \
                 Con «Kyfa virtual» activo (en Dispositivos) no hace falta.",
                MUTED,
            );
        }
        ui.add_space(GAP);
        let mic_dev = if snap.mic_name.is_empty() { "Micrófono".to_string() } else { snap.mic_name.clone() };
        let out_dev = if snap.out_name.is_empty() { "Salida".to_string() } else { snap.out_name.clone() };
        responsive_grid(ui, 2, 420.0, GAP, |ui, i| {
            if i == 0 {
                eq_card(ui, "🎤", "Micrófono", &mic_dev, &mut cfg.mic_eq, "mic");
            } else {
                eq_card(ui, "🎧", "Salida general", &out_dev, &mut cfg.output_eq, "out");
            }
        });
        ui.add_space(GAP);
        if !live && cfg!(windows) {
            ui.horizontal_wrapped(|ui| {
                if button(ui, "Aplicar con Equalizer APO", Kind::Primary, true).clicked() {
                    self.commit(cfg);
                    self.core.apply_eq();
                }
                ui.label(small_muted("Escribe el archivo que lee Equalizer APO."));
            });
        }
    }

    // ------------------------------------------------------------------ Clips

    pub(super) fn page_clips(&mut self, ui: &mut Ui, cfg: &mut Config, st: &ClipStatus, dt: f32) {
        self.clip_hero(ui, cfg, st, dt);
        ui.add_space(GAP);
        if ui.available_width() >= 940.0 {
            ui.columns(2, |cols| {
                cols[0].spacing_mut().item_spacing.y = GAP;
                cols[1].spacing_mut().item_spacing.y = GAP;
                self.monitor_card(&mut cols[0], cfg);
                self.video_card(&mut cols[0], cfg);
                self.recent_card(&mut cols[1], cfg);
                Self::settings_hint(&mut cols[1]);
            });
        } else {
            ui.spacing_mut().item_spacing.y = GAP;
            self.recent_card(ui, cfg);
            self.monitor_card(ui, cfg);
            self.video_card(ui, cfg);
            Self::settings_hint(ui);
        }
    }

    /// Los atajos y la carpeta de clips viven en Configuracion.
    fn settings_hint(ui: &mut Ui) {
        ui.add(egui::Label::new(small_muted("Atajos y carpeta de clips: en Configuración o en «Mis clips».")).wrap());
    }

    fn clip_hero(&mut self, ui: &mut Ui, cfg: &mut Config, st: &ClipStatus, dt: f32) {
        let mix = self.level("mix", st.mix_peak, dt);
        let on = self.core.clips_on();
        card_tinted(ui, Some(if on { CORAL } else { FAINT }), |ui| {
            ui.horizontal(|ui| {
                // Icono de grabacion (late suave mientras graba).
                let (rect, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                let p = ui.painter();
                let c = rect.center();
                p.rect_filled(rect, CornerRadius::same(16), if on { lerp_color(SURFACE_2, CORAL, 0.12) } else { SURFACE_2 });
                p.circle_stroke(c, 14.0, Stroke::new(2.0, if on { CORAL } else { FAINT }));
                if on {
                    let a = if st.recording { pulse(ui.ctx()) } else { 0.5 };
                    p.circle_filled(c, 8.0, CORAL.gamma_multiply(a));
                }
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Interruptor grande: activa o desactiva los clips.
                    let mut v = on;
                    if toggle_sized(ui, &mut v, 1.25)
                        .on_hover_text(format!(
                            "{} los clips ({})",
                            if on { "Desactivar" } else { "Activar" },
                            cfg.hotkeys.toggle_buffer
                        ))
                        .changed()
                    {
                        self.set_clips(cfg, v);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Clips").font(semibold(19.0)).color(TEXT));
                                let (label, color) = super::clip_state(on, st.recording);
                                let label = match label {
                                    "Clips activos" => "Activos",
                                    "Clips desactivados" => "Desactivados",
                                    other => other,
                                };
                                pill(ui, label, color, color);
                            });
                            let sub = if on {
                                format!(
                                    "Pulsa {} para guardar los últimos {} s de tu pantalla.",
                                    cfg.hotkeys.save_clip, cfg.clip.seconds
                                )
                            } else {
                                format!(
                                    "Actívalos para poder guardar los últimos {} s cuando pase algo bueno.",
                                    cfg.clip.seconds
                                )
                            };
                            ui.add(egui::Label::new(muted(sub)).wrap());
                            if let (Some(m), true) = (&st.monitor, st.recording) {
                                ui.add(
                                    egui::Label::new(small_muted(format!(
                                        "{} · {} · {} fps · {}",
                                        m.label(),
                                        m.resolution(),
                                        cfg.clip.fps,
                                        encoder_name(&st.encoder)
                                    )))
                                    .wrap(),
                                );
                            }
                        });
                    });
                });
            });
            if on {
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    let save = if st.saving > 0 { "Guardando…" } else { "Guardar clip" };
                    if button(ui, save, Kind::Record, st.recording && st.saving == 0)
                        .on_hover_text(cfg.hotkeys.save_clip.clone())
                        .clicked()
                    {
                        self.core.save_clip();
                    }
                    if button(ui, "Ver mis clips", Kind::Secondary, true).clicked() {
                        self.go(Page::Library);
                    }
                });
            }
            if st.recording {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(small_muted("🔊 Audio que entra al clip"));
                    let w = (ui.available_width() - 110.0).max(60.0);
                    meter(ui, mix, vec2(w, 8.0));
                    if button_sized(ui, "Fuentes  →", Kind::Ghost, true, 26.0).clicked() {
                        self.page = Page::Sources;
                    }
                });
                if st.audio_sources == 0 {
                    notice(ui, "⚠", "No se está grabando ninguna fuente de audio: el clip saldría mudo. Revisa «Audio del clip».", YELLOW);
                }
            }
            if let Some(w) = &st.audio_warning {
                ui.add_space(6.0);
                notice(ui, "⚠", &format!("Problema al capturar audio: {w}. Se reintenta solo."), YELLOW);
            }
            if st.recording && st.needs_restart {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("⚠").color(YELLOW));
                    ui.label(RichText::new("Cambiaste ajustes de video o de pantalla.").color(TEXT).size(13.5));
                    if button_sized(ui, "⟳ Reiniciar buffer para aplicarlos", Kind::Secondary, true, 30.0).clicked() {
                        self.commit(cfg);
                        self.core.restart_recording();
                    }
                });
            }
            if st.recording {
                let _ = pulse(ui.ctx());
            }
        });
    }

    fn monitor_card(&mut self, ui: &mut Ui, cfg: &mut Config) {
        card(ui, |ui| {
            card_header(
                ui,
                "🖥",
                "Pantalla a grabar",
                "Haz clic en la pantalla que quieres capturar",
                |ui| {
                    if button_sized(ui, "Actualizar", Kind::Ghost, true, 28.0)
                        .on_hover_text("Actualizar vistas previas")
                        .clicked()
                    {
                        self.core.refresh_previews();
                    }
                },
            );
            let n = self.preview_monitors.len();
            if n == 0 {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().color(ACCENT_HI));
                    ui.label(muted("Buscando pantallas…"));
                });
                return;
            }
            let any_match = self
                .preview_monitors
                .iter()
                .any(|m| m.device == cfg.clip.monitor_device);
            responsive_grid(ui, n, 200.0, 10.0, |ui, i| {
                let m = self.preview_monitors[i].clone();
                let selected = if any_match {
                    m.device == cfg.clip.monitor_device
                } else {
                    m.primary
                };
                let w = ui.available_width();
                let img_h = (w - 16.0) * m.height as f32 / m.width.max(1) as f32;
                let (rect, resp) = ui.allocate_exact_size(vec2(w, img_h + 16.0 + 46.0), Sense::click());
                let hovered = resp.hovered();
                let p = ui.painter();
                p.rect_filled(rect, CornerRadius::same(RADIUS), if hovered { SURFACE_3 } else { SURFACE_2 });
                p.rect_stroke(
                    rect,
                    CornerRadius::same(RADIUS),
                    if selected {
                        Stroke::new(2.0, ACCENT)
                    } else {
                        Stroke::new(1.0, if hovered { BORDER_HI } else { BORDER })
                    },
                    StrokeKind::Inside,
                );
                let img = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(w - 16.0, img_h));
                match self.previews.get(i).and_then(|t| t.as_ref()) {
                    Some(tex) => egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                        .corner_radius(RADIUS)
                        .paint_at(ui, img),
                    None => {
                        ui.painter().rect_filled(img, CornerRadius::same(RADIUS), BG);
                        centered_text(ui, img, "🖥", 28.0, FAINT);
                    }
                }
                let p = ui.painter();
                if !selected && !hovered {
                    p.rect_filled(img, CornerRadius::same(RADIUS), Color32::from_black_alpha(80));
                }
                if selected {
                    let c = pos2(img.right() - 14.0, img.top() + 14.0);
                    p.circle_filled(c, 11.0, ACCENT);
                    p.text(c, Align2::CENTER_CENTER, "✔", FontId::proportional(12.0), BG);
                }
                if m.primary {
                    let r = Rect::from_min_size(img.min + vec2(6.0, 6.0), vec2(64.0, 20.0));
                    p.rect_filled(r, CornerRadius::same(RADIUS), Color32::from_black_alpha(170));
                    p.text(r.center(), Align2::CENTER_CENTER, "Principal", FontId::proportional(11.5), TEXT);
                }
                let ty = img.bottom() + 10.0;
                p.text(
                    pos2(rect.left() + 12.0, ty),
                    Align2::LEFT_TOP,
                    m.label(),
                    semibold(14.0),
                    if selected { TEXT } else { MUTED },
                );
                p.text(
                    pos2(rect.left() + 12.0, ty + 20.0),
                    Align2::LEFT_TOP,
                    format!("{} · {}", m.resolution(), short_gpu(&m.gpu)),
                    FontId::proportional(12.0),
                    FAINT,
                );
                if resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if selected { "Esta pantalla se graba" } else { "Grabar esta pantalla" })
                    .clicked()
                {
                    cfg.clip.monitor_device = m.device.clone();
                    cfg.clip.monitor = i as u32;
                }
            });
        });
    }

    fn video_card(&mut self, ui: &mut Ui, cfg: &mut Config) {
        card(ui, |ui| {
            card_header(ui, "🎞", "Video", "Duración, fluidez y calidad del clip", |_| {});
            eyebrow(ui, "Duración del clip");
            segmented(
                ui,
                &mut cfg.clip.seconds,
                &[(15, "15 s"), (30, "30 s"), (60, "1 min"), (90, "1:30"), (120, "2 min")],
            );
            eyebrow(ui, "Fotogramas por segundo");
            segmented(ui, &mut cfg.clip.fps, &[(30, "30 fps"), (60, "60 fps"), (120, "120 fps")]);
            eyebrow(ui, "Calidad");
            segmented(
                ui,
                &mut cfg.clip.bitrate_mbps,
                &[(6, "Baja"), (12, "Media"), (20, "Alta"), (35, "Máxima")],
            );
            let mb = cfg.clip.bitrate_mbps as f32 * cfg.clip.seconds as f32 / 8.0;
            ui.horizontal(|ui| {
                ui.label(small_muted(format!("≈ {mb:.0} MB por clip ·")));
                ui.add(
                    egui::DragValue::new(&mut cfg.clip.bitrate_mbps)
                        .range(2..=100)
                        .suffix(" Mbps")
                        .speed(0.2),
                );
            });

            eyebrow(ui, "Codificador");
            let mut enc: &'static str = match cfg.clip.encoder.as_str() {
                "nvenc" => "nvenc",
                "amf" => "amf",
                "qsv" => "qsv",
                "x264" => "x264",
                _ => "auto",
            };
            if segmented(
                ui,
                &mut enc,
                &[
                    ("auto", "Automático"),
                    ("nvenc", "NVIDIA"),
                    ("amf", "AMD"),
                    ("qsv", "Intel"),
                    ("x264", "CPU"),
                ],
            ) {
                cfg.clip.encoder = enc.to_string();
            }
            let mon = self
                .preview_monitors
                .iter()
                .find(|m| m.device == cfg.clip.monitor_device)
                .or_else(|| self.preview_monitors.iter().find(|m| m.primary));
            if let Some(m) = mon {
                let vendor = Vendor::from_gpu_name(&m.gpu);
                let used = resolve_encoder(enc, vendor);
                let name = match used {
                    "nvenc" => "NVIDIA NVENC",
                    "amf" => "AMD AMF",
                    "qsv" => "Intel Quick Sync",
                    _ => "x264 (CPU)",
                };
                let gpu_copy = matches!((used, vendor), ("nvenc", v) if v != Vendor::Nvidia)
                    || matches!((used, vendor), ("qsv", v) if v != Vendor::Intel)
                    || used == "amf";
                let mut hint = format!("Se usará {name}. La pantalla está conectada a: {}.", short_gpu(&m.gpu));
                if used == "x264" {
                    hint.push_str(" El modo CPU consume bastante procesador.");
                } else if gpu_copy {
                    hint.push_str(" Cada cuadro se copia por CPU (algo más de uso).");
                } else {
                    hint.push_str(" Todo el proceso ocurre en la GPU.");
                }
                ui.add(egui::Label::new(small_muted(hint)).wrap());
            }
        });
    }

    pub(super) fn hotkeys_card(&mut self, ui: &mut Ui, cfg: &mut Config) {
        card(ui, |ui| {
            card_header(ui, "⌨", "Atajos globales", "Funcionan aunque estés dentro del juego", |ui| {
                if button_sized(ui, "Restaurar", Kind::Ghost, true, 28.0).clicked() {
                    cfg.hotkeys = HotkeyCfg::default();
                    self.hotkeys_changed = true;
                    self.capturing = None;
                }
            });
            for (field, label) in [
                (HotkeyField::SaveClip, "Guardar clip"),
                (HotkeyField::ToggleBuffer, "Activar / desactivar clips"),
                (HotkeyField::ToggleMic, "Silenciar micrófono"),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.hotkey_button(ui, cfg, field);
                    });
                });
            }
            for text in [&cfg.hotkeys.save_clip, &cfg.hotkeys.toggle_buffer, &cfg.hotkeys.toggle_mic] {
                if let Some(w) = hotkey_warning(text) {
                    notice(ui, "⚠", &w, YELLOW);
                }
            }
        });
    }

    /// Boton que muestra un atajo; al pulsarlo escucha la siguiente combinacion.
    pub(super) fn hotkey_button(&mut self, ui: &mut Ui, cfg: &mut Config, field: HotkeyField) {
        let value = match field {
            HotkeyField::SaveClip => &mut cfg.hotkeys.save_clip,
            HotkeyField::ToggleBuffer => &mut cfg.hotkeys.toggle_buffer,
            HotkeyField::ToggleMic => &mut cfg.hotkeys.toggle_mic,
        };
        if self.capturing == Some(field) {
            ui.ctx().request_repaint();
            if let Some(combo) = read_combo(ui) {
                if let Some(c) = combo {
                    *value = c;
                    self.hotkeys_changed = true;
                }
                self.capturing = None;
            }
            let r = button_sized(ui, "Presiona la combinación…", Kind::Primary, true, 30.0)
                .on_hover_text("Esc para cancelar");
            if r.clicked_elsewhere() {
                self.capturing = None;
            }
        } else {
            let txt = if value.trim().is_empty() { "Sin asignar" } else { value.as_str() };
            if button_sized(ui, &format!("⌨  {txt}"), Kind::Secondary, true, 30.0)
                .on_hover_text("Clic para cambiar")
                .clicked()
            {
                self.capturing = Some(field);
            }
        }
    }

    pub(super) fn storage_card(&mut self, ui: &mut Ui, cfg: &mut Config) {
        card(ui, |ui| {
            card_header(ui, "📁", "Guardado", "Dónde quedan tus clips", |_| {});
            let ctx = ui.ctx().clone();
            let picking = self.folder_pick.is_some();
            Frame::new()
                .fill(SURFACE_2)
                .corner_radius(CornerRadius::same(RADIUS))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        super::library::folder_glyph(ui.painter(), r, ACCENT_HI);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_sized(ui, "Abrir", Kind::Ghost, true, 30.0)
                                .on_hover_text("Abrir en el Explorador")
                                .clicked()
                            {
                                let _ = std::fs::create_dir_all(&cfg.clip.output_dir);
                                crate::core::open_path(std::path::Path::new(&cfg.clip.output_dir));
                            }
                            let label = if picking { "Eligiendo…" } else { "Cambiar carpeta" };
                            if button_sized(ui, label, Kind::Primary, !picking, 30.0).clicked() {
                                self.pick_folder(&ctx, super::library::FolderTarget::Clips, &cfg.clip.output_dir);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(RichText::new(&cfg.clip.output_dir).color(TEXT).size(13.0)).truncate())
                                    .on_hover_text(&cfg.clip.output_dir);
                            });
                        });
                    });
                });
            ui.add(egui::Label::new(small_muted(
                "Kyfa recuerda si dejaste los clips activados y los vuelve a activar al abrirse.",
            )).wrap());
            egui::CollapsingHeader::new(RichText::new("Avanzado").size(13.0).color(MUTED))
                .id_salt("clip-advanced")
                .show(ui, |ui| {
                    ui.label(small_muted("Ruta de ffmpeg.exe"));
                    ui.add(
                        egui::TextEdit::singleline(&mut cfg.clip.ffmpeg_path)
                            .hint_text("Automático (junto a kyfa.exe o en el PATH)")
                            .desired_width(f32::INFINITY),
                    );
                    ui.label(small_muted("Carpeta temporal de la grabación (Kyfa solo borra ahí sus propios segmentos)"));
                    ui.horizontal(|ui| {
                        let picking = self.folder_pick.is_some();
                        let ctx = ui.ctx().clone();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_sized(ui, "Elegir…", Kind::Secondary, !picking, 30.0).clicked() {
                                self.pick_folder(&ctx, super::library::FolderTarget::Buffer, &cfg.clip.buffer_dir);
                            }
                            ui.add(egui::TextEdit::singleline(&mut cfg.clip.buffer_dir).desired_width(f32::INFINITY));
                        });
                    });
                    if button_sized(ui, "Ver registro de ffmpeg", Kind::Ghost, true, 28.0).clicked() {
                        crate::core::open_path(&std::path::Path::new(&cfg.clip.buffer_dir).join("ffmpeg.log"));
                    }
                });
        });
    }

    fn recent_card(&mut self, ui: &mut Ui, cfg: &mut Config) {
        let hotkey = cfg.hotkeys.save_clip.clone();
        let clips = self.recent_clips(&cfg.clip.output_dir).to_vec();
        let mut play = None;
        let mut go_library = false;
        card(ui, |ui| {
            card_header(ui, "🎬", "Clips recientes", "", |ui| {
                if button_sized(ui, "Ver todos  →", Kind::Ghost, true, 28.0)
                    .on_hover_text("Abrir la galería de clips")
                    .clicked()
                {
                    go_library = true;
                }
            });
            if clips.is_empty() {
                ui.add(
                    egui::Label::new(muted(format!(
                        "Aún no hay clips. Con los clips activados, pulsa {hotkey} cuando pase algo bueno."
                    )))
                    .wrap(),
                );
                return;
            }
            for c in &clips {
                Frame::new()
                    .fill(SURFACE_2)
                    .corner_radius(CornerRadius::same(RADIUS))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button_sized(ui, "Carpeta", Kind::Ghost, true, 28.0)
                                    .on_hover_text("Mostrar en la carpeta")
                                    .clicked()
                                {
                                    crate::core::reveal_path(&c.path);
                                }
                                if button_sized(ui, "▶  Ver", Kind::Secondary, true, 28.0)
                                    .on_hover_text("Reproducir aquí en Kyfa")
                                    .clicked()
                                {
                                    play = Some(c.path.clone());
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(egui::Label::new(RichText::new(&c.name).color(TEXT).size(13.5)).truncate());
                                        ui.label(small_muted(format!("{} · {}", fmt_size(c.size), fmt_ago(c.modified))));
                                    });
                                });
                            });
                        });
                    });
                ui.add_space(-2.0);
            }
        });
        if let Some(p) = play {
            self.play_clip(p);
        } else if go_library {
            self.go(Page::Library);
        }
    }
}

/// Lee la siguiente tecla con modificadores. `Some(None)` = cancelado con Esc.
fn read_combo(ui: &Ui) -> Option<Option<String>> {
    ui.input(|i| {
        for e in &i.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = e
            {
                if *key == egui::Key::Escape {
                    return Some(None);
                }
                let mut parts = Vec::new();
                if modifiers.ctrl {
                    parts.push("Ctrl");
                }
                if modifiers.shift {
                    parts.push("Shift");
                }
                if modifiers.alt {
                    parts.push("Alt");
                }
                parts.push(key.name());
                let combo = parts.join("+");
                if hotkey_parse::parse(&combo).is_some() {
                    return Some(Some(combo));
                }
            }
        }
        None
    })
}

/// Avisa si un atajo choca con atajos comunes de Windows/programas.
fn hotkey_warning(text: &str) -> Option<String> {
    let (mods, vk) = hotkey_parse::parse(text)?;
    let has = |m| mods & m != 0;
    let shift = has(hotkey_parse::MOD_SHIFT);
    let ctrl = has(hotkey_parse::MOD_CONTROL);
    let alt = has(hotkey_parse::MOD_ALT);
    let is_fkey = (0x70..=0x87).contains(&vk);
    let letter_or_digit = (0x30..=0x5A).contains(&vk);
    if !ctrl && !alt && !shift && !is_fkey {
        return Some(format!("«{text}» no tiene modificadores: dejará de funcionar esa tecla en todo Windows."));
    }
    if letter_or_digit && !shift && (ctrl ^ alt) {
        return Some(format!(
            "«{text}» es un atajo común (copiar, guardar…). Como atajo global, dejará de funcionar en los demás programas. Usa Ctrl+Shift+… o una tecla F."
        ));
    }
    None
}

/// Nombre legible del codificador en uso.
fn encoder_name(enc: &str) -> &'static str {
    match enc {
        "nvenc" => "NVIDIA NVENC",
        "amf" => "AMD AMF",
        "qsv" => "Intel Quick Sync",
        "x264" => "CPU (x264)",
        _ => "GPU",
    }
}

fn short_gpu(gpu: &str) -> String {
    gpu.replace("(R)", "")
        .replace("(TM)", "")
        .replace("Laptop GPU", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Tarjeta de ecualizador: curva de respuesta + 5 bandas verticales + preajustes.
fn eq_card(ui: &mut Ui, icon: &str, title: &str, device: &str, eq: &mut EqCfg, id: &str) {
    card_tinted(ui, Some(if eq.enabled { ACCENT } else { FAINT }), |ui| {
        card_header(ui, icon, title, device, |ui| {
            toggle(ui, &mut eq.enabled).on_hover_text("Activar ecualizador");
        });
        let active = eq.enabled;
        eq_curve(ui, &eq.gains, active);
        ui.add_space(8.0);

        let w = ui.available_width();
        let col = (w / 5.0).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (b, f) in EQ_FREQS.iter().enumerate() {
                ui.allocate_ui_with_layout(vec2(col, 200.0), Layout::top_down(Align::Center), |ui| {
                    ui.set_width(col);
                    let g = eq.gains[b];
                    ui.label(
                        RichText::new(format!("{g:+.1}"))
                            .font(semibold(13.0))
                            .color(if !active || g.abs() < 0.05 { MUTED } else { ACCENT_HI }),
                    );
                    // Fader propio: el valor va de -12 a +12 dB (se mapea a 0..24).
                    let mut v = eq.gains[b] + 12.0;
                    if vfader(ui, &mut v, 24.0, 12.0, vec2(40.0, 140.0), ACCENT, active)
                        .on_hover_text("Doble clic = 0 dB")
                        .changed()
                    {
                        eq.gains[b] = (((v - 12.0) * 2.0).round() / 2.0).clamp(-12.0, 12.0);
                    }
                    let lbl = if *f >= 1000.0 {
                        format!("{}k", f / 1000.0)
                    } else {
                        format!("{f:.0}")
                    };
                    ui.label(small_muted(format!("{lbl} Hz")));
                });
            }
        });
        ui.add_space(4.0);
        ui.add_enabled_ui(active, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (name, g) in [
                    ("Plano", [0.0, 0.0, 0.0, 0.0, 0.0]),
                    ("Voz clara", [-4.0, -1.0, 1.5, 3.5, 1.5]),
                    ("Más graves", [6.0, 3.0, 0.0, 0.0, 0.0]),
                    ("Brillante", [0.0, 0.0, 0.0, 3.0, 5.0]),
                    ("Gaming", [3.0, -1.0, 0.0, 3.5, 2.0]),
                ] {
                    let sel = eq.gains == g;
                    if chip(ui, name, sel).clicked() {
                        eq.gains = g;
                    }
                }
            });
        });
        egui::CollapsingHeader::new(RichText::new("Avanzado").size(13.0).color(MUTED))
            .id_salt(("eq-adv", id))
            .show(ui, |ui| {
                ui.label(small_muted("Texto de «Device:» en Equalizer APO (vacío = automático)"));
                ui.add(egui::TextEdit::singleline(&mut eq.apo_device).desired_width(f32::INFINITY));
            });
    });
}

/// Curva aproximada de respuesta en frecuencia (20 Hz – 20 kHz, ±15 dB).
fn eq_curve(ui: &mut Ui, gains: &[f32; 5], active: bool) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 120.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS), BG);
    let x_of = |f: f32| rect.left() + rect.width() * ((f / 20.0).log10() / 3.0);
    let y_of = |g: f32| rect.center().y - g / 15.0 * (rect.height() / 2.0 - 8.0);
    for g in [-12.0, -6.0, 6.0, 12.0] {
        p.line_segment(
            [pos2(rect.left(), y_of(g)), pos2(rect.right(), y_of(g))],
            Stroke::new(1.0, SURFACE_2),
        );
    }
    p.line_segment(
        [pos2(rect.left(), y_of(0.0)), pos2(rect.right(), y_of(0.0))],
        Stroke::new(1.0, SURFACE_3),
    );
    for (f, t) in [(100.0, "100"), (1000.0, "1k"), (10000.0, "10k")] {
        let x = x_of(f);
        p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, SURFACE_2));
        p.text(
            pos2(x + 3.0, rect.bottom() - 3.0),
            Align2::LEFT_BOTTOM,
            t,
            FontId::proportional(10.5),
            FAINT,
        );
    }
    let resp = |f: f32| -> f32 {
        let sig = |x: f32| 1.0 / (1.0 + (-x).exp());
        let mut g = gains[0] * (1.0 - sig((f / EQ_FREQS[0]).log2() * 2.2))
            + gains[4] * sig((f / EQ_FREQS[4]).log2() * 2.2);
        for b in 1..4 {
            let d = (f / EQ_FREQS[b]).log2();
            g += gains[b] * (-(d * d) / (2.0 * 0.75 * 0.75)).exp();
        }
        g.clamp(-15.0, 15.0)
    };
    let pts: Vec<_> = (0..=120)
        .map(|i| {
            let f = 20.0 * 1000f32.powf(i as f32 / 120.0);
            pos2(x_of(f), y_of(resp(f)))
        })
        .collect();
    let color = if active { ACCENT_HI } else { FAINT };
    // Relleno suave bajo la curva.
    let base = y_of(0.0);
    for w in pts.windows(2) {
        let mut m = egui::Mesh::default();
        let fill = color.gamma_multiply(0.12);
        m.colored_vertex(w[0], fill);
        m.colored_vertex(w[1], fill);
        m.colored_vertex(pos2(w[1].x, base), Color32::TRANSPARENT);
        m.colored_vertex(pos2(w[0].x, base), Color32::TRANSPARENT);
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        p.add(egui::Shape::mesh(m));
    }
    p.line(pts, Stroke::new(2.5, color));
    for f in EQ_FREQS {
        p.circle_filled(pos2(x_of(f), y_of(resp(f))), 4.5, color);
        p.circle_filled(pos2(x_of(f), y_of(resp(f))), 2.0, BG);
    }
}

/// Boton cuadrado con bocina (o bocina tachada si esta silenciado).
pub(super) fn speaker_button(ui: &mut Ui, muted_now: bool, what: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    let hov = resp.hovered();
    let p = ui.painter();
    let bg = if muted_now { RED } else if hov { SURFACE_3 } else { SURFACE_2 };
    p.rect_filled(r, CornerRadius::same(10), bg);
    let fg = if muted_now { ON_ACCENT } else { Color32::from_rgb(0xC9, 0xCC, 0xD5) };
    let c = r.center();
    let s = Stroke::new(1.7, fg);
    let body = vec![c + vec2(-7.0, -3.0), c + vec2(-3.5, -3.0), c + vec2(1.0, -7.0), c + vec2(1.0, 7.0), c + vec2(-3.5, 3.0), c + vec2(-7.0, 3.0)];
    p.add(egui::Shape::closed_line(body, s));
    if muted_now {
        p.line_segment([c + vec2(4.0, -3.5), c + vec2(9.0, 3.5)], s);
        p.line_segment([c + vec2(9.0, -3.5), c + vec2(4.0, 3.5)], s);
    } else {
        let arc: Vec<egui::Pos2> = (0..=8)
            .map(|k| {
                let a = -0.9 + 1.8 * k as f32 / 8.0;
                c + vec2(2.5 + a.cos() * 5.0, a.sin() * 5.0)
            })
            .collect();
        p.add(egui::Shape::line(arc, s));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if muted_now { format!("Activar {what}") } else { format!("Silenciar {what}") })
}

/// Icono de una categoria segun su nombre (chat, juego, musica u otros).
pub(super) fn category_glyph(p: &egui::Painter, r: Rect, name: &str, color: Color32) {
    let n = name.to_lowercase();
    let s = Stroke::new(1.9, color);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    if n.contains("discord") || n.contains("chat") || n.contains("voz") {
        p.add(egui::Shape::closed_line(
            vec![at(0.0, 0.05), at(1.0, 0.05), at(1.0, 0.72), at(0.38, 0.72), at(0.1, 0.98), at(0.12, 0.72), at(0.0, 0.72)],
            s,
        ));
    } else if n.contains("juego") || n.contains("game") {
        p.rect_stroke(Rect::from_min_max(at(0.0, 0.2), at(1.0, 0.85)), CornerRadius::same(5), s, StrokeKind::Middle);
        p.line_segment([at(0.18, 0.52), at(0.42, 0.52)], s);
        p.line_segment([at(0.3, 0.4), at(0.3, 0.64)], s);
        p.circle_filled(at(0.68, 0.45), 1.6, color);
        p.circle_filled(at(0.8, 0.6), 1.6, color);
    } else if n.contains("music") || n.contains("músic") {
        p.line_segment([at(0.35, 0.78), at(0.35, 0.08)], s);
        p.line_segment([at(0.35, 0.08), at(0.95, 0.0)], s);
        p.line_segment([at(0.95, 0.0), at(0.95, 0.68)], s);
        p.circle_filled(at(0.22, 0.8), r.width() * 0.15, color);
        p.circle_filled(at(0.82, 0.7), r.width() * 0.15, color);
    } else {
        for x in [0.15, 0.5, 0.85] {
            p.circle_filled(at(x, 0.5), 2.2, color);
        }
    }
}

/// Color del punto de un aviso.
pub(super) fn level_color(l: crate::core::Level) -> Color32 {
    match l {
        crate::core::Level::Ok => GREEN,
        crate::core::Level::Info => ACCENT,
        crate::core::Level::Warn => YELLOW,
        crate::core::Level::Err => RED,
    }
}

/// "ahora", "hace 5 s", "hace 3 min"...
pub(super) fn fmt_since(at: std::time::Instant) -> String {
    let s = at.elapsed().as_secs();
    match s {
        0..=4 => "ahora".into(),
        5..=59 => format!("hace {s} s"),
        60..=3599 => format!("hace {} min", s / 60),
        _ => format!("hace {} h", s / 3600),
    }
}
