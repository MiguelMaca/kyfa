//! Estado y acciones compartidas por la interfaz y los atajos globales.

use crate::config::{self, Config};
use crate::eq;
use crate::model::{EngineStatus, MonitorInfo, SetupState, Snapshot};
use crate::platform::{self, Recorder};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Err,
}

#[derive(Clone)]
pub struct LogEntry {
    pub id: u64,
    pub at: Instant,
    pub level: Level,
    pub msg: String,
    /// Archivo relacionado (p. ej. el clip recien guardado) para "Abrir".
    pub path: Option<PathBuf>,
}

#[derive(Default)]
pub struct Log {
    q: Mutex<VecDeque<LogEntry>>,
    next: AtomicU64,
}

impl Log {
    pub fn push(&self, level: Level, msg: impl Into<String>) {
        self.push_with(level, msg, None);
    }
    pub fn push_with(&self, level: Level, msg: impl Into<String>, path: Option<PathBuf>) {
        let mut q = self.q.lock().unwrap();
        q.push_back(LogEntry {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            at: Instant::now(),
            level,
            msg: msg.into(),
            path,
        });
        while q.len() > 100 {
            q.pop_front();
        }
    }
    pub fn entries(&self) -> Vec<LogEntry> {
        self.q.lock().unwrap().iter().cloned().collect()
    }
}

pub type Notify = Arc<dyn Fn(Level, String, Option<PathBuf>) + Send + Sync>;

/// Latido de un hilo de trabajo: el supervisor lo reemplaza si deja de latir
/// (p. ej. una llamada de Windows que se quedo colgada al despertar).
pub struct Beat(AtomicU64);

fn epoch() -> Instant {
    static E: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *E.get_or_init(Instant::now)
}

impl Default for Beat {
    fn default() -> Self {
        let b = Beat(AtomicU64::new(0));
        b.beat();
        b
    }
}

impl Beat {
    pub fn beat(&self) {
        self.0.store(epoch().elapsed().as_millis() as u64, Ordering::Relaxed);
    }
    /// Tiempo desde el ultimo latido.
    pub fn age(&self) -> std::time::Duration {
        let now = epoch().elapsed().as_millis() as u64;
        std::time::Duration::from_millis(now.saturating_sub(self.0.load(Ordering::Relaxed)))
    }
}

/// Miniaturas de las pantallas (las genera un hilo aparte).
#[derive(Default, Clone)]
pub struct Previews {
    pub generation: u64,
    pub monitors: Vec<MonitorInfo>,
    /// (ancho, alto, RGBA) por monitor, mismo orden que `monitors`.
    pub images: Vec<Option<(u32, u32, Vec<u8>)>>,
}

/// Resumen del buffer de clips para la interfaz.
#[derive(Clone, Default)]
pub struct ClipStatus {
    pub recording: bool,
    /// Segundos grabados disponibles (hasta la duracion del clip).
    pub buffered: f32,
    pub target: u32,
    pub mix_peak: f32,
    /// Fuentes de audio que se estan grabando (0 = el clip saldria mudo).
    pub audio_sources: u32,
    pub saving: u32,
    pub audio_warning: Option<String>,
    /// Los ajustes de video cambiaron desde que se inicio el buffer.
    pub needs_restart: bool,
    pub monitor: Option<MonitorInfo>,
    pub encoder: String,
}

pub struct Core {
    pub cfg: Arc<Mutex<Config>>,
    pub snap: Arc<Mutex<Snapshot>>,
    pub log: Arc<Log>,
    pub recorder: Mutex<Option<Recorder>>,
    /// Se incrementa cuando cambian los atajos para que el hilo de hotkeys los re-registre.
    pub hotkey_version: AtomicU32,
    pub previews: Arc<Mutex<Previews>>,
    previews_busy: Arc<AtomicBool>,
    pub engine: Arc<Mutex<EngineStatus>>,
    /// Progreso de "Crear dispositivo Kyfa".
    pub setup: Arc<Mutex<SetupState>>,
    /// Interruptor de clips: el usuario los quiere activos. El supervisor
    /// mantiene la grabacion viva mientras este encendido (tras suspender el
    /// equipo, si ffmpeg se cierra solo...).
    clips_on: AtomicBool,
}

impl Core {
    pub fn new(cfg: Config) -> Self {
        let clips_on = AtomicBool::new(cfg.clip.auto_start);
        Self {
            clips_on,
            cfg: Arc::new(Mutex::new(cfg)),
            snap: Arc::new(Mutex::new(Snapshot::default())),
            log: Arc::new(Log::default()),
            recorder: Mutex::new(None),
            hotkey_version: AtomicU32::new(1),
            previews: Arc::new(Mutex::new(Previews::default())),
            previews_busy: Arc::new(AtomicBool::new(false)),
            engine: Arc::new(Mutex::new(EngineStatus::default())),
            setup: Arc::new(Mutex::new(SetupState::Idle)),
        }
    }

    pub fn save_cfg(&self) {
        self.cfg.lock().unwrap().save();
    }

    fn notifier(&self) -> Notify {
        let log = self.log.clone();
        Arc::new(move |lvl, m, p| log.push_with(lvl, m, p))
    }

    /// Revisa si ffmpeg sigue vivo; si murio, lo informa una sola vez.
    pub fn is_recording(&self) -> bool {
        let mut slot = self.recorder.lock().unwrap();
        match slot.as_ref() {
            Some(r) if r.is_alive() => true,
            Some(r) => {
                let why = r.exit_reason();
                *slot = None;
                let again = if self.clips_on() { " Se reactivará sola en unos segundos." } else { "" };
                self.log.push(Level::Err, format!("La grabación de clips se detuvo. {why}{again}"));
                false
            }
            None => false,
        }
    }

    pub fn clip_status(&self) -> ClipStatus {
        let recording = self.is_recording();
        let cfg = self.cfg.lock().unwrap().clip.clone();
        let slot = self.recorder.lock().unwrap();
        let mut st = ClipStatus {
            recording,
            target: cfg.seconds,
            ..Default::default()
        };
        if let Some(r) = slot.as_ref() {
            let used = r.config();
            st.target = used.seconds;
            st.buffered = r.started().elapsed().as_secs_f32().min(used.seconds as f32);
            st.mix_peak = r.mix_peak();
            st.audio_sources = r.audio_sources();
            st.saving = r.saving();
            st.audio_warning = r.audio_warning();
            // "Sin elegir" equivale a la pantalla que el grabador resolvio al iniciar.
            let mut wanted = cfg.clone();
            if wanted.monitor_device.is_empty() {
                wanted.monitor_device = r.monitor().device.clone();
            }
            let mut running = used.clone();
            running.monitor_device = r.monitor().device.clone();
            st.needs_restart = running.video_key() != wanted.video_key();
            st.monitor = Some(r.monitor().clone());
            st.encoder = r.encoder().to_string();
        }
        st
    }

    pub fn start_recording(&self) {
        let mut slot = self.recorder.lock().unwrap();
        if slot.as_ref().is_some_and(|r| r.is_alive()) {
            return;
        }
        *slot = None; // libera un grabador muerto antes de crear otro
        match Recorder::start(self.cfg.clone(), self.snap.clone(), self.notifier()) {
            Ok(r) => *slot = Some(r),
            Err(e) => {
                // El supervisor reintenta solo: no se repite el mismo aviso.
                let msg = format!("No se pudieron activar los clips: {e}");
                if self.log.entries().last().is_none_or(|l| l.msg != msg) {
                    self.log.push(Level::Err, msg);
                }
            }
        }
    }

    pub fn stop_recording(&self) {
        self.recorder.lock().unwrap().take();
    }

    pub fn restart_recording(&self) {
        self.recorder.lock().unwrap().take();
        self.start_recording();
    }

    /// Solo para capturas del diseno: los clips quedan apagados sin tocar la config.
    pub fn suspend_clips_for_shot(&self) {
        self.clips_on.store(false, Ordering::Relaxed);
    }

    /// Estado del interruptor de clips (lo que quiere el usuario).
    pub fn clips_on(&self) -> bool {
        self.clips_on.load(Ordering::Relaxed)
    }

    /// Enciende o apaga los clips. Se recuerda para la proxima vez que se abra Kyfa.
    pub fn set_clips(&self, on: bool) {
        self.clips_on.store(on, Ordering::Relaxed);
        {
            let mut c = self.cfg.lock().unwrap();
            if c.clip.auto_start != on {
                c.clip.auto_start = on;
                c.save();
            }
        }
        if on {
            self.start_recording();
        } else {
            self.stop_recording();
        }
    }

    pub fn toggle_buffer(&self) {
        let on = !self.clips_on();
        self.set_clips(on);
        self.log.push(Level::Info, if on { "Clips activados." } else { "Clips desactivados." });
    }

    pub fn save_clip(&self) {
        if !self.is_recording() {
            let msg = if self.clips_on() {
                "Los clips se están activando: espera un par de segundos."
            } else {
                "Los clips están desactivados: actívalos para poder guardar."
            };
            self.log.push(Level::Warn, msg);
            return;
        }
        let out_dir = self.cfg.lock().unwrap().clip.output_dir.clone();
        let slot = self.recorder.lock().unwrap();
        if let Some(r) = slot.as_ref() {
            if let Err(e) = r.save_clip(Path::new(&out_dir)) {
                self.log
                    .push(Level::Err, format!("No se pudo guardar el clip: {e}"));
            }
        }
    }

    pub fn toggle_mic(&self) {
        let muted = {
            let mut c = self.cfg.lock().unwrap();
            c.mic.muted = !c.mic.muted;
            c.mic.muted
        };
        self.log.push(
            Level::Info,
            if muted {
                "Microfono silenciado."
            } else {
                "Microfono activo."
            },
        );
    }

    /// Pide nuevas miniaturas de las pantallas (no bloquea; ignora si ya hay una en curso).
    pub fn refresh_previews(&self) {
        if self.previews_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let (busy, previews) = (self.previews_busy.clone(), self.previews.clone());
        std::thread::spawn(move || {
            let monitors = platform::list_monitors();
            let images = monitors
                .iter()
                .map(|m| platform::monitor_thumbnail(m, 360))
                .collect();
            let mut p = previews.lock().unwrap();
            p.generation += 1;
            p.monitors = monitors;
            p.images = images;
            drop(p);
            busy.store(false, Ordering::Release);
        });
    }

    /// Escribe el archivo de Equalizer APO e intenta enlazarlo desde su config.txt.
    pub fn apply_eq(&self) {
        if !cfg!(windows) {
            self.log.push(
                Level::Warn,
                "En Linux el ecualizador del sistema se hace con EasyEffects (PipeWire): Kyfa guarda tus bandas pero no las aplica.",
            );
            return;
        }
        let cfg = self.cfg.lock().unwrap().clone();
        let snap = self.snap.lock().unwrap().clone();
        let text = eq::apo_text(&snap.mic_name, &cfg.mic_eq, &snap.out_name, &cfg.output_eq);
        let path = config::eq_file_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, text) {
            self.log
                .push(Level::Err, format!("No se pudo escribir el EQ: {e}"));
            return;
        }
        let include = format!("Include: {}", path.display());
        let apo_cfg = PathBuf::from(r"C:\Program Files\EqualizerAPO\config\config.txt");
        // El Include que dejo AudioDeck (nombre anterior) aplicaria el EQ dos veces.
        let read = std::fs::read_to_string(&apo_cfg).map(|t| {
            let clean: Vec<&str> = t
                .lines()
                .filter(|l| !l.contains(config::LEGACY_EQ_FILE))
                .collect();
            (clean.join("\n"), clean.len() != t.lines().count())
        });
        match read {
            Ok((existing, had_legacy)) if existing.contains(&include) => {
                if had_legacy {
                    let _ = std::fs::write(&apo_cfg, format!("{}\n", existing.trim_end()));
                }
                self.log.push(Level::Ok, "Ecualizador actualizado.")
            }
            Ok((existing, _)) => {
                let new = format!("{}\n{}\n", existing.trim_end(), include);
                match std::fs::write(&apo_cfg, new) {
                    Ok(_) => self
                        .log
                        .push(Level::Ok, "EQ actualizado y enlazado en Equalizer APO."),
                    Err(_) => self.log.push(
                        Level::Warn,
                        format!(
                        "EQ escrito. Agrega esta linea a config.txt de Equalizer APO (requiere admin): {include}"
                    ),
                    ),
                }
            }
            Err(_) => self.log.push(
                Level::Warn,
                format!(
                "EQ escrito, pero no se encontro Equalizer APO. Instalalo y agrega a su config.txt: {include}"
            ),
            ),
        }
    }

    /// Cambia el dispositivo predeterminado de Windows (salida o entrada) sin
    /// bloquear la interfaz.
    pub fn make_default(&self, id: String, label: String) {
        let log = self.log.clone();
        std::thread::spawn(move || match platform::set_default_device(&id) {
            Ok(()) => log.push(Level::Ok, format!("Ahora usas {label}.")),
            Err(e) => log.push(Level::Err, format!("No se pudo cambiar a {label}: {e}")),
        });
    }

    /// Crea el dispositivo «Kyfa» (instala VB-CABLE si falta y lo renombra),
    /// lo pone como predeterminado de Windows y enciende el motor hacia la
    /// salida fisica que se estaba usando.
    pub fn create_onda_device(&self) {
        if matches!(*self.setup.lock().unwrap(), SetupState::Working(_)) {
            return;
        }
        let (cfg, snap, log, state) = (self.cfg.clone(), self.snap.clone(), self.log.clone(), self.setup.clone());
        // Salida fisica actual: a ella mandara Kyfa la mezcla.
        let physical_now = {
            let c = cfg.lock().unwrap();
            let s = snap.lock().unwrap();
            crate::model::physical_output(&s.outputs, &c.engine.output)
        };
        *state.lock().unwrap() = SetupState::Working("Preparando…".into());
        std::thread::spawn(move || {
            let fail = |m: String| {
                log.push(Level::Err, m.clone());
                *state.lock().unwrap() = SetupState::Failed(m);
            };
            if let Err(e) = platform::create_virtual_device(&state) {
                return fail(e);
            }
            *state.lock().unwrap() = SetupState::Working("Conectando Kyfa…".into());
            // El hilo de audio refresca la lista de dispositivos cada poco.
            let mut onda = None;
            for _ in 0..40 {
                onda = crate::model::onda_output(&snap.lock().unwrap().outputs).cloned();
                if onda.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            let Some(onda) = onda else {
                return fail("Kyfa se creó, pero Windows aún no lo muestra. Reinicia el equipo.".into());
            };
            {
                let mut c = cfg.lock().unwrap();
                c.engine.enabled = true;
                if c.engine.output.is_empty() {
                    c.engine.output = physical_now;
                }
                c.engine.buses = vec![onda.id.clone()];
                if c.engine.mic_out == onda.id {
                    c.engine.mic_out.clear();
                }
                c.save();
            }
            if let Err(e) = platform::set_default_device(&onda.id) {
                return fail(format!("Kyfa está creado, pero no se pudo poner como predeterminado: {e}"));
            }
            let m = "Listo: Windows suena por «Kyfa» y Kyfa lo manda a tus audífonos o bocina.".to_string();
            log.push(Level::Ok, m.clone());
            *state.lock().unwrap() = SetupState::Done(m);
        });
    }

    /// El dispositivo virtual se llamaba «Onda»: se renombra a «Kyfa» (y su
    /// punta de retorno). Renombrar no pide permisos de administrador.
    pub fn rename_legacy_device(&self, snap: &Snapshot) {
        let Some((render, capture)) = crate::model::find_cable(&snap.outputs, &snap.inputs) else {
            return;
        };
        let old = |n: &str| n.to_lowercase().starts_with("onda");
        let mut jobs = Vec::new();
        if old(&render.name) {
            jobs.push((render.id.clone(), "Kyfa"));
        }
        if let Some(c) = capture.filter(|c| old(&c.name)) {
            jobs.push((c.id.clone(), "Kyfa - retorno"));
        }
        if jobs.is_empty() {
            return;
        }
        let log = self.log.clone();
        std::thread::spawn(move || {
            for (id, name) in jobs {
                if let Err(e) = platform::rename_device(&id, name) {
                    log.push(Level::Warn, format!("No se pudo renombrar el dispositivo a «{name}»: {e}"));
                    return;
                }
            }
            log.push(Level::Ok, "Tu dispositivo de audio ahora se llama «Kyfa».");
        });
    }

    pub fn bump_hotkeys(&self) {
        self.hotkey_version.fetch_add(1, Ordering::Relaxed);
    }
}

/// Clip guardado en la carpeta de salida.
#[derive(Clone)]
pub struct ClipFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: SystemTime,
}

/// Los `n` clips mas recientes de la carpeta (los .part en curso no cuentan).
pub fn recent_clips(dir: &Path, n: usize) -> Vec<ClipFile> {
    let mut v: Vec<ClipFile> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "mp4" {
                return None;
            }
            let m = e.metadata().ok()?;
            Some(ClipFile {
                name: path.file_name()?.to_string_lossy().into_owned(),
                size: m.len(),
                modified: m.modified().ok()?,
                path,
            })
        })
        .collect();
    v.sort_by(|a, b| b.modified.cmp(&a.modified));
    v.truncate(n);
    v
}

/// Abre un archivo o carpeta con la aplicacion predeterminada.
pub fn open_path(p: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(p).spawn();
    }
    #[cfg(target_os = "linux")]
    crate::sys_linux::open(p);
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = p;
}

/// Muestra el archivo seleccionado en el Explorador.
pub fn reveal_path(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", p.display()))
            .spawn();
    }
    #[cfg(target_os = "linux")]
    crate::sys_linux::reveal(p);
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = p;
}
