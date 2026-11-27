//! "Mis clips": galeria de los clips guardados con miniaturas y un reproductor
//! dentro de Kyfa (sin abrir la carpeta ni otro programa). Tambien se elige
//! aqui la carpeta donde se guardan, con el selector de carpetas de Windows.

use super::theme::*;
use super::widgets::*;
use super::{App, Page};
use crate::config::Config;
use crate::core::{ClipFile, Level};
use crate::media::{self, ClipMeta, Player};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Layout,
    Margin, Rect, RichText, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Miniatura ya subida a la GPU.
struct Thumb {
    tex: Option<TextureHandle>,
    duration: f64,
}

/// Genera miniaturas en un hilo aparte (una a la vez, sin trabar la interfaz).
struct Loader {
    tx: Sender<(PathBuf, PathBuf)>,
    done: Arc<Mutex<Vec<(PathBuf, ClipMeta)>>>,
    asked: HashSet<PathBuf>,
}

impl Loader {
    fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel::<(PathBuf, PathBuf)>();
        let done = Arc::new(Mutex::new(Vec::new()));
        let out = done.clone();
        std::thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || {
                for (ffmpeg, clip) in rx {
                    let meta = media::probe(&ffmpeg, &clip);
                    out.lock().unwrap().push((clip, meta));
                    ctx.request_repaint();
                }
            })
            .ok();
        Self { tx, done, asked: HashSet::new() }
    }
}

#[derive(Default)]
pub(crate) struct Library {
    clips: Vec<ClipFile>,
    listed: Option<(Instant, String)>,
    thumbs: HashMap<PathBuf, Thumb>,
    loader: Option<Loader>,
    player: Option<Player>,
    tex: Option<TextureHandle>,
    seq: u64,
    volume: Option<f32>,
    confirm_delete: Option<PathBuf>,
    /// Posicion mientras se arrastra la barra (0..1).
    scrub: Option<f32>,
    /// Clip pedido desde otra pagina: se abre al entrar.
    pending: Option<PathBuf>,
    /// Volumen antes de silenciar el reproductor.
    unmute: Option<f32>,
}

impl Library {
    pub(crate) fn invalidate(&mut self) {
        self.listed = None;
    }

    /// Detiene el reproductor (al salir de la pagina).
    pub(crate) fn stop(&mut self) {
        if let Some(p) = self.player.as_mut() {
            p.pause();
        }
    }
}

/// Para que se usa la carpeta que se esta eligiendo.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FolderTarget {
    Clips,
    Buffer,
}

pub(crate) type FolderSlot = Arc<Mutex<Option<Option<PathBuf>>>>;

impl App {
    /// Abre el selector de carpetas de Windows (en otro hilo: no traba la app).
    pub(crate) fn pick_folder(&mut self, ctx: &egui::Context, target: FolderTarget, current: &str) {
        if self.folder_pick.is_some() {
            return;
        }
        let owner = crate::platform::foreground_window();
        let slot: FolderSlot = Arc::new(Mutex::new(None));
        let (out, init, ctx) = (slot.clone(), PathBuf::from(current), ctx.clone());
        let title = match target {
            FolderTarget::Clips => "Elige dónde guardar tus clips",
            FolderTarget::Buffer => "Elige la carpeta temporal de la grabación",
        };
        std::thread::spawn(move || {
            let r = crate::platform::pick_folder(owner, &init, title);
            *out.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
        self.folder_pick = Some((target, slot));
    }

    /// Aplica la carpeta elegida cuando el dialogo se cierra.
    pub(crate) fn poll_folder_pick(&mut self, cfg: &mut Config) {
        let Some((target, slot)) = &self.folder_pick else { return };
        let Some(result) = slot.lock().unwrap().take() else { return };
        let target = *target;
        self.folder_pick = None;
        let Some(path) = result else { return };
        let text = path.to_string_lossy().into_owned();
        match target {
            FolderTarget::Clips => {
                if cfg.clip.output_dir != text {
                    cfg.clip.output_dir = text.clone();
                    self.invalidate_recent();
                    self.library.invalidate();
                    self.core.log.push(Level::Ok, format!("Los clips se guardarán en {text}"));
                }
            }
            FolderTarget::Buffer => cfg.clip.buffer_dir = text,
        }
    }

    /// Abre un clip en el reproductor de "Mis clips".
    pub(crate) fn play_clip(&mut self, path: PathBuf) {
        self.page = Page::Library;
        self.library.pending = Some(path);
    }

    fn open_player(&mut self, cfg: &Config, path: PathBuf) {
        let ffmpeg = match media::ffmpeg_path(&cfg.clip.ffmpeg_path) {
            Ok(f) => f,
            Err(e) => {
                self.core.log.push(Level::Err, format!("No se puede reproducir: {e}"));
                return;
            }
        };
        let lib = &mut self.library;
        let duration = lib.thumbs.get(&path).map(|t| t.duration).unwrap_or(0.0);
        let volume = *lib.volume.get_or_insert(0.8);
        lib.player = None; // detiene el anterior antes de abrir otro
        lib.tex = None;
        lib.seq = 0;
        lib.scrub = None;
        lib.player = Some(Player::open(ffmpeg, path, duration, volume));
    }

    fn sync_library(&mut self, ctx: &egui::Context, cfg: &Config) {
        let dir = cfg.clip.output_dir.clone();
        let lib = &mut self.library;
        let stale = lib
            .listed
            .as_ref()
            .is_none_or(|(t, d)| *d != dir || t.elapsed() > Duration::from_secs(3));
        if stale {
            lib.clips = crate::core::recent_clips(Path::new(&dir), usize::MAX);
            lib.listed = Some((Instant::now(), dir));
            let live: HashSet<&PathBuf> = lib.clips.iter().map(|c| &c.path).collect();
            lib.thumbs.retain(|p, _| live.contains(p));
            if lib.player.as_ref().is_some_and(|p| !p.path.exists()) {
                lib.player = None;
            }
        }
        // Miniaturas que faltan (las mas nuevas primero).
        if let Ok(ffmpeg) = media::ffmpeg_path(&cfg.clip.ffmpeg_path) {
            let loader = lib.loader.get_or_insert_with(|| Loader::new(ctx.clone()));
            for c in &lib.clips {
                if !lib.thumbs.contains_key(&c.path) && loader.asked.insert(c.path.clone()) {
                    let _ = loader.tx.send((ffmpeg.clone(), c.path.clone()));
                }
            }
        }
        if let Some(loader) = lib.loader.as_mut() {
            for (path, meta) in loader.done.lock().unwrap().drain(..) {
                let tex = meta.thumb.as_ref().map(|rgba| {
                    // Opaco (alfa 255): premultiplicado es igual y evita convertir cada pixel.
                    let img = egui::ColorImage::from_rgba_premultiplied(
                        [media::THUMB_W as usize, media::THUMB_H as usize],
                        rgba,
                    );
                    ctx.load_texture(format!("thumb-{}", path.display()), img, egui::TextureOptions::LINEAR)
                });
                // Sin miniatura (archivo a medio escribir): se reintenta luego.
                if tex.is_none() {
                    loader.asked.remove(&path);
                }
                if let Some(p) = lib.player.as_mut() {
                    if p.path == path && p.duration <= 0.0 {
                        p.duration = meta.duration;
                    }
                }
                lib.thumbs.insert(path, Thumb { tex, duration: meta.duration });
            }
        }
        // Cuadro nuevo del reproductor.
        if let Some(p) = lib.player.as_mut() {
            p.poll();
            if let Some((seq, rgba)) = p.frame_since(lib.seq) {
                lib.seq = seq;
                // Opaco (alfa 255): premultiplicado es igual y evita convertir cada pixel.
                let img = egui::ColorImage::from_rgba_premultiplied(
                    [media::VIDEO_W as usize, media::VIDEO_H as usize],
                    &rgba,
                );
                match lib.tex.as_mut() {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => lib.tex = Some(ctx.load_texture("player", img, egui::TextureOptions::LINEAR)),
                }
            }
            if p.is_playing() {
                // Repintar en cada refresco de la pantalla (vsync): con un temporizador
                // de 15 ms los cuadros de 60 fps salian a destiempo y se veian a saltos.
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn page_library(&mut self, ui: &mut Ui, cfg: &mut Config) {
        let ctx = ui.ctx().clone();
        self.sync_library(&ctx, cfg);
        // Solo en desarrollo: KYFA_PLAY=1 abre el primer clip en silencio (capturas).
        if cfg!(debug_assertions)
            && std::env::var_os("KYFA_PLAY").is_some()
            && self.library.player.is_none()
            && self.library.pending.is_none()
        {
            if let Some(c) = self.library.clips.first() {
                if self.library.thumbs.contains_key(&c.path) {
                    self.library.volume = Some(0.0);
                    self.library.pending = Some(c.path.clone());
                }
            }
        }
        if let Some(path) = self.library.pending.take() {
            self.open_player(cfg, path);
        }

        self.folder_card(ui, cfg);
        ui.add_space(super::pages::GAP);

        if self.library.player.is_some() {
            self.player_card(ui);
            ui.add_space(super::pages::GAP);
        }

        let clips = self.library.clips.clone();
        if clips.is_empty() {
            card(ui, |ui| {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(16), SURFACE_2);
                    clip_glyph(ui.painter(), r.shrink(16.0), FAINT);
                    ui.add_space(8.0);
                    ui.label(RichText::new("Aún no hay clips en esta carpeta").font(semibold(16.0)).color(TEXT));
                    ui.label(muted(format!(
                        "Activa los clips y pulsa {} cuando pase algo bueno.",
                        cfg.hotkeys.save_clip
                    )));
                });
                ui.add_space(18.0);
            });
            return;
        }

        let playing = self.library.player.as_ref().map(|p| p.path.clone());
        let mut open = None;
        responsive_grid(ui, clips.len(), 230.0, 14.0, |ui, i| {
            if let Some(p) = self.clip_tile(ui, &clips[i], playing.as_ref() == Some(&clips[i].path)) {
                open = Some(p);
            }
        });
        if let Some(p) = open {
            self.open_player(cfg, p);
            // Sube al reproductor.
            ui.scroll_to_rect(Rect::from_min_size(ui.min_rect().min, vec2(1.0, 1.0)), Some(Align::TOP));
        }
    }

    fn folder_card(&mut self, ui: &mut Ui, cfg: &mut Config) {
        let total: u64 = self.library.clips.iter().map(|c| c.size).sum();
        let n = self.library.clips.len();
        let picking = self.folder_pick.is_some();
        let ctx = ui.ctx().clone();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(11), ACCENT_SOFT);
                folder_glyph(ui.painter(), r.shrink(11.0), ACCENT_HI);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, "Abrir en el Explorador", Kind::Ghost, true, 32.0).clicked() {
                        let _ = std::fs::create_dir_all(&cfg.clip.output_dir);
                        crate::core::open_path(Path::new(&cfg.clip.output_dir));
                    }
                    let label = if picking { "Eligiendo…" } else { "Cambiar carpeta" };
                    if button_sized(ui, label, Kind::Primary, !picking, 32.0)
                        .on_hover_text("Elige la carpeta con el explorador de archivos")
                        .clicked()
                    {
                        self.pick_folder(&ctx, FolderTarget::Clips, &cfg.clip.output_dir);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new(format!(
                                    "{n} clip{} · {}",
                                    if n == 1 { "" } else { "s" },
                                    fmt_size(total)
                                ))
                                .font(semibold(15.0))
                                .color(TEXT),
                            );
                            ui.add(egui::Label::new(small_muted(&cfg.clip.output_dir)).truncate())
                                .on_hover_text(&cfg.clip.output_dir);
                        });
                    });
                });
            });
        });
    }

    fn player_card(&mut self, ui: &mut Ui) {
        let mut close = false;
        let mut reveal = None;
        let mut external = None;
        card(ui, |ui| {
            let lib = &mut self.library;
            let Some(p) = lib.player.as_mut() else { return };
            let name = p.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, "Cerrar", Kind::Secondary, true, 30.0)
                        .on_hover_text("Cerrar el reproductor")
                        .clicked()
                    {
                        close = true;
                    }
                    if button_sized(ui, "Abrir con…", Kind::Ghost, true, 30.0)
                        .on_hover_text("Abrir con el reproductor del sistema")
                        .clicked()
                    {
                        external = Some(p.path.clone());
                    }
                    if button_sized(ui, "Mostrar en carpeta", Kind::Ghost, true, 30.0).clicked() {
                        reveal = Some(p.path.clone());
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let title = media::friendly_name(&name).unwrap_or(name.clone());
                        ui.add(egui::Label::new(RichText::new(title).font(semibold(16.0)).color(TEXT)).truncate())
                            .on_hover_text(&name);
                    });
                });
            });
            ui.add_space(8.0);

            // Video 16:9 (sin pasar de 560 px de alto).
            let w = ui.available_width();
            let h = (w * 9.0 / 16.0).min(560.0);
            let vw = h * 16.0 / 9.0;
            let (row, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            let rect = Rect::from_center_size(row.center(), vec2(vw, h));
            let resp = ui.interact(rect, ui.make_persistent_id("player-video"), Sense::click());
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(12), Color32::BLACK);
            if let Some(tex) = &lib.tex {
                egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                    .corner_radius(12)
                    .paint_at(ui, rect);
            } else {
                ui.put(Rect::from_center_size(rect.center(), vec2(28.0, 28.0)), egui::Spinner::new().color(ACCENT_HI));
            }
            let painter = ui.painter();
            if !p.is_playing() {
                painter.rect_filled(rect, CornerRadius::same(12), Color32::from_black_alpha(90));
                play_badge(painter, rect.center(), 34.0, resp.hovered());
            }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                p.toggle();
            }
            // Espacio: reproducir / pausar.
            if ui.input(|i| i.key_pressed(egui::Key::Space)) && !ui.ctx().egui_wants_keyboard_input() {
                p.toggle();
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let icon = if p.is_playing() {
                    "⏸"
                } else if p.ended() {
                    "⟲"
                } else {
                    "▶"
                };
                if button_sized(ui, icon, Kind::Primary, true, 34.0)
                    .on_hover_text(if p.is_playing() { "Pausar (Espacio)" } else { "Reproducir (Espacio)" })
                    .clicked()
                {
                    p.toggle();
                }
                let dur = p.duration;
                let pos = match lib.scrub {
                    Some(f) => f as f64 * dur,
                    None => p.position(),
                };
                ui.label(
                    RichText::new(format!("{} / {}", media::fmt_time(pos), media::fmt_time(dur)))
                        .font(mono(13.0))
                        .color(MUTED),
                );
                // Volumen a la derecha, la barra de tiempo ocupa el resto.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut v = lib.volume.unwrap_or(0.8);
                    let mut scrub_v = None;
                    if let Some(f) = seek_bar(ui, v, 96.0, true, &mut scrub_v) {
                        v = f;
                    }
                    if let Some(f) = scrub_v {
                        v = f;
                    }
                    let muted_now = v <= 0.001;
                    if super::pages::speaker_button(ui, muted_now, "el clip").clicked() {
                        v = if muted_now { lib.unmute.unwrap_or(0.8).max(0.1) } else { 0.0 };
                        if !muted_now {
                            lib.unmute = lib.volume;
                        }
                    }
                    if Some(v) != lib.volume {
                        lib.volume = Some(v);
                        p.set_volume(v);
                    }
                    let bar_w = ui.available_width() - 6.0;
                    let frac = if dur > 0.0 { (pos / dur) as f32 } else { 0.0 };
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if let Some(f) = seek_bar(ui, frac, bar_w.max(60.0), dur > 0.0, &mut lib.scrub) {
                            p.seek(f as f64 * dur);
                        }
                    });
                });
            });
        });
        if close {
            self.library.player = None;
            self.library.tex = None;
        }
        if let Some(p) = reveal {
            crate::core::reveal_path(&p);
        }
        if let Some(p) = external {
            self.library.stop();
            crate::core::open_path(&p);
        }
    }

    /// Tarjeta de un clip. Devuelve la ruta si se pidio reproducirlo.
    fn clip_tile(&mut self, ui: &mut Ui, c: &ClipFile, playing: bool) -> Option<PathBuf> {
        let mut open = None;
        let w = ui.available_width();
        let img_h = (w * 9.0 / 16.0).round();
        let (tex, duration) = self
            .library
            .thumbs
            .get(&c.path)
            .map(|t| (t.tex.clone(), t.duration))
            .unwrap_or((None, 0.0));
        let mut delete = false;
        Frame::new()
            .fill(SURFACE)
            .corner_radius(CornerRadius::same(CARD_RADIUS))
            .stroke(if playing { Stroke::new(1.5, ACCENT) } else { Stroke::NONE })
            .show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.0;
                let (rect, resp) = ui.allocate_exact_size(vec2(w, img_h), Sense::click());
                let hovered = resp.hovered();
                let top = CornerRadius { nw: CARD_RADIUS, ne: CARD_RADIUS, sw: 0, se: 0 };
                let p = ui.painter();
                p.rect_filled(rect, top, SURFACE_2);
                match tex.as_ref() {
                    Some(tex) => egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                        .corner_radius(top)
                        .paint_at(ui, rect),
                    None => clip_glyph(ui.painter(), Rect::from_center_size(rect.center(), vec2(30.0, 24.0)), FAINT),
                }
                let p = ui.painter();
                if hovered {
                    p.rect_filled(rect, top, Color32::from_black_alpha(70));
                    play_badge(p, rect.center(), 22.0, true);
                }
                if let Some(d) = Some(duration).filter(|d| *d > 0.0) {
                    let txt = media::fmt_time(d);
                    let g = p.layout_no_wrap(txt, semibold(11.5), TEXT);
                    let r = Rect::from_min_size(
                        pos2(rect.right() - g.size().x - 18.0, rect.bottom() - 28.0),
                        vec2(g.size().x + 12.0, 20.0),
                    );
                    p.rect_filled(r, CornerRadius::same(6), Color32::from_black_alpha(180));
                    p.galley(r.center() - g.size() / 2.0, g, TEXT);
                }
                if playing {
                    let r = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(104.0, 22.0));
                    p.rect_filled(r, CornerRadius::same(11), ACCENT);
                    p.text(r.center(), Align2::CENTER_CENTER, "Reproduciendo", semibold(11.5), ON_ACCENT);
                }
                if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Reproducir aquí").clicked() {
                    open = Some(c.path.clone());
                }

                Frame::new().inner_margin(Margin { left: 14, right: 10, top: 10, bottom: 10 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let title = media::friendly_name(&c.name).unwrap_or_else(|| c.name.clone());
                    ui.add(egui::Label::new(RichText::new(title).font(semibold(14.0)).color(TEXT)).truncate())
                        .on_hover_text(&c.name);
                    ui.horizontal(|ui| {
                        ui.label(small_muted(format!("{} · {}", fmt_size(c.size), fmt_ago(c.modified))));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if self.library.confirm_delete.as_ref() == Some(&c.path) {
                                return;
                            }
                            if icon_button(ui, IconKind::Trash, "Enviar a la Papelera").clicked() {
                                self.library.confirm_delete = Some(c.path.clone());
                            }
                            if icon_button(ui, IconKind::Folder, "Mostrar en la carpeta").clicked() {
                                crate::core::reveal_path(&c.path);
                            }
                        });
                    });
                    if self.library.confirm_delete.as_ref() == Some(&c.path) {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("¿Enviar a la Papelera?").size(12.5).color(TEXT));
                            if button_sized(ui, "Eliminar", Kind::Danger, true, 26.0).clicked() {
                                delete = true;
                            }
                            if button_sized(ui, "Cancelar", Kind::Ghost, true, 26.0).clicked() {
                                self.library.confirm_delete = None;
                            }
                        });
                    }
                });
            });
        if delete {
            self.delete_clip(&c.path);
        }
        open
    }

    fn delete_clip(&mut self, path: &Path) {
        self.library.confirm_delete = None;
        if self.library.player.as_ref().is_some_and(|p| p.path == path) {
            self.library.player = None; // libera el archivo antes de moverlo
            self.library.tex = None;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match crate::platform::recycle(path) {
            Ok(()) => self.core.log.push(Level::Info, format!("Clip enviado a la Papelera: {name}")),
            Err(e) => self.core.log.push(Level::Err, format!("No se pudo eliminar {name}: {e}")),
        }
        self.library.invalidate();
        self.invalidate_recent();
    }
}

/// Barra de tiempo. Devuelve la posicion (0..1) al soltarla o al hacer clic.
fn seek_bar(ui: &mut Ui, frac: f32, width: f32, enabled: bool, scrub: &mut Option<f32>) -> Option<f32> {
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0), sense);
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 12.0, 5.0));
    let at = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0);
    let mut out = None;
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.is_pointer_button_down_on() {
            *scrub = Some(at(pos.x));
        }
    }
    if resp.drag_stopped() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            out = Some(at(pos.x));
        } else {
            out = *scrub;
        }
        *scrub = None;
    }
    let f = scrub.unwrap_or(frac).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(3), SURFACE_3);
    let done = Rect::from_min_max(track.min, pos2(track.left() + track.width() * f, track.bottom()));
    p.rect_filled(done, CornerRadius::same(3), ACCENT);
    let hot = resp.hovered() || resp.dragged();
    p.circle_filled(pos2(done.right(), track.center().y), if hot { 7.5 } else { 6.0 }, Color32::from_rgb(0xF4, 0xF5, 0xF8));
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    out
}

/// Circulo con el triangulo de "reproducir".
fn play_badge(p: &egui::Painter, c: egui::Pos2, r: f32, hot: bool) {
    p.circle_filled(c, r, if hot { ACCENT_HI } else { Color32::from_rgba_unmultiplied(0x15, 0x17, 0x1C, 200) });
    let k = r * 0.42;
    let col = if hot { ON_ACCENT } else { TEXT };
    p.add(Shape::convex_polygon(
        vec![c + vec2(-k * 0.7, -k), c + vec2(k * 1.05, 0.0), c + vec2(-k * 0.7, k)],
        col,
        Stroke::NONE,
    ));
}

#[derive(Clone, Copy)]
enum IconKind {
    Trash,
    Folder,
}

/// Boton pequeno con un icono dibujado.
fn icon_button(ui: &mut Ui, kind: IconKind, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let hov = resp.hovered();
    let p = ui.painter();
    if hov {
        p.rect_filled(rect, CornerRadius::same(8), SURFACE_2);
    }
    let r = rect.shrink(8.0);
    let col = match (kind, hov) {
        (IconKind::Trash, true) => RED,
        (_, true) => ACCENT_HI,
        _ => MUTED,
    };
    match kind {
        IconKind::Folder => folder_glyph(p, r, col),
        IconKind::Trash => {
            let s = Stroke::new(1.4, col);
            let lid = r.top() + r.height() * 0.2;
            p.line_segment([pos2(r.left(), lid), pos2(r.right(), lid)], s);
            p.line_segment([pos2(r.center().x - 2.5, r.top()), pos2(r.center().x + 2.5, r.top())], s);
            let body = Rect::from_min_max(pos2(r.left() + 1.5, lid), pos2(r.right() - 1.5, r.bottom()));
            p.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Middle);
        }
    }
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint)
}

/// Carpeta dibujada con lineas.
pub(crate) fn folder_glyph(p: &egui::Painter, r: Rect, color: Color32) {
    let s = Stroke::new(1.6, color);
    let (l, t, rr, b) = (r.left(), r.top() + r.height() * 0.12, r.right(), r.bottom() - r.height() * 0.08);
    let tab = l + r.width() * 0.4;
    let pts = vec![
        pos2(l, b),
        pos2(l, t),
        pos2(tab - 2.0, t),
        pos2(tab + 1.0, t + r.height() * 0.16),
        pos2(rr, t + r.height() * 0.16),
        pos2(rr, b),
    ];
    p.add(Shape::closed_line(pts, s));
}

/// Claqueta / clip de video.
pub(crate) fn clip_glyph(p: &egui::Painter, r: Rect, color: Color32) {
    let s = Stroke::new(1.6, color);
    p.rect_stroke(r, CornerRadius::same(3), s, StrokeKind::Middle);
    let c = r.center();
    let k = r.height() * 0.22;
    p.add(Shape::convex_polygon(
        vec![c + vec2(-k * 0.8, -k), c + vec2(k, 0.0), c + vec2(-k * 0.8, k)],
        color,
        Stroke::NONE,
    ));
}
