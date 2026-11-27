//! Clips guardados: miniaturas, duracion y un reproductor dentro de Kyfa.
//!
//! Todo lo hace ffmpeg (el mismo que graba): decodifica a cuadros RGBA sin
//! comprimir y a audio f32, asi no hace falta ninguna biblioteca de video.
//! - Miniatura: un cuadro a 1 s del inicio, guardado en %APPDATA%\Onda\thumbs
//!   para no volver a generarlo.
//! - Reproductor: un ffmpeg para el video (1280x720, 60 fps) y otro para el
//!   audio. El reloj es el audio que ya sono: el video se muestra cuando le toca.
//!   Pausar o saltar a otro punto reinicia ambos en esa posicion.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

pub const THUMB_W: u32 = 320;
pub const THUMB_H: u32 = 180;
pub const VIDEO_W: u32 = 1280;
pub const VIDEO_H: u32 = 720;
/// Igual que los clips: a 30 fps un clip de 60 se veia entrecortado.
const VIDEO_FPS: f64 = 60.0;
const RATE: f64 = 48_000.0;

/// Miniatura y duracion de un clip.
#[derive(Clone, Default)]
pub struct ClipMeta {
    pub thumb: Option<Vec<u8>>,
    /// Segundos (0 = desconocida).
    pub duration: f64,
}

#[cfg(windows)]
use crate::engine_win::Playback;
#[cfg(target_os = "linux")]
use crate::sys_linux::Playback;

fn ffmpeg_cmd(ffmpeg: &Path) -> Command {
    let mut c = Command::new(ffmpeg);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// ffmpeg.exe configurado, junto a Kyfa o en el PATH.
pub fn ffmpeg_path(configured: &str) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        crate::recorder_win::find_ffmpeg(configured)
    }
    #[cfg(target_os = "linux")]
    {
        crate::recorder_linux::find_ffmpeg(configured)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = configured;
        Err("solo disponible en Windows y Linux".into())
    }
}

/// "Duration: 00:01:02.50," de la salida de ffmpeg, en segundos.
pub fn parse_duration(text: &str) -> Option<f64> {
    let i = text.find("Duration: ")? + "Duration: ".len();
    let t = text[i..].split(',').next()?.trim();
    let mut parts = t.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Filtro que encaja el video en `w`x`h` con barras negras (sin deformar).
fn fit(w: u32, h: u32) -> String {
    format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease:flags=bilinear,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"
    )
}

fn cache_file(clip: &Path) -> Option<PathBuf> {
    let m = std::fs::metadata(clip).ok()?;
    let secs = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    // FNV-1a de la ruta, el tamano y la fecha: si el archivo cambia, cambia la clave.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in clip.to_string_lossy().bytes().chain(m.len().to_le_bytes()).chain(secs.to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    Some(crate::config::base_dir().join("thumbs").join(format!("{h:016x}.bin")))
}

const MAGIC: &[u8; 4] = b"KTH1";

fn read_cache(path: &Path) -> Option<ClipMeta> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 20 || &b[..4] != MAGIC {
        return None;
    }
    let duration = f64::from_le_bytes(b[4..12].try_into().ok()?);
    let n = u32::from_le_bytes(b[12..16].try_into().ok()?) as usize;
    let thumb = (n == (THUMB_W * THUMB_H * 4) as usize && b.len() == 16 + n).then(|| b[16..].to_vec());
    Some(ClipMeta { thumb, duration })
}

fn write_cache(path: &Path, meta: &ClipMeta) {
    let mut b = MAGIC.to_vec();
    b.extend(meta.duration.to_le_bytes());
    let t = meta.thumb.as_deref().unwrap_or(&[]);
    b.extend((t.len() as u32).to_le_bytes());
    b.extend(t);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, b);
}

/// Miniatura y duracion (de la cache, o generadas con ffmpeg).
pub fn probe(ffmpeg: &Path, clip: &Path) -> ClipMeta {
    let cache = cache_file(clip);
    if let Some(m) = cache.as_deref().and_then(read_cache) {
        return m;
    }
    let size = (THUMB_W * THUMB_H * 4) as usize;
    let mut meta = ClipMeta::default();
    for at in ["1", "0"] {
        let out = ffmpeg_cmd(ffmpeg)
            .args(["-hide_banner", "-nostdin", "-ss", at, "-i"])
            .arg(clip)
            .args(["-frames:v", "1", "-an", "-vf", &fit(THUMB_W, THUMB_H)])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();
        let Ok(out) = out else { return meta };
        meta.duration = parse_duration(&String::from_utf8_lossy(&out.stderr)).unwrap_or(0.0);
        if out.stdout.len() >= size {
            meta.thumb = Some(out.stdout[..size].to_vec());
            break;
        }
    }
    // Un archivo a medio escribir no se guarda en cache (se reintenta luego).
    if let (Some(c), true) = (cache, meta.thumb.is_some()) {
        write_cache(&c, &meta);
    }
    meta
}

/// Ultimo cuadro decodificado (RGBA VIDEO_W x VIDEO_H).
#[derive(Default)]
pub struct FrameSlot {
    data: Mutex<Option<Vec<u8>>>,
    seq: AtomicU64,
}

impl FrameSlot {
    fn put(&self, f: Vec<u8>) {
        *self.data.lock().unwrap() = Some(f);
        self.seq.fetch_add(1, Ordering::Release);
    }
}

const A_STARTING: u8 = 0;
const A_PLAYING: u8 = 1;
/// Sin audio (el clip no tiene, o no hay salida): el reloj es el del sistema.
const A_NONE: u8 = 2;
const A_DONE: u8 = 3;

/// Estado compartido de una reproduccion en curso.
struct Clock {
    played: AtomicU64,
    audio: AtomicU8,
    /// Reloj del sistema cuando no hay audio que mande: (desde, segundos base).
    wall: Mutex<Option<(Instant, f64)>>,
    video_done: AtomicBool,
    stop: AtomicBool,
}

impl Clock {
    fn new() -> Self {
        Self {
            played: AtomicU64::new(0),
            audio: AtomicU8::new(A_STARTING),
            wall: Mutex::new(None),
            video_done: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        }
    }
    /// Segundos reproducidos desde que empezo esta reproduccion.
    fn elapsed(&self) -> f64 {
        if let Some((at, base)) = *self.wall.lock().unwrap() {
            return base + at.elapsed().as_secs_f64();
        }
        self.played.load(Ordering::Relaxed) as f64 / RATE
    }
    /// El audio ya no manda (se acabo o no hay): sigue el reloj del sistema.
    fn hand_over(&self, state: u8) {
        let mut w = self.wall.lock().unwrap();
        if w.is_none() {
            *w = Some((Instant::now(), self.played.load(Ordering::Relaxed) as f64 / RATE));
        }
        self.audio.store(state, Ordering::Relaxed);
    }
    fn finished(&self) -> bool {
        self.video_done.load(Ordering::Relaxed) && matches!(self.audio.load(Ordering::Relaxed), A_NONE | A_DONE)
    }
}

/// Procesos e hilos de una reproduccion (se detienen al soltarla).
struct Run {
    clock: Arc<Clock>,
    children: Vec<Child>,
    threads: Vec<JoinHandle<()>>,
    #[cfg(any(windows, target_os = "linux"))]
    _out: Option<Playback>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.clock.stop.store(true, Ordering::Relaxed);
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
        #[cfg(any(windows, target_os = "linux"))]
        drop(self._out.take());
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

pub struct Player {
    pub path: PathBuf,
    pub duration: f64,
    ffmpeg: PathBuf,
    frame: Arc<FrameSlot>,
    volume: Arc<AtomicU32>,
    run: Option<Run>,
    /// Posicion donde empezo la reproduccion actual.
    base: f64,
    /// Posicion en pausa.
    paused_at: f64,
    ended: bool,
}

impl Player {
    /// Abre un clip y empieza a reproducirlo.
    pub fn open(ffmpeg: PathBuf, path: PathBuf, duration: f64, volume: f32) -> Self {
        let mut p = Self {
            path,
            duration,
            ffmpeg,
            frame: Arc::new(FrameSlot::default()),
            volume: Arc::new(AtomicU32::new(volume.to_bits())),
            run: None,
            base: 0.0,
            paused_at: 0.0,
            ended: false,
        };
        p.start(0.0);
        p
    }

    pub fn is_playing(&self) -> bool {
        self.run.is_some()
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn position(&self) -> f64 {
        let t = match &self.run {
            Some(r) => self.base + r.clock.elapsed(),
            None => self.paused_at,
        };
        if self.duration > 0.0 {
            t.clamp(0.0, self.duration)
        } else {
            t.max(0.0)
        }
    }

    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    /// Cuadro nuevo desde `seen` (para subirlo como textura).
    pub fn frame_since(&self, seen: u64) -> Option<(u64, Vec<u8>)> {
        let seq = self.frame.seq.load(Ordering::Acquire);
        if seq == seen {
            return None;
        }
        // Se entrega el cuadro (no una copia): son 3.7 MB, 60 veces por segundo.
        self.frame.data.lock().unwrap().take().map(|f| (seq, f))
    }

    /// Llamar en cada cuadro de la interfaz: detecta el final del clip.
    pub fn poll(&mut self) {
        if self.run.as_ref().is_some_and(|r| r.clock.finished()) {
            self.run = None;
            self.paused_at = self.duration.max(self.paused_at);
            self.ended = true;
        }
    }

    pub fn pause(&mut self) {
        if self.run.is_some() {
            self.paused_at = self.position();
            self.run = None;
        }
    }

    pub fn play(&mut self) {
        if self.run.is_none() {
            let at = if self.ended { 0.0 } else { self.paused_at };
            self.start(at);
        }
    }

    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Salta a `t` segundos. En pausa solo muestra ese cuadro.
    pub fn seek(&mut self, t: f64) {
        let t = if self.duration > 0.0 { t.clamp(0.0, (self.duration - 0.05).max(0.0)) } else { t.max(0.0) };
        self.ended = false;
        if self.run.is_some() {
            self.run = None;
            self.start(t);
        } else {
            self.paused_at = t;
            self.still(t);
        }
    }

    /// Un solo cuadro (para la vista en pausa).
    fn still(&self, t: f64) {
        let (ffmpeg, path, frame) = (self.ffmpeg.clone(), self.path.clone(), self.frame.clone());
        thread::spawn(move || {
            let size = (VIDEO_W * VIDEO_H * 4) as usize;
            let out = ffmpeg_cmd(&ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss", &format!("{t:.3}"), "-i"])
                .arg(&path)
                .args(["-frames:v", "1", "-an", "-vf", &fit(VIDEO_W, VIDEO_H)])
                .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output();
            if let Ok(o) = out {
                if o.stdout.len() >= size {
                    frame.put(o.stdout[..size].to_vec());
                }
            }
        });
    }

    fn start(&mut self, at: f64) {
        self.ended = false;
        self.base = at;
        self.paused_at = at;
        let clock = Arc::new(Clock::new());
        let ss = format!("{at:.3}");
        let mut children = Vec::new();
        let mut threads = Vec::new();

        // Video: cuadros RGBA del tamano del reproductor.
        let video = ffmpeg_cmd(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss", &ss, "-i"])
            .arg(&self.path)
            .args(["-an", "-vf", &format!("fps={VIDEO_FPS},{}", fit(VIDEO_W, VIDEO_H))])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        match video {
            Ok(mut c) => {
                let out = c.stdout.take();
                children.push(c);
                let (clock, frame) = (clock.clone(), self.frame.clone());
                if let Some(out) = out {
                    threads.push(thread::spawn(move || video_loop(out, &clock, &frame)));
                }
            }
            Err(_) => clock.video_done.store(true, Ordering::Relaxed),
        }

        // Audio: f32 estereo 48 kHz hacia la salida predeterminada.
        #[cfg(any(windows, target_os = "linux"))]
        let mut out_stream = None;
        #[cfg(any(windows, target_os = "linux"))]
        {
            let audio = ffmpeg_cmd(&self.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss", &ss, "-i"])
                .arg(&self.path)
                .args(["-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            match audio {
                Ok(mut c) => {
                    let ring: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
                    let eof = Arc::new(AtomicBool::new(false));
                    if let Some(out) = c.stdout.take() {
                        let (clock, ring, eof) = (clock.clone(), ring.clone(), eof.clone());
                        threads.push(thread::spawn(move || audio_loop(out, &clock, &ring, &eof)));
                    }
                    children.push(c);
                    let (clock2, vol) = (clock.clone(), self.volume.clone());
                    let pb = Playback::start(Box::new(move |buf: &mut [f32]| {
                        let mut r = ring.lock().unwrap();
                        let take = buf.len().min(r.len()) & !1;
                        let g = f32::from_bits(vol.load(Ordering::Relaxed));
                        for (o, s) in buf.iter_mut().zip(r.drain(..take)) {
                            *o = s * g;
                        }
                        if take > 0 {
                            clock2.played.fetch_add(take as u64 / 2, Ordering::Relaxed);
                            if clock2.audio.load(Ordering::Relaxed) == A_STARTING {
                                clock2.audio.store(A_PLAYING, Ordering::Relaxed);
                            }
                        } else if eof.load(Ordering::Relaxed) && clock2.audio.load(Ordering::Relaxed) == A_PLAYING {
                            clock2.hand_over(A_DONE);
                        }
                    }));
                    out_stream = Some(pb);
                }
                Err(_) => clock.hand_over(A_NONE),
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        clock.hand_over(A_NONE);

        // Si la salida de audio no arranca, el video no se queda esperando.
        let watchdog = {
            let clock = clock.clone();
            thread::spawn(move || {
                let t0 = Instant::now();
                while !clock.stop.load(Ordering::Relaxed) && t0.elapsed() < Duration::from_millis(1500) {
                    if clock.audio.load(Ordering::Relaxed) != A_STARTING {
                        return;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                if clock.audio.load(Ordering::Relaxed) == A_STARTING {
                    clock.hand_over(A_NONE);
                }
            })
        };
        threads.push(watchdog);

        self.run = Some(Run {
            clock,
            children,
            threads,
            #[cfg(any(windows, target_os = "linux"))]
            _out: out_stream,
        });
    }
}

fn video_loop(mut out: impl Read, clock: &Clock, frame: &FrameSlot) {
    let size = (VIDEO_W * VIDEO_H * 4) as usize;
    let mut i: u64 = 0;
    loop {
        let mut buf = vec![0u8; size];
        if out.read_exact(&mut buf).is_err() {
            break;
        }
        let pts = i as f64 / VIDEO_FPS;
        i += 1;
        // El primer cuadro se muestra ya; los demas cuando el reloj llega.
        loop {
            if clock.stop.load(Ordering::Relaxed) {
                return;
            }
            let now = clock.elapsed();
            if now >= pts || i == 1 {
                break;
            }
            thread::sleep(Duration::from_secs_f64((pts - now).min(0.005)));
        }
        // Muy atrasado (la PC estuvo ocupada): se salta para alcanzar el audio.
        if i > 1 && clock.elapsed() - pts > 0.1 {
            continue;
        }
        frame.put(buf);
    }
    clock.video_done.store(true, Ordering::Relaxed);
}

fn audio_loop(mut out: impl Read, clock: &Clock, ring: &Mutex<VecDeque<f32>>, eof: &AtomicBool) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let mut total = 0usize;
    loop {
        // Colchon de 0.5 s: ffmpeg espera (no se decodifica todo de golpe).
        while ring.lock().unwrap().len() > RATE as usize {
            if clock.stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let n = match out.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        total += n;
        carry.extend_from_slice(&buf[..n]);
        let whole = carry.len() / 8 * 8; // cuadros estereo completos
        let mut r = ring.lock().unwrap();
        r.extend(carry[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        drop(r);
        carry.drain(..whole);
    }
    if total == 0 {
        clock.hand_over(A_NONE);
    }
    eof.store(true, Ordering::Relaxed);
}

/// Nombre amable a partir de clip_20261126_143205.mp4 -> "26 nov 2026 · 14:32".
pub fn friendly_name(file: &str) -> Option<String> {
    let s = file.strip_prefix("clip_")?;
    let (date, rest) = s.split_once('_')?;
    if date.len() != 8 || rest.len() < 4 {
        return None;
    }
    let y = &date[..4];
    let m: usize = date[4..6].parse().ok()?;
    let d: u32 = date[6..8].parse().ok()?;
    let (h, mi) = (&rest[..2], &rest[2..4]);
    h.parse::<u32>().ok()?;
    mi.parse::<u32>().ok()?;
    const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    let mon = MONTHS.get(m.checked_sub(1)?)?;
    Some(format!("{d} {mon} {y} · {h}:{mi}"))
}

/// 75.4 -> "1:15".
pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duracion_de_ffmpeg() {
        let t = "  Duration: 00:01:02.50, start: 0.000000, bitrate: 9000 kb/s";
        assert_eq!(parse_duration(t), Some(62.5));
        assert_eq!(parse_duration("nada"), None);
    }

    #[test]
    fn nombre_amable() {
        assert_eq!(friendly_name("clip_20261126_143205.mp4").as_deref(), Some("26 nov 2026 · 14:32"));
        assert_eq!(friendly_name("clip_20261126_143205_2.mp4").as_deref(), Some("26 nov 2026 · 14:32"));
        assert_eq!(friendly_name("video.mp4"), None);
        assert_eq!(fmt_time(75.4), "1:15");
    }
}
