//! Dispositivos: elegir por donde suena (audifonos/bocina), que microfono se usa
//! y el modo "Kyfa virtual" (Kyfa como dispositivo de audio, al estilo Sonar).
//!
//! Sin el motor, elegir un dispositivo lo hace predeterminado en Windows.
//! Con el motor, los programas suenan por canales virtuales y elegir la salida
//! solo cambia a donde manda Kyfa la mezcla (los programas no se enteran).

use super::pages::GAP;
use super::theme::*;
use super::widgets::*;
use super::{App, HotkeyField, Page};
use crate::config::Config;
use crate::model::{device_kind, is_mic_like, DeviceInfo, Snapshot};
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, CursorIcon, Layout, Rect, RichText, Sense,
    Stroke, Ui,
};
use std::time::{Duration, Instant};

/// Cuanto se muestra marcado un dispositivo recien elegido mientras Windows lo aplica.
const PENDING: Duration = Duration::from_millis(2500);

impl App {
    /// Elegir por donde suena todo.
    pub(super) fn choose_output(&mut self, cfg: &mut Config, d: &DeviceInfo) {
        if cfg.engine.enabled && !d.is_virtual {
            // El motor cambia de destino; Windows sigue mandando todo a los canales.
            cfg.engine.output = d.id.clone();
            self.core.log.push(
                crate::core::Level::Ok,
                format!("Kyfa ahora suena por {}.", short_device(&d.name)),
            );
        } else {
            self.core.make_default(d.id.clone(), short_device(&d.name));
            self.pending_out = Some((d.id.clone(), Instant::now()));
        }
    }

    /// Elegir el microfono.
    pub(super) fn choose_input(&mut self, cfg: &mut Config, d: &DeviceInfo) {
        cfg.mic.device = d.id.clone();
        let virtual_mic = cfg.engine.enabled && !cfg.engine.mic_out.is_empty();
        if !virtual_mic {
            // Sin micro virtual, los programas usan el predeterminado de Windows.
            self.core.make_default(d.id.clone(), short_device(&d.name));
            self.pending_in = Some((d.id.clone(), Instant::now()));
        } else {
            self.core.log.push(
                crate::core::Level::Ok,
                format!("El micrófono virtual ahora usa {}.", short_device(&d.name)),
            );
        }
    }

    /// Id de la salida marcada como "en uso".
    fn active_output(&self, cfg: &Config, snap: &Snapshot) -> String {
        if cfg.engine.enabled {
            if !self.engine.output_id.is_empty() {
                return self.engine.output_id.clone();
            }
            return crate::model::physical_output(&snap.outputs, &cfg.engine.output);
        }
        if let Some((id, t)) = &self.pending_out {
            if t.elapsed() < PENDING {
                return id.clone();
            }
        }
        snap.outputs.iter().find(|d| d.is_default).map(|d| d.id.clone()).unwrap_or_default()
    }

    fn active_input(&self, cfg: &Config, snap: &Snapshot) -> String {
        if let Some((id, t)) = &self.pending_in {
            if t.elapsed() < PENDING {
                return id.clone();
            }
        }
        if !cfg.mic.device.is_empty() && snap.inputs.iter().any(|d| d.id == cfg.mic.device) {
            return cfg.mic.device.clone();
        }
        snap.inputs.iter().find(|d| d.is_default).map(|d| d.id.clone()).unwrap_or_default()
    }

    /// Salidas que se pueden elegir: con el motor, solo las fisicas.
    fn output_choices<'a>(&self, cfg: &Config, snap: &'a Snapshot) -> Vec<&'a DeviceInfo> {
        let mut v: Vec<&DeviceInfo> = snap
            .outputs
            .iter()
            .filter(|d| !cfg.engine.enabled || !d.is_virtual)
            // El canal de retorno del micro de un enrutador no es para escuchar.
            .filter(|d| !(d.is_virtual && is_mic_like(&d.name)))
            .collect();
        v.sort_by_key(|d| d.is_virtual);
        v
    }

    /// Cuadricula de salidas (se usa en Mezcla y en Dispositivos).
    pub(super) fn output_picker(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32, min_w: f32) {
        let active = self.active_output(cfg, snap);
        let list: Vec<DeviceInfo> = self.output_choices(cfg, snap).into_iter().cloned().collect();
        if list.is_empty() {
            ui.label(muted("Buscando audífonos y bocinas…"));
            return;
        }
        let levels: Vec<f32> = list
            .iter()
            .map(|d| self.level(&format!("out-{}", d.id), d.peak, dt))
            .collect();
        let mut pick: Option<usize> = None;
        let _ = min_w;
        ui.spacing_mut().item_spacing.y = 4.0;
        for (i, d) in list.iter().enumerate() {
            let tag = if d.is_virtual { "canal virtual" } else { "" };
            if device_tile(ui, d, false, d.id == active, levels[i], tag) {
                pick = Some(i);
            }
        }
        if let Some(i) = pick {
            if list[i].id != active {
                self.choose_output(cfg, &list[i]);
            }
        }
    }

    pub(super) fn input_picker(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32, min_w: f32) {
        let active = self.active_input(cfg, snap);
        // El micro virtual de Kyfa no es un micro para elegir aqui (seria un bucle).
        let list: Vec<DeviceInfo> = snap
            .inputs
            .iter()
            .filter(|d| !(cfg.engine.enabled && d.is_virtual))
            // La punta de retorno de «Kyfa» no es un microfono.
            .filter(|d| !crate::model::is_onda_return(&d.name))
            .cloned()
            .collect();
        if list.is_empty() {
            ui.label(muted("No hay micrófonos conectados."));
            return;
        }
        let levels: Vec<f32> = list
            .iter()
            .map(|d| self.level(&format!("in-{}", d.id), d.peak, dt))
            .collect();
        let mut pick: Option<usize> = None;
        let _ = min_w;
        ui.spacing_mut().item_spacing.y = 4.0;
        for (i, d) in list.iter().enumerate() {
            if device_tile(ui, d, true, d.id == active, levels[i], "") {
                pick = Some(i);
            }
        }
        if let Some(i) = pick {
            if list[i].id != active {
                self.choose_input(cfg, &list[i]);
            }
        }
    }

    // ------------------------------------------------------------------ Pagina

    pub(super) fn page_devices(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        card(ui, |ui| {
            let sub = if cfg.engine.enabled {
                "Kyfa manda la mezcla aquí. Cambiarlo es instantáneo y no afecta a los programas.".to_string()
            } else {
                format!("Toca un dispositivo para que {} suene por él.", crate::platform::OS_NAME)
            };
            card_header(ui, "", "Salida", &sub, |_| {});
            self.output_picker(ui, cfg, snap, dt, 230.0);
        });
        ui.add_space(GAP);
        self.mic_card(ui, cfg, snap, dt);
        ui.add_space(GAP);
        if crate::platform::HAS_ENGINE {
            self.engine_card(ui, cfg, snap, dt);
        } else {
            card(ui, |ui| {
                card_header(ui, "", "Kyfa virtual", "Solo en Windows", |_| {});
                ui.add(
                    egui::Label::new(small_muted(
                        "En Linux, PipeWire/PulseAudio ya permite mandar cada programa a un dispositivo distinto: \
                         usa «Sale por» en cada categoría de Mezcla. Para ecualizar todo el sistema usa EasyEffects.",
                    ))
                    .wrap(),
                );
            });
        }
        ui.add_space(GAP);
        self.voice_in_clips(ui, cfg);
    }

    /// Micro: cual usan los programas, volumen, nivel, silencio y atajo.
    fn mic_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        let lvl = self.level("mic", snap.mic_peak, dt);
        card(ui, |ui| {
            card_header(ui, "", "Micrófono", "Cuál usan tus programas", |_| {});
            self.input_picker(ui, cfg, snap, dt, 200.0);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Volumen de entrada").color(TEXT));
                ui.add_space(8.0);
                slider_pct(ui, &mut cfg.mic.volume, 1.0, ui.available_width());
            });
            let w = ui.available_width();
            let (bar, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
            paint_hmeter(ui.painter(), bar, if cfg.mic.muted { 0.0 } else { lvl }, GREEN);
            ui.add_space(8.0);
            let mut live = !cfg.mic.muted;
            if toggle_row(ui, "Micrófono activo", "Apágalo para silenciarte en todos los programas", &mut live) {
                cfg.mic.muted = !live;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Atajo para silenciar").color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.hotkey_button(ui, cfg, HotkeyField::ToggleMic);
                });
            });
        });
    }

    fn voice_in_clips(&mut self, ui: &mut Ui, cfg: &mut Config) {
        card(ui, |ui| {
            card_header(ui, "", "Tu voz en los clips", "Se mezcla con el resto del audio del clip", |ui| {
                toggle(ui, &mut cfg.mic.clip_audio);
            });
            ui.add_enabled_ui(cfg.mic.clip_audio, |ui| {
                eyebrow(ui, "Volumen del micrófono en el clip");
                slider_pct(ui, &mut cfg.mic.clip_gain, 2.0, ui.available_width());
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(small_muted("Si silencias el micrófono, tampoco se escucha en los clips."));
                if button_sized(ui, "Todas las fuentes del clip  →", Kind::Ghost, true, 28.0).clicked() {
                    self.page = Page::Sources;
                }
            });
        });
    }

    /// Modo Kyfa virtual: Kyfa como dispositivo de audio.
    fn engine_card(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, dt: f32) {
        let virtuals: Vec<DeviceInfo> = snap.outputs.iter().filter(|d| d.is_virtual).cloned().collect();
        let st = self.engine.clone();
        card_tinted(ui, Some(if cfg.engine.enabled { ACCENT } else { FAINT }), |ui| {
            card_header(
                ui,
                "",
                "Kyfa virtual",
                "Kyfa como dispositivo de audio: los programas suenan por canales y Kyfa los mezcla y los manda a tus audífonos",
                |ui| {
                    toggle(ui, &mut cfg.engine.enabled).on_hover_text("Activar el motor de Kyfa");
                },
            );

            self.onda_device_section(ui, cfg, snap);

            if virtuals.is_empty() {
                notice(
                    ui,
                    "",
                    "Cuando exista el dispositivo «Kyfa» (botón de arriba) aquí verás sus canales y el motor.",
                    YELLOW,
                );
                return;
            }

            // Estado.
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                let (color, text) = if !cfg.engine.enabled {
                    (FAINT, "Apagado. Los programas suenan directo en el dispositivo de Windows.".to_string())
                } else if let Some(e) = &st.error {
                    (YELLOW, e.clone())
                } else if st.running {
                    (GREEN, format!("Mezclando {} canal(es) hacia {}", st.buses.len(), short_device(&st.output_name)))
                } else {
                    (YELLOW, "Iniciando…".to_string())
                };
                led(ui.painter(), r.center(), 4.0, color, cfg.engine.enabled);
                ui.add(egui::Label::new(RichText::new(text).color(TEXT).size(13.5)).wrap());
            });
            if st.running {
                let out = self.level("engine-out", st.out_peak, dt);
                meter(ui, out, vec2(ui.available_width(), 8.0));
            }

            ui.add_space(6.0);
            toggle_row(
                ui,
                "Sin audio doble al transmitir",
                "Kyfa usa tus audífonos o bocina en exclusiva, así Discord y OBS no graban el audio dos veces",
                &mut cfg.engine.exclusive,
            );
            if cfg.engine.enabled && cfg.engine.exclusive && st.running && !st.exclusive {
                notice(
                    ui,
                    "",
                    &format!(
                        "Otro programa está usando «{}» directamente, así que Kyfa no pudo tomarlo en exclusiva y \
                         al transmitir por Discord se puede oír doble. Ciérralo (por ejemplo SteelSeries Sonar) \
                         o haz que suene por «Kyfa», y luego apaga y enciende esta opción.",
                        short_device(&st.output_name)
                    ),
                    YELLOW,
                );
            }

            if snap.sessions.iter().any(|s| s.exe.to_lowercase().contains("steelseriessonar")) && cfg.engine.enabled {
                ui.add_space(6.0);
                notice(
                    ui,
                    "",
                    "SteelSeries Sonar está abierto. Si los dos mezclan los mismos canales oirás el audio doble: \
                     cierra Sonar o deja que solo uno de los dos los use.",
                    YELLOW,
                );
            }

            ui.add_space(8.0);
            ui.columns(if ui.available_width() > 760.0 { 2 } else { 1 }, |cols| {
                self.engine_buses(&mut cols[0], cfg, &virtuals, &st, dt);
                let last = cols.len() - 1;
                self.engine_mic_and_windows(&mut cols[last], cfg, snap, &virtuals);
            });

            ui.add_space(8.0);
            eyebrow(ui, "Volumen general de Kyfa");
            ui.horizontal(|ui| {
                let (t, k) = if cfg.engine.muted { ("Silenciado", Kind::Danger) } else { ("Silenciar", Kind::Secondary) };
                if button_sized(ui, t, k, true, 30.0).clicked() {
                    cfg.engine.muted = !cfg.engine.muted;
                }
                slider_pct(ui, &mut cfg.engine.master, 1.0, ui.available_width());
            });
            ui.add(
                egui::Label::new(small_muted(
                    "Con el motor activo, el ecualizador se aplica directo en Kyfa (no hace falta Equalizer APO).",
                ))
                .wrap(),
            );
        });
    }

    /// El dispositivo «Kyfa» de Windows: crearlo con un clic o usarlo.
    fn onda_device_section(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot) {
        use crate::model::SetupState;
        let state = self.core.setup.lock().unwrap().clone();
        let onda = crate::model::onda_output(&snap.outputs).cloned();
        eyebrow(ui, "Dispositivo Kyfa en Windows");
        let status_line = |ui: &mut Ui, color, text: String| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                led(ui.painter(), r.center(), 4.0, color, true);
                ui.add(egui::Label::new(RichText::new(text).color(TEXT).size(13.5)).wrap());
            });
        };
        match (&state, &onda) {
            (SetupState::Working(m), _) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(m).color(TEXT).size(13.5));
                });
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
            (_, Some(d)) => {
                let in_use = d.is_default && cfg.engine.enabled && cfg.engine.buses.contains(&d.id);
                if in_use {
                    status_line(ui, GREEN, "Windows suena por «Kyfa». Elige abajo y en Mezcla a dónde lo manda Kyfa.".into());
                } else {
                    status_line(ui, YELLOW, "«Kyfa» está instalado pero Windows no lo está usando.".into());
                    if button_sized(ui, "Usar Kyfa en Windows", Kind::Primary, true, 32.0)
                        .on_hover_text("Lo pone como salida predeterminada y enciende el motor de Kyfa")
                        .clicked()
                    {
                        if cfg.engine.output.is_empty() {
                            cfg.engine.output = crate::model::physical_output(&snap.outputs, "");
                        }
                        cfg.engine.enabled = true;
                        cfg.engine.buses = vec![d.id.clone()];
                        if cfg.engine.mic_out == d.id {
                            cfg.engine.mic_out.clear();
                        }
                        self.core.make_default(d.id.clone(), "Kyfa".into());
                    }
                }
            }
            (_, None) => {
                if let Some((r, _)) = crate::model::find_cable(&snap.outputs, &snap.inputs) {
                    ui.add(egui::Label::new(small_muted(format!(
                        "Ya tienes VB-CABLE («{}»). Kyfa lo renombra a «Kyfa» y lo conecta.",
                        short_device(&r.name)
                    ))).wrap());
                } else {
                    ui.add(egui::Label::new(small_muted(
                        "Crea un dispositivo «Kyfa» en Windows: elígelo como salida y Kyfa controla todo                          (volumen, EQ y a qué audífonos o bocina sale). Windows solo permite dispositivos de                          audio con un driver firmado, así que Kyfa descarga e instala VB-CABLE (gratis,                          vb-audio.com) y lo renombra. Windows te pedirá permiso de administrador.",
                    )).wrap());
                }
                if button_sized(ui, "Crear dispositivo Kyfa", Kind::Primary, true, 34.0).clicked() {
                    self.core.create_onda_device();
                }
            }
        }
        if let SetupState::Failed(e) = &state {
            notice(ui, "", e, RED);
        }
        ui.add_space(8.0);
    }

    fn engine_buses(&mut self, ui: &mut Ui, cfg: &mut Config, virtuals: &[DeviceInfo], st: &crate::model::EngineStatus, dt: f32) {
        eyebrow(ui, "Canales que escucha Kyfa");
        let mut auto = cfg.engine.buses.is_empty();
        if toggle_row(ui, "Automático", "Todos los canales virtuales, menos los de micrófono", &mut auto) {
            cfg.engine.buses = if auto {
                Vec::new()
            } else {
                crate::model::auto_buses(virtuals, &cfg.engine.mic_out)
            };
        }
        let chosen: Vec<String> = if cfg.engine.buses.is_empty() {
            crate::model::auto_buses(virtuals, &cfg.engine.mic_out)
        } else {
            cfg.engine.buses.clone()
        };
        for d in virtuals.iter().filter(|d| d.id != cfg.engine.mic_out) {
            let on = chosen.contains(&d.id);
            let peak = st.buses.iter().find(|b| b.0 == d.id).map(|b| b.2).unwrap_or(0.0);
            let lvl = self.level(&format!("bus-{}", d.id), peak, dt);
            let mut clicked = false;
            ui.horizontal(|ui| {
                clicked = checkbox(ui, on, true).clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    meter(ui, lvl, vec2(70.0, 6.0));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(short_device(&d.name)).size(13.5).color(if on { TEXT } else { MUTED }))
                                .truncate(),
                        )
                        .on_hover_text(&d.name);
                    });
                });
            });
            if clicked {
                if cfg.engine.buses.is_empty() {
                    cfg.engine.buses = chosen.clone();
                }
                if on {
                    cfg.engine.buses.retain(|x| x != &d.id);
                } else {
                    cfg.engine.buses.push(d.id.clone());
                }
            }
        }
    }

    fn engine_mic_and_windows(&mut self, ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, virtuals: &[DeviceInfo]) {
        eyebrow(ui, "Micrófono virtual");
        let current = virtuals
            .iter()
            .find(|d| d.id == cfg.engine.mic_out)
            .map(|d| short_device(&d.name))
            .unwrap_or_else(|| "Apagado".into());
        let mut sel = cfg.engine.mic_out.clone();
        egui::ComboBox::from_id_salt("mic-out")
            .width(ui.available_width().min(320.0))
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut sel, String::new(), "Apagado");
                for d in virtuals {
                    ui.selectable_value(&mut sel, d.id.clone(), short_device(&d.name));
                }
            });
        if sel != cfg.engine.mic_out {
            cfg.engine.buses.retain(|b| b != &sel);
            cfg.engine.mic_out = sel;
        }
        let pair = crate::model::capture_pair(virtuals, &snap.inputs, &cfg.engine.mic_out);
        if cfg.engine.mic_out.is_empty() {
            ui.add(egui::Label::new(small_muted(
                "Kyfa puede procesar tu micro (silencio y EQ) y entregarlo en un cable virtual para Discord y los demás.",
            )).wrap());
        } else if let Some(p) = &pair {
            ui.add(egui::Label::new(small_muted(format!(
                "En Discord y los demás elige como micrófono «{}».",
                short_device(&p.name)
            ))).wrap());
        }

        ui.add_space(6.0);
        eyebrow(ui, "Windows");
        let buses = crate::model::auto_buses(virtuals, &cfg.engine.mic_out);
        let main_bus = if cfg.engine.buses.is_empty() {
            buses.first().cloned()
        } else {
            cfg.engine.buses.first().cloned()
        };
        let default_out = snap.outputs.iter().find(|d| d.is_default);
        let routed = default_out.is_some_and(|d| d.is_virtual && d.id != cfg.engine.mic_out);
        if routed {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                led(ui.painter(), r.center(), 4.0, GREEN, true);
                ui.add(egui::Label::new(small_muted(format!(
                    "Windows ya manda el audio a «{}».",
                    short_device(&default_out.unwrap().name)
                ))).wrap());
            });
        } else if let Some(id) = main_bus {
            let name = virtuals.iter().find(|d| d.id == id).map(|d| short_device(&d.name)).unwrap_or_default();
            if button_sized(ui, &format!("Mandar el audio de Windows a «{name}»"), Kind::Primary, cfg.engine.enabled, 30.0)
                .on_hover_text("Los programas que no tengan otro canal sonarán por aquí y pasarán por Kyfa")
                .clicked()
            {
                self.core.make_default(id.clone(), name);
            }
        }
        if let Some(p) = pair {
            let default_in = snap.inputs.iter().find(|d| d.is_default);
            if default_in.is_some_and(|d| d.id == p.id) {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    led(ui.painter(), r.center(), 4.0, GREEN, true);
                    ui.label(small_muted("El micrófono de Windows es el de Kyfa."));
                });
            } else if button_sized(ui, "Usar el micrófono de Kyfa en Windows", Kind::Secondary, cfg.engine.enabled, 30.0).clicked() {
                self.core.make_default(p.id.clone(), short_device(&p.name));
            }
        }
        ui.add(egui::Label::new(small_muted(
            "Para separar juego, chat y música, en Mezcla elige el canal de cada categoría.",
        )).wrap());
    }
}

/// Fila de un dispositivo: icono, nombre, detalle, nivel y marca si esta elegido.
/// Devuelve true si se hizo clic.
pub(super) fn device_tile(ui: &mut Ui, d: &DeviceInfo, input: bool, selected: bool, level: f32, tag: &str) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
    let hov = resp.hovered();
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(11), Color32::from_rgb(0x27, 0x2B, 0x35));
    } else if hov {
        p.rect_filled(rect, CornerRadius::same(11), SURFACE_2.gamma_multiply(0.7));
    }
    let kind = device_kind(&d.name, input);
    let sq = Rect::from_center_size(pos2(rect.left() + 30.0, rect.center().y), vec2(36.0, 36.0));
    p.rect_filled(sq, CornerRadius::same(10), if selected { ACCENT } else { SURFACE_2 });
    device_glyph(p, sq.shrink(9.0), kind, if selected { ON_ACCENT } else { Color32::from_rgb(0xC9, 0xCC, 0xD5) });

    let x = rect.left() + 60.0;
    let right_w = 120.0;
    let max_w = (rect.right() - x - right_w).max(20.0);
    let name = short_device(&d.name);
    let galley = p.layout_no_wrap(name, egui::FontId::proportional(14.5), TEXT);
    p.with_clip_rect(Rect::from_min_size(pos2(x, rect.top() + 10.0), vec2(max_w, 21.0)))
        .galley(pos2(x, rect.top() + 10.0), galley, TEXT);
    let mut detail = device_detail(&d.name);
    if !tag.is_empty() {
        detail = if detail.is_empty() { tag.to_string() } else { format!("{tag} · {detail}") };
    }
    if selected {
        detail = if detail.is_empty() { "en uso".into() } else { format!("{detail} · en uso") };
    }
    let dg = p.layout_no_wrap(detail, egui::FontId::proportional(12.0), MUTED);
    p.with_clip_rect(Rect::from_min_size(pos2(x, rect.top() + 31.0), vec2(max_w, 17.0)))
        .galley(pos2(x, rect.top() + 31.0), dg, MUTED);

    // Nivel y marca a la derecha.
    let m = Rect::from_min_size(pos2(rect.right() - 108.0, rect.center().y - 2.0), vec2(70.0, 4.0));
    paint_hmeter(p, m, level, if input { GREEN } else { ACCENT });
    if selected {
        let c = pos2(rect.right() - 20.0, rect.center().y);
        p.add(egui::Shape::line(
            vec![c + vec2(-6.0, 0.5), c + vec2(-2.0, 4.5), c + vec2(6.0, -4.5)],
            Stroke::new(2.4, ACCENT_HI),
        ));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if selected { format!("{} (en uso)", d.name) } else { format!("Usar {}", d.name) })
        .clicked()
}
