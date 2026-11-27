//! Interfaz de Kyfa (egui, renderer glow), modo nocturno.
//!
//! Diseno adaptable:
//! - Ventana ancha: barra lateral con las secciones (icono + nombre), el
//!   micro y Configuracion abajo; cada pagina tiene un encabezado con el estado
//!   de la grabacion y "Guardar clip".
//! - Ventana angosta (< 760 px): barra superior minima + barra inferior.
//! - Se redibuja ~15 veces por segundo (medidores) y nada si esta minimizada.

mod activity;
mod devices;
mod library;
mod pages;
mod settings;
#[cfg(debug_assertions)]
mod shot;
mod sources;
mod theme;
mod widgets;

use crate::config::Config;
use crate::core::{ClipFile, ClipStatus, Core};
use crate::model::{DevKind, EngineStatus, MonitorInfo, Snapshot};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Layout,
    Margin, Rect, RichText, Sense, Stroke, TextureHandle,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::*;
use widgets::*;

#[derive(PartialEq, Clone, Copy)]
pub(crate) enum Page {
    Mixer,
    Devices,
    Clips,
    Library,
    Sources,
    Eq,
    Activity,
    Settings,
}

impl Page {
    /// Grupos de la barra lateral: rotulo y sus secciones.
    const GROUPS: [(&'static str, &'static [Page]); 3] = [
        ("AUDIO", &[Page::Mixer, Page::Devices, Page::Eq]),
        ("CLIPS", &[Page::Clips, Page::Library, Page::Sources]),
        ("GENERAL", &[Page::Activity]),
    ];
    /// Pestanas de la barra inferior (ventanas angostas).
    const ALL: [Page; 8] = [
        Page::Mixer,
        Page::Devices,
        Page::Eq,
        Page::Clips,
        Page::Library,
        Page::Sources,
        Page::Activity,
        Page::Settings,
    ];
    fn title(self) -> &'static str {
        match self {
            Page::Mixer => "Mezcla",
            Page::Devices => "Dispositivos",
            Page::Clips => "Grabar clips",
            Page::Library => "Mis clips",
            Page::Sources => "Audio del clip",
            Page::Eq => "Ecualizador",
            Page::Activity => "Actividad",
            Page::Settings => "Configuración",
        }
    }
    fn short(self) -> &'static str {
        match self {
            Page::Mixer => "Mezcla",
            Page::Devices => "Equipo",
            Page::Clips => "Grabar",
            Page::Library => "Galería",
            Page::Sources => "Fuentes",
            Page::Eq => "EQ",
            Page::Activity => "Actividad",
            Page::Settings => "Ajustes",
        }
    }
    fn subtitle(self) -> &'static str {
        match self {
            Page::Mixer => "Volumen por categoría, a dónde suena cada una y qué programas están sonando",
            Page::Devices => "Audífonos, bocinas y micrófono, y el modo Kyfa virtual",
            Page::Clips => "Activa los clips y guarda los últimos segundos con un atajo",
            Page::Library => "Mira tus clips guardados sin salir de Kyfa y elige dónde se guardan",
            Page::Sources => "Qué dispositivos, programas o categorías se graban en los clips",
            Page::Eq => "Ecualizador de 5 bandas para tu voz y para lo que escuchas",
            Page::Activity => "Cambios de audio, clips guardados y errores",
            Page::Settings => "Inicio, atajos, carpeta de clips y opciones de audio",
        }
    }
}

/// Que atajo se esta capturando con el teclado.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum HotkeyField {
    SaveClip,
    ToggleBuffer,
    ToggleMic,
}

pub struct App {
    pub(crate) core: Arc<Core>,
    pub(crate) page: Page,
    dirty: bool,
    /// Texto de patrones en edicion por categoria (evita reescribir mientras se teclea).
    pub(crate) pattern_text: Vec<String>,
    /// Niveles suavizados de los medidores.
    levels: HashMap<String, f32>,
    pub(crate) previews: Vec<Option<TextureHandle>>,
    pub(crate) preview_monitors: Vec<MonitorInfo>,
    preview_gen: u64,
    preview_req: Option<Instant>,
    pub(crate) recent: Vec<ClipFile>,
    recent_at: Option<Instant>,
    pub(crate) capturing: Option<HotkeyField>,
    pub(crate) hotkeys_changed: bool,
    last_seen_log: u64,
    /// Avisos: hasta donde se leyeron y hasta donde se limpiaron (ids del log).
    pub(crate) seen_log: u64,
    pub(crate) cleared_log: u64,
    pub(crate) unread: usize,
    pub(crate) unread_err: bool,
    /// Ultima vez que el audio del clip tuvo sonido (para avisar si sigue mudo).
    pub(crate) last_sound: Option<Instant>,
    /// Dispositivo recien elegido (se muestra marcado hasta que Windows lo confirme).
    pub(crate) pending_out: Option<(String, Instant)>,
    pub(crate) pending_in: Option<(String, Instant)>,
    /// Estado del motor en este cuadro.
    pub(crate) engine: EngineStatus,
    /// Ya se reviso si el dispositivo virtual tiene el nombre viejo («Onda»).
    legacy_checked: bool,
    /// Galeria "Mis clips" (miniaturas y reproductor).
    pub(crate) library: library::Library,
    /// Selector de carpeta abierto: para que es y donde llega la respuesta.
    pub(crate) folder_pick: Option<(library::FolderTarget, library::FolderSlot)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, core: Arc<Core>) -> Self {
        theme::install(&cc.egui_ctx);
        let pattern_text = {
            let c = core.cfg.lock().unwrap();
            c.categories.iter().map(|c| c.patterns.join(", ")).collect()
        };
        core.refresh_previews();
        // Solo en desarrollo: KYFA_PAGE=clips abre directo esa pagina.
        let page = match std::env::var("KYFA_PAGE").as_deref() {
            Ok("devices") if cfg!(debug_assertions) => Page::Devices,
            Ok("eq") if cfg!(debug_assertions) => Page::Eq,
            Ok("clips") if cfg!(debug_assertions) => Page::Clips,
            Ok("library") if cfg!(debug_assertions) => Page::Library,
            Ok("sources") if cfg!(debug_assertions) => Page::Sources,
            Ok("activity") if cfg!(debug_assertions) => Page::Activity,
            Ok("settings") if cfg!(debug_assertions) => Page::Settings,
            _ => Page::Mixer,
        };
        Self {
            core,
            page,
            dirty: false,
            pattern_text,
            levels: HashMap::new(),
            previews: Vec::new(),
            preview_monitors: Vec::new(),
            preview_gen: 0,
            preview_req: None,
            recent: Vec::new(),
            recent_at: None,
            capturing: None,
            hotkeys_changed: false,
            last_seen_log: 0,
            seen_log: 0,
            cleared_log: 0,
            unread: 0,
            unread_err: false,
            last_sound: None,
            pending_out: None,
            pending_in: None,
            engine: EngineStatus::default(),
            legacy_checked: false,
            library: Default::default(),
            folder_pick: None,
        }
    }

    /// Nivel con caida suave (sube al instante, baja en ~0.6 s).
    pub(crate) fn level(&mut self, key: &str, target: f32, dt: f32) -> f32 {
        let v = self.levels.entry(key.to_string()).or_insert(0.0);
        let n = level_to_norm(*v);
        let tn = level_to_norm(target);
        if tn >= n {
            *v = target;
        } else {
            // Bajar en escala dB para que la caida se vea lineal.
            let new_n = (n - dt * 1.6).max(tn);
            *v = if new_n <= 0.0 {
                0.0
            } else {
                10f32.powf((new_n * 60.0 - 60.0) / 20.0)
            };
        }
        *v
    }

    /// Escribe la configuracion editada en el nucleo (para acciones inmediatas).
    pub(crate) fn commit(&mut self, cfg: &Config) {
        *self.core.cfg.lock().unwrap() = cfg.clone();
        self.dirty = true;
    }

    fn sync_previews(&mut self, ctx: &egui::Context) {
        let want = self.page == Page::Clips;
        if want
            && self
                .preview_req
                .is_none_or(|t| t.elapsed() > Duration::from_millis(2500))
        {
            self.core.refresh_previews();
            self.preview_req = Some(Instant::now());
        }
        let p = self.core.previews.lock().unwrap();
        if p.generation == self.preview_gen {
            return;
        }
        self.preview_gen = p.generation;
        self.preview_monitors = p.monitors.clone();
        self.previews = p
            .images
            .iter()
            .enumerate()
            .map(|(i, img)| {
                img.as_ref().map(|(w, h, rgba)| {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [*w as usize, *h as usize],
                        rgba,
                    );
                    // Reutilizar la textura existente evita parpadeos.
                    match self.previews.get_mut(i).and_then(|t| t.take()) {
                        Some(mut t) if t.size() == [*w as usize, *h as usize] => {
                            t.set(image, egui::TextureOptions::LINEAR);
                            t
                        }
                        _ => ctx.load_texture(format!("monitor-{i}"), image, egui::TextureOptions::LINEAR),
                    }
                })
            })
            .collect();
    }

    pub(crate) fn recent_clips(&mut self, dir: &str) -> &[ClipFile] {
        if self
            .recent_at
            .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
        {
            self.recent = crate::core::recent_clips(std::path::Path::new(dir), 6);
            self.recent_at = Some(Instant::now());
        }
        &self.recent
    }

    pub(crate) fn invalidate_recent(&mut self) {
        self.recent_at = None;
        self.library.invalidate();
    }

    /// Cambia de seccion (el reproductor se pausa al salir de "Mis clips").
    pub(crate) fn go(&mut self, page: Page) {
        if self.page == Page::Library && page != Page::Library {
            self.library.stop();
        }
        self.page = page;
        self.capturing = None;
    }

    /// Interruptor de clips: lo recuerda la configuracion y lo aplica el nucleo.
    pub(crate) fn set_clips(&mut self, cfg: &mut Config, on: bool) {
        cfg.clip.auto_start = on;
        self.commit(cfg);
        self.core.set_clips(on);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        shot::tick(&ctx);
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if !minimized {
            ctx.request_repaint_after(Duration::from_millis(66));
        }
        let dt = ctx.input(|i| i.stable_dt).min(0.2);

        let snap: Snapshot = self.core.snap.lock().unwrap().clone();
        let status = self.core.clip_status();
        let before: Config = self.core.cfg.lock().unwrap().clone();
        let mut cfg = before.clone();

        if status.recording && status.mix_peak > 0.003 {
            self.last_sound = Some(Instant::now());
        }

        // Un clip nuevo refresca la lista de recientes.
        let log = self.core.log.entries();
        if let Some(last) = log.last() {
            if last.id + 1 > self.last_seen_log {
                if log.iter().any(|e| e.id >= self.last_seen_log && e.path.is_some()) {
                    self.invalidate_recent();
                }
                self.last_seen_log = last.id + 1;
            }
        }

        if !self.legacy_checked && !snap.outputs.is_empty() {
            self.legacy_checked = true;
            if std::env::var_os("KYFA_SHOT").is_none() {
                self.core.rename_legacy_device(&snap);
            }
        }
        self.sync_unread(&log);
        self.sync_previews(&ctx);
        self.poll_folder_pick(&mut cfg);

        self.engine = self.core.engine.lock().unwrap().clone();

        let width = ctx.content_rect().width();
        let mobile = width < 760.0;
        if mobile {
            self.mobile_bar(ui, &status, &cfg);
            self.bottom_tabs(ui);
        } else {
            self.sidebar(ui, width, &status, &mut cfg, &snap);
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(Margin::ZERO))
            .show(ui, |ui| {
                let pad = if width < 600.0 { 14 } else { 30 };
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::new()
                            .inner_margin(Margin {
                                left: pad,
                                right: pad,
                                top: 22,
                                bottom: 36,
                            })
                            .show(ui, |ui| {
                                let mut draw = |ui: &mut egui::Ui| {
                                    self.page_header(ui, &status, &mut cfg);
                                    match self.page {
                                        Page::Mixer => self.page_mixer(ui, &mut cfg, &snap, dt),
                                        Page::Devices => self.page_devices(ui, &mut cfg, &snap, dt),
                                        Page::Sources => self.page_sources(ui, &mut cfg, &snap, &status, dt),
                                        Page::Clips => self.page_clips(ui, &mut cfg, &status, dt),
                                        Page::Library => self.page_library(ui, &mut cfg),
                                        Page::Eq => self.page_eq(ui, &mut cfg, &snap),
                                        Page::Activity => self.page_activity(ui, &log),
                                        Page::Settings => self.page_settings(ui, &mut cfg),
                                    }
                                };
                                // En ventanas muy anchas el contenido se centra.
                                let max_w = 1180.0;
                                let avail = ui.available_width();
                                if avail > max_w {
                                    ui.horizontal_top(|ui| {
                                        ui.add_space(((avail - max_w) / 2.0).floor());
                                        ui.vertical(|ui| {
                                            ui.set_width(max_w);
                                            draw(ui);
                                        });
                                    });
                                } else {
                                    draw(ui);
                                }
                            });
                    });
            });


        if cfg != before {
            *self.core.cfg.lock().unwrap() = cfg;
            self.dirty = true;
        }
        if self.hotkeys_changed {
            self.hotkeys_changed = false;
            self.core.bump_hotkeys();
        }
        // Guardar a disco al soltar el raton (no en cada cuadro del arrastre).
        if self.dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.core.save_cfg();
            self.dirty = false;
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.core.save_cfg();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }
}

impl App {
    /// Encabezado de cada pagina: titulo y descripcion, el interruptor de clips
    /// y "Guardar clip".
    fn page_header(&mut self, ui: &mut egui::Ui, status: &ClipStatus, cfg: &mut Config) {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(RichText::new(self.page.title()).font(semibold(26.0)).color(TEXT));
                if ui.available_width() > 560.0 {
                    ui.label(RichText::new(self.page.subtitle()).size(13.0).color(MUTED));
                }
            });
            // En ventanas angostas la barra superior ya tiene los clips.
            if ui.ctx().content_rect().width() < 760.0 {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let on = self.core.clips_on();
                if !on {
                    // Sin clips activos no hay nada que guardar: el boton los activa.
                    if button_sized(ui, "Activar clips", Kind::Primary, true, 36.0)
                        .on_hover_text(format!(
                            "Kyfa empieza a guardar en memoria los últimos {} s ({})",
                            cfg.clip.seconds, cfg.hotkeys.toggle_buffer
                        ))
                        .clicked()
                    {
                        self.set_clips(cfg, true);
                    }
                } else {
                    let ready = status.recording && status.saving == 0;
                    let save = if status.saving > 0 {
                        "Guardando…"
                    } else if status.recording {
                        "Guardar clip"
                    } else {
                        "Preparando…"
                    };
                    if button_sized(ui, save, Kind::Record, ready, 36.0)
                        .on_hover_text(format!("Guarda los últimos {} s ({})", status.target, cfg.hotkeys.save_clip))
                        .clicked()
                    {
                        self.core.save_clip();
                    }
                    let (_, color) = clip_state(on, status.recording);
                    let (r, _) = ui.allocate_exact_size(vec2(8.0, 24.0), Sense::hover());
                    led(ui.painter(), r.center(), 3.5, color, !status.recording || pulse(ui.ctx()) > 0.45);
                }
            });
        });
        ui.add_space(14.0);
        let r = ui.available_rect_before_wrap();
        ui.painter()
            .line_segment([pos2(r.left(), r.top()), pos2(r.right(), r.top())], Stroke::new(1.0, BORDER));
        ui.add_space(22.0);
    }

    /// Tarjeta de clips en la barra lateral: estado y su interruptor.
    fn sidebar_clips(&mut self, ui: &mut egui::Ui, status: &ClipStatus, cfg: &mut Config) {
        let on = self.core.clips_on();
        let (state, color) = clip_state(on, status.recording);
        Frame::new()
            .fill(SURFACE)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(9), SURFACE_2);
                    p.circle_stroke(r.center(), 7.5, Stroke::new(1.6, if on { color } else { FAINT }));
                    if on {
                        let a = if status.recording { pulse(ui.ctx()) } else { 0.6 };
                        p.circle_filled(r.center(), 4.0, color.gamma_multiply(a));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut v = on;
                        if toggle(ui, &mut v)
                            .on_hover_text(format!(
                                "{} los clips ({})",
                                if on { "Desactivar" } else { "Activar" },
                                cfg.hotkeys.toggle_buffer
                            ))
                            .changed()
                        {
                            self.set_clips(cfg, v);
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new("Clips").size(13.0).color(TEXT));
                            let sub = if on && status.recording {
                                format!("Últimos {} s", status.target)
                            } else if on {
                                state.to_string()
                            } else {
                                "Desactivados".to_string()
                            };
                            ui.add(egui::Label::new(RichText::new(sub).size(11.5).color(if on { MUTED } else { FAINT })).truncate());
                        });
                    });
                });
            });
    }

    /// Dispositivo de salida que se esta usando de verdad (el del motor si esta activo).
    pub(crate) fn current_output(&self, snap: &Snapshot) -> Option<(String, String)> {
        if self.engine.running && !self.engine.output_id.is_empty() {
            return Some((self.engine.output_id.clone(), self.engine.output_name.clone()));
        }
        snap.outputs.iter().find(|d| d.is_default).map(|d| (d.id.clone(), d.name.clone()))
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, _width: f32, _status: &ClipStatus, cfg: &mut Config, snap: &Snapshot) {
        egui::Panel::left("sidebar")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(232.0)
            .frame(
                Frame::new()
                    .fill(BAR)
                    .inner_margin(Margin { left: 12, right: 12, top: 20, bottom: 14 })
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                    logo(ui.painter(), r);
                    ui.add_space(2.0);
                    ui.label(RichText::new("Kyfa").font(semibold(19.0)).color(TEXT));
                });
                ui.add_space(14.0);
                for (label, pages) in Page::GROUPS {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new(label).font(semibold(10.5)).color(FAINT).extra_letter_spacing(1.2));
                    });
                    ui.add_space(2.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for &page in pages {
                        if self.nav_item(ui, page).clicked() {
                            self.go(page);
                        }
                    }
                    ui.spacing_mut().item_spacing.y = 8.0;
                }
                // Lo de abajo se dibuja de abajo hacia arriba.
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    if self.nav_item(ui, Page::Settings).clicked() {
                        self.go(Page::Settings);
                    }
                    ui.add_space(6.0);
                    self.sidebar_mic(ui, cfg, snap);
                    ui.add_space(4.0);
                    self.sidebar_clips(ui, _status, cfg);
                });
            });
    }

    fn nav_item(&self, ui: &mut egui::Ui, page: Page) -> egui::Response {
        let selected = self.page == page;
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
        let hovered = resp.hovered();
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, CornerRadius::same(RADIUS), SURFACE_2);
            // Marca de acento a la izquierda de la seccion elegida.
            let bar = Rect::from_center_size(pos2(rect.left() + 2.0, rect.center().y), vec2(3.0, 18.0));
            p.rect_filled(bar, CornerRadius::same(2), ACCENT);
        } else if hovered {
            p.rect_filled(rect, CornerRadius::same(RADIUS), SURFACE);
        }
        let g = Rect::from_center_size(pos2(rect.left() + 21.0, rect.center().y), vec2(18.0, 18.0));
        nav_glyph(p, g, page, if selected { ACCENT_HI } else { MUTED });
        p.text(
            pos2(rect.left() + 42.0, rect.center().y),
            Align2::LEFT_CENTER,
            page.title(),
            egui::FontId::proportional(14.0),
            if selected { Color32::from_rgb(0xF4, 0xF5, 0xF8) } else { Color32::from_rgb(0xC9, 0xCC, 0xD5) },
        );
        if page == Page::Activity && self.unread > 0 {
            badge(p, pos2(rect.right() - 18.0, rect.center().y), self.unread, self.unread_err);
        }
        resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(page.subtitle())
    }

    /// Tarjeta del micro abajo de la barra lateral: nombre y un interruptor.
    fn sidebar_mic(&mut self, ui: &mut egui::Ui, cfg: &mut Config, snap: &Snapshot) {
        let live = !cfg.mic.muted;
        Frame::new()
            .fill(SURFACE)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(9), SURFACE_2);
                    device_glyph(ui.painter(), r.shrink(7.0), DevKind::Mic, if live { GREEN } else { RED });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut on = live;
                        if toggle(ui, &mut on)
                            .on_hover_text(format!(
                                "{} el micrófono ({})",
                                if live { "Silenciar" } else { "Activar" },
                                cfg.hotkeys.toggle_mic
                            ))
                            .changed()
                        {
                            cfg.mic.muted = !on;
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new("Micrófono").size(13.0).color(TEXT));
                            let sub = if !live {
                                "Silenciado".to_string()
                            } else if snap.mic_ok {
                                short_device(&snap.mic_name)
                            } else {
                                "No se detecta".to_string()
                            };
                            ui.add(egui::Label::new(RichText::new(sub).size(11.5).color(if live { MUTED } else { RED })).truncate());
                        });
                    });
                });
            });
    }

    /// Barra superior minima para ventanas angostas.
    fn mobile_bar(&mut self, ui: &mut egui::Ui, status: &ClipStatus, cfg: &Config) {
        egui::Panel::top("topbar")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(BAR)
                    .inner_margin(Margin::symmetric(14, 10))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    logo(ui.painter(), r);
                    ui.label(RichText::new("Kyfa").font(semibold(18.0)).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let rec = status.recording;
                        if self.core.clips_on()
                            && button_sized(ui, "Guardar clip", Kind::Record, rec && status.saving == 0, 30.0)
                                .on_hover_text(format!("Guardar clip ({})", cfg.hotkeys.save_clip))
                                .clicked()
                        {
                            self.core.save_clip();
                        }
                        let mut on = self.core.clips_on();
                        if toggle(ui, &mut on).on_hover_text("Activar o desactivar los clips").changed() {
                            let mut c = cfg.clone();
                            self.set_clips(&mut c, on);
                        }
                        ui.label(RichText::new("Clips").size(12.5).color(MUTED));
                        if cfg.mic.muted {
                            pill(ui, "Mic off", RED, RED_SOFT);
                        }
                    });
                });
            });
    }

    /// Barra de secciones inferior para ventanas angostas.
    fn bottom_tabs(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("bottom-tabs")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(BAR)
                    .inner_margin(Margin::symmetric(4, 4))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .show(ui, |ui| {
                let w = ui.available_width() / Page::ALL.len() as f32;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for page in Page::ALL {
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
                        let sel = self.page == page;
                        let p = ui.painter();
                        if sel {
                            p.rect_filled(rect.shrink(3.0), CornerRadius::same(RADIUS), SURFACE_2);
                        } else if resp.hovered() {
                            p.rect_filled(rect.shrink(2.0), CornerRadius::same(RADIUS), SURFACE);
                        }
                        nav_glyph(
                            p,
                            Rect::from_center_size(rect.center() - vec2(0.0, 9.0), vec2(16.0, 16.0)),
                            page,
                            if sel { ACCENT_HI } else { MUTED },
                        );
                        p.text(
                            rect.center() + vec2(0.0, 9.0),
                            Align2::CENTER_CENTER,
                            page.short(),
                            egui::FontId::proportional(11.5),
                            if sel { TEXT } else { MUTED },
                        );
                        if page == Page::Activity && self.unread > 0 {
                            badge(p, rect.center() + vec2(16.0, -9.0), self.unread, self.unread_err);
                        }
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.go(page);
                        }
                    }
                });
            });
    }
}

/// Icono de cada seccion, dibujado con lineas.
fn nav_glyph(p: &egui::Painter, r: Rect, page: Page, color: Color32) {
    let s = Stroke::new(1.7, color);
    let (c, w, h) = (r.center(), r.width(), r.height());
    let at = |x: f32, y: f32| pos2(r.left() + x * w, r.top() + y * h);
    match page {
        Page::Mixer => {
            for (k, y) in [(0.2, 0.62), (0.5, 0.32), (0.8, 0.55)] {
                p.line_segment([at(k, 0.05), at(k, 0.95)], s);
                p.circle_filled(at(k, y), 2.6, color);
            }
        }
        Page::Devices => device_glyph(p, r, DevKind::Speakers, color),
        Page::Eq => {
            let pts = [at(0.0, 0.55), at(0.22, 0.55), at(0.38, 0.12), at(0.58, 0.9), at(0.74, 0.4), at(0.84, 0.55), at(1.0, 0.55)];
            p.add(egui::Shape::line(pts.to_vec(), s));
        }
        Page::Clips => {
            p.rect_stroke(Rect::from_min_max(at(0.0, 0.15), at(1.0, 0.85)), CornerRadius::same(3), s, egui::StrokeKind::Middle);
            p.add(egui::Shape::convex_polygon(vec![at(0.42, 0.35), at(0.68, 0.5), at(0.42, 0.65)], color, Stroke::NONE));
        }
        Page::Library => {
            let r2 = r.shrink(1.0);
            let (cw, ch) = (r2.width() * 0.44, r2.height() * 0.44);
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let min = pos2(r2.left() + x * (r2.width() - cw), r2.top() + y * (r2.height() - ch));
                p.rect_stroke(Rect::from_min_size(min, vec2(cw, ch)), CornerRadius::same(2), s, egui::StrokeKind::Middle);
            }
        }
        Page::Sources => {
            for (k, t) in [(0.1, 0.35), (0.3, 0.15), (0.5, 0.0), (0.7, 0.2), (0.9, 0.38)] {
                p.line_segment([at(k, 0.5 - (0.5 - t)), at(k, 0.5 + (0.5 - t))], s);
            }
        }
        Page::Activity => {
            let top = at(0.5, 0.08);
            let pts: Vec<egui::Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 12.0);
                    pos2(c.x - a.cos() * w * 0.32, top.y + h * 0.3 - a.sin() * h * 0.3 + h * 0.02)
                })
                .collect();
            p.add(egui::Shape::line(pts, s));
            p.line_segment([pos2(c.x - w * 0.32, top.y + h * 0.32), pos2(c.x - w * 0.32, at(0.0, 0.72).y)], s);
            p.line_segment([pos2(c.x + w * 0.32, top.y + h * 0.32), pos2(c.x + w * 0.32, at(0.0, 0.72).y)], s);
            p.line_segment([at(0.08, 0.74), at(0.92, 0.74)], s);
            p.circle_filled(at(0.5, 0.9), 1.8, color);
        }
        Page::Settings => {
            p.circle_stroke(c, w * 0.2, s);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * w * 0.32, c + d * w * 0.46], Stroke::new(2.4, color));
            }
            p.circle_stroke(c, w * 0.33, s);
        }
    }
}

/// Texto y color del estado de los clips.
pub(crate) fn clip_state(on: bool, recording: bool) -> (&'static str, Color32) {
    match (on, recording) {
        (true, true) => ("Clips activos", CORAL),
        (true, false) => ("Activando…", YELLOW),
        _ => ("Clips desactivados", FAINT),
    }
}

/// Numero de avisos sin leer (rojo si hay errores o advertencias).
fn badge(p: &egui::Painter, center: egui::Pos2, n: usize, alert: bool) {
    let text = if n > 9 { "9+".to_string() } else { n.to_string() };
    let r = Rect::from_center_size(center, vec2(if n > 9 { 24.0 } else { 18.0 }, 18.0));
    p.rect_filled(r, CornerRadius::same(9), if alert { RED } else { ACCENT });
    p.text(r.center(), Align2::CENTER_CENTER, text, semibold(11.0), BG);
}

/// Pulso suave 0.35..1 para indicadores de grabacion.
pub(crate) fn pulse(ctx: &egui::Context) -> f32 {
    let t = ctx.input(|i| i.time) as f32;
    0.675 + 0.325 * (t * 3.2).sin()
}
