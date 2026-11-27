//! Replay buffer: ffmpeg (video por GPU) + mezclador de audio propio.
//!
//! RAM: el video no pasa por este proceso y los segmentos viven en disco. Aqui
//! solo hay <0.5 s de audio por fuente y un buffer de mezcla de 10 ms.
//!
//! Sincronia: el mezclador entrega a ffmpeg exactamente 48 000 muestras por
//! segundo de reloj real (aunque una fuente se atrase o se quede en silencio),
//! asi el audio dura lo mismo que el video y no se desfasa con el tiempo.

use crate::clips::{self, CaptureTarget, Vendor};
use crate::config::{ClipAudioSource, ClipCfg, Config};
use crate::core::{Level, Notify};
use crate::dsp::Resync;
use crate::loopback_win::{new_ring, Capture, Ring, Target, SAMPLE_RATE};
use crate::model::{app_key, auto_outputs, MonitorInfo, Snapshot};
use crate::monitors_win;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::MB_OK;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// ffmpeg de grabacion por encima de lo normal: con un juego (o emulador) usando
/// toda la CPU, a prioridad normal ddagrab perdia cuadros y el clip salia a saltos.
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
const CHANNELS: usize = 2;
/// Bloque de mezcla: 10 ms.
const BLOCK_FRAMES: usize = SAMPLE_RATE as usize / 100;
/// Colchon que se acumula antes de empezar a leer una fuente (absorbe jitter).
const PRIME_FRAMES: usize = SAMPLE_RATE as usize * 30 / 1000;
/// Si una fuente acumula mas que esto, se descarta lo viejo (latencia acotada).
const MAX_BACKLOG_FRAMES: usize = SAMPLE_RATE as usize * 120 / 1000;

pub struct Recorder {
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    child: Mutex<Child>,
    mixer: Option<JoinHandle<()>>,
    ffmpeg: PathBuf,
    buffer_dir: PathBuf,
    notify: Notify,
    audio_err: Arc<Mutex<Option<String>>>,
    mix_peak: Arc<AtomicU32>,
    /// Cuantas fuentes de audio se estan grabando ahora.
    sources: Arc<AtomicU32>,
    saving: Arc<AtomicU32>,
    started: Instant,
    cfg: ClipCfg,
    monitor: MonitorInfo,
    encoder: &'static str,
}

pub fn find_ffmpeg(configured: &str) -> Result<PathBuf, String> {
    let c = configured.trim().trim_matches('"');
    if !c.is_empty() {
        let p = PathBuf::from(c);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(format!("ffmpeg no existe en '{c}'"))
        };
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("ffmpeg.exe");
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("ffmpeg.exe");
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err("no se encontro ffmpeg.exe (ponlo junto a onda.exe, en el PATH, o indica la ruta en Clips > Avanzado)".into())
}

/// Pantalla configurada; si ya no existe, la principal.
pub fn resolve_monitor(c: &ClipCfg) -> Option<MonitorInfo> {
    let list = monitors_win::list();
    list.iter()
        .find(|m| !c.monitor_device.is_empty() && m.device == c.monitor_device)
        .or_else(|| {
            // Configuraciones viejas solo guardaban un indice.
            c.monitor_device
                .is_empty()
                .then(|| list.get(c.monitor as usize))
                .flatten()
        })
        .or_else(|| list.iter().find(|m| m.primary))
        .or(list.first())
        .cloned()
}

impl Recorder {
    pub fn start(cfg: Arc<Mutex<Config>>, snap: Arc<Mutex<Snapshot>>, notify: Notify) -> Result<Self, String> {
        let c = cfg.lock().unwrap().clip.clone();
        let ffmpeg = find_ffmpeg(&c.ffmpeg_path)?;
        let monitor = resolve_monitor(&c).ok_or("no se detecto ninguna pantalla")?;
        let vendor = Vendor::from_gpu_name(&monitor.gpu);
        let target = CaptureTarget {
            adapter: monitor.adapter,
            output: monitor.output,
            vendor,
        };
        let encoder = clips::resolve_encoder(&c.encoder, vendor);

        let buffer_dir = PathBuf::from(&c.buffer_dir);
        std::fs::create_dir_all(&buffer_dir).map_err(|e| format!("carpeta del buffer: {e}"))?;
        // Solo se borran los segmentos de una grabacion anterior. Antes se borraba
        // la carpeta entera: si alguien elegia una carpeta suya, se perdia todo.
        for e in std::fs::read_dir(&buffer_dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            if name.starts_with("seg") && name.ends_with(".ts") {
                let _ = std::fs::remove_file(&p);
            }
        }
        std::fs::create_dir_all(&c.output_dir).map_err(|e| format!("carpeta de clips: {e}"))?;

        let log = std::fs::File::create(buffer_dir.join("ffmpeg.log")).map_err(|e| e.to_string())?;
        let mut child = Command::new(&ffmpeg)
            .args(clips::record_args(&c, &buffer_dir, target))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .creation_flags(CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS)
            .spawn()
            .map_err(|e| format!("no se pudo ejecutar ffmpeg: {e}"))?;
        let stdin = child.stdin.take().ok_or("sin stdin de ffmpeg")?;

        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let audio_err = Arc::new(Mutex::new(None));
        let mix_peak = Arc::new(AtomicU32::new(0));
        let sources = Arc::new(AtomicU32::new(0));
        let mixer = {
            let (stop, alive, err, peak, n) =
                (stop.clone(), alive.clone(), audio_err.clone(), mix_peak.clone(), sources.clone());
            thread::Builder::new()
                .name("audio-mixer".into())
                .spawn(move || mixer_loop(stdin, cfg, snap, stop, alive, err, peak, n))
                .map_err(|e| e.to_string())?
        };

        Ok(Recorder {
            stop,
            alive,
            child: Mutex::new(child),
            mixer: Some(mixer),
            ffmpeg,
            buffer_dir,
            notify,
            audio_err,
            mix_peak,
            sources,
            saving: Arc::new(AtomicU32::new(0)),
            started: Instant::now(),
            cfg: c,
            monitor,
            encoder,
        })
    }

    pub fn is_alive(&self) -> bool {
        if !self.alive.load(Ordering::Relaxed) {
            return false;
        }
        match self.child.lock().unwrap().try_wait() {
            Ok(None) => true,
            _ => {
                self.alive.store(false, Ordering::Relaxed);
                false
            }
        }
    }

    /// Ultimas lineas utiles de ffmpeg.log (para explicar por que se detuvo).
    pub fn exit_reason(&self) -> String {
        let mut text = String::new();
        if let Ok(mut f) = std::fs::File::open(self.buffer_dir.join("ffmpeg.log")) {
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            let _ = f.seek(SeekFrom::Start(len.saturating_sub(2048)));
            let _ = f.read_to_string(&mut text);
        }
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.contains("Guessed Channel Layout"))
            .collect();
        match lines.iter().rev().find(|l| l.to_lowercase().contains("error")).or(lines.last()) {
            Some(l) => format!("ffmpeg: {l}"),
            None => "Revisa ffmpeg.log en la carpeta del buffer.".into(),
        }
    }

    pub fn audio_warning(&self) -> Option<String> {
        self.audio_err.lock().unwrap().clone()
    }
    pub fn mix_peak(&self) -> f32 {
        f32::from_bits(self.mix_peak.load(Ordering::Relaxed))
    }
    pub fn audio_sources(&self) -> u32 {
        self.sources.load(Ordering::Relaxed)
    }
    pub fn saving(&self) -> u32 {
        self.saving.load(Ordering::Relaxed)
    }
    pub fn started(&self) -> Instant {
        self.started
    }
    pub fn config(&self) -> &ClipCfg {
        &self.cfg
    }
    pub fn monitor(&self) -> &MonitorInfo {
        &self.monitor
    }
    pub fn encoder(&self) -> &'static str {
        self.encoder
    }

    /// Une los ultimos segmentos en un .mp4 (sin recodificar) en un hilo aparte.
    pub fn save_clip(&self, out_dir: &Path) -> Result<PathBuf, String> {
        let mut files = Vec::new();
        for e in std::fs::read_dir(&self.buffer_dir).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "ts") {
                if let Ok(m) = e.metadata() {
                    if m.len() > 0 {
                        if let Ok(t) = m.modified() {
                            files.push((p, t));
                        }
                    }
                }
            }
        }
        if files.len() < 2 {
            return Err("el buffer aun no tiene datos (espera un par de segundos)".into());
        }
        let segs = clips::select_segments(files, self.cfg.seconds);

        std::fs::create_dir_all(out_dir).map_err(|e| format!("carpeta de clips: {e}"))?;
        let t = unsafe { GetLocalTime() };
        let name = clips::clip_name(t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
        let out = clips::unique_path(out_dir, &name);
        // Se escribe con otro nombre y se renombra al final: nunca queda un .mp4 a medias.
        let part = out.with_extension("mp4.part");

        let (ffmpeg, notify, dir) = (self.ffmpeg.clone(), self.notify.clone(), self.buffer_dir.clone());
        let saving = self.saving.clone();
        let out2 = out.clone();
        let wanted = self.cfg.seconds;
        let have = self.started.elapsed().as_secs() as u32;
        saving.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let res = Command::new(ffmpeg)
                .args(clips::concat_args(&segs, &part))
                .current_dir(&dir)
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            match res {
                Ok(o) if o.status.success() && std::fs::rename(&part, &out2).is_ok() => {
                    unsafe {
                        let _ = MessageBeep(MB_OK);
                    }
                    let fname = out2.file_name().unwrap_or_default().to_string_lossy();
                    let msg = if have < wanted {
                        format!("Clip guardado ({have} s; el buffer aun no tenia {wanted} s): {fname}")
                    } else {
                        format!("Clip guardado: {fname}")
                    };
                    notify(Level::Ok, msg, Some(out2));
                }
                Ok(o) => {
                    let _ = std::fs::remove_file(&part);
                    let err = String::from_utf8_lossy(&o.stderr);
                    notify(
                        Level::Err,
                        format!(
                            "ffmpeg fallo al unir el clip: {}",
                            err.lines().last().unwrap_or("error desconocido")
                        ),
                        None,
                    );
                }
                Err(e) => notify(Level::Err, format!("No se pudo ejecutar ffmpeg: {e}"), None),
            }
            saving.fetch_sub(1, Ordering::Relaxed);
        });
        Ok(out)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // stdin es el audio: no se puede enviar 'q', asi que se termina ffmpeg.
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(j) = self.mixer.take() {
            let _ = j.join();
        }
    }
}

struct Source {
    ring: Ring,
    cap: Capture,
    gain: f32,
    /// Sigue el reloj de la fuente frente al reloj real (sin chasquidos por deriva).
    sync: Resync,
}

impl Source {
    /// Suma `out.len()` muestras de esta fuente a `out`. Si no hay suficientes
    /// datos (silencio en loopback, jitter), aporta lo que tenga y el resto es 0.
    fn mix_into(&mut self, out: &mut [f32]) {
        let mut r = self.ring.lock().unwrap();
        self.sync.read(&mut r, out, self.gain, true);
    }
}

#[allow(clippy::too_many_arguments)]
fn mixer_loop(
    mut stdin: ChildStdin,
    cfg: Arc<Mutex<Config>>,
    snap: Arc<Mutex<Snapshot>>,
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    err: Arc<Mutex<Option<String>>>,
    peak_out: Arc<AtomicU32>,
    active_sources: Arc<AtomicU32>,
) {
    let mut sources: HashMap<Target, Source> = HashMap::new();
    let mut rc = Reconcile::default();
    let mut last_reconcile: Option<Instant> = None;
    let mut mix = vec![0f32; BLOCK_FRAMES * CHANNELS];
    let mut bytes: Vec<u8> = Vec::with_capacity(BLOCK_FRAMES * CHANNELS * 2);
    let mut clock = Instant::now();
    let mut written: u64 = 0; // cuadros entregados desde `clock`
    let mut peak = 0.0f32;

    while !stop.load(Ordering::Relaxed) {
        if last_reconcile.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            reconcile(&mut sources, &mut rc, &cfg, &snap, &err, &active_sources);
            last_reconcile = Some(Instant::now());
        }

        // Cuantos bloques de 10 ms "debe" el mezclador segun el reloj real.
        let due = (clock.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as u64;
        let behind = due.saturating_sub(written);
        if behind > SAMPLE_RATE as u64 / 4 {
            // ffmpeg no leyo durante >250 ms (arranque o PC muy cargada): no se
            // intenta "recuperar" con una rafaga, se reinicia el reloj.
            clock = Instant::now();
            written = 0;
            continue;
        }
        if behind < BLOCK_FRAMES as u64 {
            let wait = (BLOCK_FRAMES as u64 - behind) as f64 / SAMPLE_RATE as f64;
            thread::sleep(Duration::from_secs_f64(wait.max(0.001)));
            continue;
        }

        mix.iter_mut().for_each(|s| *s = 0.0);
        for s in sources.values_mut() {
            s.mix_into(&mut mix);
        }

        bytes.clear();
        for m in &mix {
            peak = peak.max(m.abs());
            let v = (m.clamp(-1.0, 1.0) * 32767.0) as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        if stdin.write_all(&bytes).is_err() {
            alive.store(false, Ordering::Relaxed);
            break;
        }
        written += BLOCK_FRAMES as u64;
        peak_out.store(peak.to_bits(), Ordering::Relaxed);
        peak *= 0.93;
    }
}

/// Estado de reconciliacion de fuentes (reintentos y avisos).
#[derive(Default)]
struct Reconcile {
    /// Fuentes que fallaron hace poco: no se reintentan antes de esta hora.
    retry_at: HashMap<Target, Instant>,
    last_fail: Option<Instant>,
}

/// Que fuentes (y con que ganancia) deben grabarse segun la configuracion.
pub fn desired_sources(cfg: &Config, snap: &Snapshot) -> HashMap<Target, f32> {
    let mut desired: HashMap<Target, f32> = HashMap::new();
    match cfg.clip.audio_source {
        ClipAudioSource::System => {
            let present =
                |id: &String| snap.outputs.is_empty() || snap.outputs.iter().any(|d| &d.id == id);
            let mut ids: Vec<String> =
                cfg.clip.devices.iter().filter(|id| present(id)).cloned().collect();
            if ids.is_empty() {
                // Automatico (o los elegidos estan desconectados). Va por id para
                // reiniciar la captura si Windows cambia el predeterminado.
                ids = auto_outputs(&snap.outputs);
            }
            for id in ids {
                desired.insert(Target::Output(id), cfg.clip.system_gain);
            }
        }
        ClipAudioSource::Categories => {
            let mut wanted: HashMap<u32, f32> = HashMap::new();
            for s in &snap.sessions {
                if s.pid == 0 {
                    continue; // los sonidos del sistema no se pueden capturar por proceso
                }
                if cfg.clip_includes(&app_key(&s.exe), s.category, s.router) {
                    let gain = if s.router { 1.0 } else { cfg.cat(s.category).clip_gain };
                    wanted.insert(s.pid, gain);
                }
            }
            // Evitar capturar dos veces: "include tree" de un padre ya incluye a sus hijos.
            if wanted.len() > 1 {
                let parents = parent_map();
                let pids: Vec<u32> = wanted.keys().copied().collect();
                wanted.retain(|pid, _| !has_ancestor_in(*pid, &pids, &parents));
            }
            desired.extend(wanted.into_iter().map(|(p, g)| (Target::Process(p), g)));
        }
    }
    if cfg.mic.clip_audio {
        desired.insert(Target::Mic(cfg.mic.device.clone()), cfg.mic.clip_gain);
    }
    desired
}

/// Crea/elimina capturas segun la fuente de audio elegida para los clips.
/// Una captura que murio (dispositivo desconectado, Sonar reiniciado...) se
/// vuelve a crear a los 2 s.
fn reconcile(
    sources: &mut HashMap<Target, Source>,
    rc: &mut Reconcile,
    cfg: &Arc<Mutex<Config>>,
    snap: &Arc<Mutex<Snapshot>>,
    err: &Arc<Mutex<Option<String>>>,
    active: &Arc<AtomicU32>,
) {
    let cfg = cfg.lock().unwrap().clone();
    let desired = {
        let s = snap.lock().unwrap();
        desired_sources(&cfg, &s)
    };
    let now = Instant::now();

    sources.retain(|t, s| {
        if s.cap.finished() {
            rc.retry_at.insert(t.clone(), now + Duration::from_secs(2));
            rc.last_fail = Some(now);
            return false;
        }
        desired.contains_key(t)
    });
    rc.retry_at.retain(|t, at| *at > now && desired.contains_key(t));

    for (t, g) in desired {
        match sources.get_mut(&t) {
            Some(s) => s.gain = g,
            None if rc.retry_at.contains_key(&t) => {}
            None => {
                let ring = new_ring();
                let cap = Capture::start(t.clone(), ring.clone(), err.clone());
                sources.insert(
                    t,
                    Source {
                        ring,
                        cap,
                        gain: g,
                        sync: Resync::new(PRIME_FRAMES, MAX_BACKLOG_FRAMES),
                    },
                );
            }
        }
    }
    // Todo estable un rato: se quita el aviso viejo.
    if rc.last_fail.is_none_or(|t| t.elapsed() > Duration::from_secs(8)) {
        err.lock().unwrap().take();
    }
    active.store(sources.len() as u32, Ordering::Relaxed);
}

fn has_ancestor_in(pid: u32, set: &[u32], parents: &HashMap<u32, u32>) -> bool {
    let mut cur = pid;
    for _ in 0..32 {
        match parents.get(&cur) {
            Some(&p) if p != 0 && p != cur => {
                if set.contains(&p) {
                    return true;
                }
                cur = p;
            }
            _ => return false,
        }
    }
    false
}

fn parent_map() -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    unsafe {
        if let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(h, &mut e).is_ok() {
                loop {
                    map.insert(e.th32ProcessID, e.th32ParentProcessID);
                    if Process32NextW(h, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(h);
        }
    }
    map
}
