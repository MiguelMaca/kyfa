//! Replay buffer en Linux: ffmpeg graba la pantalla (x11grab) y el audio
//! (PulseAudio/PipeWire) en segmentos de 1 s en disco, igual que en Windows.
//! Guardar un clip une los ultimos segmentos sin recodificar.
//!
//! Audio: modo "Sistema" graba el monitor de las salidas elegidas (o el de la
//! predeterminada); el modo "por programa" no existe en Linux y graba lo mismo.
//! Con "Tu voz en los clips" se agrega el microfono.
//!
//! En sesiones Wayland, x11grab solo ve las ventanas de XWayland: para grabar
//! la pantalla completa hay que iniciar sesion en X11.

use crate::clips::{self, ring_segments, SEG_SECONDS};
use crate::config::{ClipAudioSource, ClipCfg, Config};
use crate::core::{Level, Notify};
use crate::model::{MonitorInfo, Snapshot};
use crate::monitors_linux;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

pub struct Recorder {
    child: Mutex<Child>,
    ffmpeg: PathBuf,
    buffer_dir: PathBuf,
    notify: Notify,
    warning: Option<String>,
    sources: u32,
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
        return if p.is_file() { Ok(p) } else { Err(format!("ffmpeg no existe en '{c}'")) };
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent().map(|d| d.join("ffmpeg")).filter(|p| p.is_file()) {
            return Ok(p);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("ffmpeg");
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err("no se encontro ffmpeg (instalalo con tu gestor de paquetes, p. ej. `sudo apt install ffmpeg`)".into())
}

/// Pantalla configurada; si ya no existe, la principal.
pub fn resolve_monitor(c: &ClipCfg) -> Option<MonitorInfo> {
    let list = monitors_linux::list();
    list.iter()
        .find(|m| !c.monitor_device.is_empty() && m.device == c.monitor_device)
        .or_else(|| list.iter().find(|m| m.primary))
        .or(list.first())
        .cloned()
}

/// Codificador en Linux: NVENC si se pide (o "auto" con NVIDIA), si no x264.
pub fn resolve_encoder(encoder: &str) -> &'static str {
    match encoder {
        "nvenc" => "nvenc",
        "auto" if Path::new("/proc/driver/nvidia/version").exists() => "nvenc",
        _ => "x264",
    }
}

/// Fuentes de PulseAudio a grabar: (nombre de la fuente, ganancia).
pub fn audio_inputs(cfg: &Config, snap: &Snapshot) -> Vec<(String, f32)> {
    let mut v = Vec::new();
    let present = |id: &String| snap.outputs.is_empty() || snap.outputs.iter().any(|d| &d.id == id);
    let ids: Vec<&String> = cfg.clip.devices.iter().filter(|id| present(id)).collect();
    if ids.is_empty() {
        v.push(("@DEFAULT_MONITOR@".to_string(), cfg.clip.system_gain));
    } else {
        for id in ids {
            v.push((format!("{id}.monitor"), cfg.clip.system_gain));
        }
    }
    if cfg.mic.clip_audio && !cfg.mic.muted {
        let mic = if cfg.mic.device.is_empty() { "@DEFAULT_SOURCE@".to_string() } else { cfg.mic.device.clone() };
        v.push((mic, cfg.mic.clip_gain));
    }
    v
}

fn s(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}

pub fn record_args(c: &ClipCfg, buffer_dir: &Path, m: &MonitorInfo, audio: &[(String, f32)], enc: &str) -> Vec<String> {
    let fps = c.fps.clamp(10, 144);
    let br = c.bitrate_mbps.clamp(2, 100);
    let mut a = s(&["-hide_banner", "-loglevel", "warning", "-nostats", "-y", "-thread_queue_size", "1024"]);
    a.extend(monitors_linux::grab_input(m, fps));
    for (src, _) in audio {
        a.extend(s(&["-thread_queue_size", "1024", "-f", "pulse", "-ac", "2", "-ar", "48000", "-i"]));
        a.push(src.clone());
    }
    // Audio: cada fuente con su ganancia y todas mezcladas en una pista.
    let mut graph = String::new();
    for (i, (_, g)) in audio.iter().enumerate() {
        graph.push_str(&format!("[{}:a]volume={:.3}[a{i}];", i + 1, g.max(0.0)));
    }
    if !audio.is_empty() {
        for i in 0..audio.len() {
            graph.push_str(&format!("[a{i}]"));
        }
        graph.push_str(&format!("amix=inputs={}:normalize=0:dropout_transition=0[aout]", audio.len()));
        a.push("-filter_complex".into());
        a.push(graph);
        a.extend(s(&["-map", "0:v:0", "-map", "[aout]"]));
    } else {
        a.extend(s(&["-map", "0:v:0"]));
    }

    match enc {
        "nvenc" => a.extend(s(&["-c:v", "h264_nvenc", "-preset", "p4", "-tune", "ll", "-rc", "vbr", "-forced-idr", "1"])),
        _ => a.extend(s(&["-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency"])),
    }
    a.extend(s(&["-pix_fmt", "yuv420p"]));
    a.extend([
        "-b:v".into(),
        format!("{br}M"),
        "-maxrate".into(),
        format!("{}M", br + br / 2),
        "-bufsize".into(),
        format!("{}M", br * 2),
        "-g".into(),
        (fps * SEG_SECONDS).to_string(),
        "-force_key_frames".into(),
        format!("expr:gte(t,n_forced*{SEG_SECONDS})"),
    ]);
    if !audio.is_empty() {
        a.extend(s(&["-c:a", "aac", "-b:a", "160k", "-ar", "48000"]));
    }
    a.extend(s(&["-f", "segment", "-segment_format", "mpegts"]));
    a.extend([
        "-segment_time".into(),
        SEG_SECONDS.to_string(),
        "-segment_wrap".into(),
        ring_segments(c.seconds).to_string(),
        buffer_dir.join("seg%03d.ts").to_string_lossy().into_owned(),
    ]);
    a
}

impl Recorder {
    pub fn start(cfg: Arc<Mutex<Config>>, snap: Arc<Mutex<Snapshot>>, notify: Notify) -> Result<Self, String> {
        let full = cfg.lock().unwrap().clone();
        let c = full.clip.clone();
        let ffmpeg = find_ffmpeg(&c.ffmpeg_path)?;
        let monitor = resolve_monitor(&c).ok_or("no se detecto ninguna pantalla")?;
        let encoder = resolve_encoder(&c.encoder);
        let audio = audio_inputs(&full, &snap.lock().unwrap());

        let buffer_dir = PathBuf::from(&c.buffer_dir);
        std::fs::create_dir_all(&buffer_dir).map_err(|e| format!("carpeta del buffer: {e}"))?;
        for e in std::fs::read_dir(&buffer_dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            if name.starts_with("seg") && name.ends_with(".ts") {
                let _ = std::fs::remove_file(&p);
            }
        }
        std::fs::create_dir_all(&c.output_dir).map_err(|e| format!("carpeta de clips: {e}"))?;

        let log = std::fs::File::create(buffer_dir.join("ffmpeg.log")).map_err(|e| e.to_string())?;
        let child = Command::new(&ffmpeg)
            .args(record_args(&c, &buffer_dir, &monitor, &audio, encoder))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .spawn()
            .map_err(|e| format!("no se pudo ejecutar ffmpeg: {e}"))?;

        let mut warning = None;
        if c.audio_source == ClipAudioSource::Categories {
            warning = Some("En Linux el audio de los clips es el de todo el sistema (no se puede separar por programa).".into());
        }
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") {
            warning = Some("Sesión Wayland: la grabación de pantalla solo ve las apps de XWayland. Inicia sesión en X11 para grabar todo.".into());
        }

        Ok(Recorder {
            child: Mutex::new(child),
            ffmpeg,
            buffer_dir,
            notify,
            warning,
            sources: audio.len() as u32,
            saving: Arc::new(AtomicU32::new(0)),
            started: Instant::now(),
            cfg: c,
            monitor,
            encoder,
        })
    }

    pub fn is_alive(&self) -> bool {
        matches!(self.child.lock().unwrap().try_wait(), Ok(None))
    }

    /// Ultimas lineas utiles de ffmpeg.log (para explicar por que se detuvo).
    pub fn exit_reason(&self) -> String {
        let mut text = String::new();
        if let Ok(mut f) = std::fs::File::open(self.buffer_dir.join("ffmpeg.log")) {
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            let _ = f.seek(SeekFrom::Start(len.saturating_sub(2048)));
            let _ = f.read_to_string(&mut text);
        }
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        match lines.iter().rev().find(|l| l.to_lowercase().contains("error")).or(lines.last()) {
            Some(l) => format!("ffmpeg: {l}"),
            None => "Revisa ffmpeg.log en la carpeta del buffer.".into(),
        }
    }

    pub fn audio_warning(&self) -> Option<String> {
        self.warning.clone()
    }
    pub fn mix_peak(&self) -> f32 {
        0.0
    }
    pub fn audio_sources(&self) -> u32 {
        self.sources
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
        let (y, mo, d, h, mi, s) = crate::sys_linux::local_time();
        let out = clips::unique_path(out_dir, &clips::clip_name(y, mo, d, h, mi, s));
        let part = out.with_extension("mp4.part");

        let (ffmpeg, notify, dir) = (self.ffmpeg.clone(), self.notify.clone(), self.buffer_dir.clone());
        let saving = self.saving.clone();
        let out2 = out.clone();
        let wanted = self.cfg.seconds;
        let have = self.started.elapsed().as_secs() as u32;
        saving.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let res = Command::new(ffmpeg).args(clips::concat_args(&segs, &part)).current_dir(&dir).output();
            match res {
                Ok(o) if o.status.success() && std::fs::rename(&part, &out2).is_ok() => {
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
                        format!("ffmpeg fallo al unir el clip: {}", err.lines().last().unwrap_or("error desconocido")),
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
        if let Ok(mut c) = self.child.lock() {
            // SIGINT: ffmpeg cierra el segmento en curso limpiamente.
            unsafe {
                libc::kill(c.id() as i32, libc::SIGINT);
            }
            for _ in 0..40 {
                if matches!(c.try_wait(), Ok(Some(_))) {
                    return;
                }
                thread::sleep(std::time::Duration::from_millis(25));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argumentos_de_grabacion() {
        let c = ClipCfg::default();
        let m = MonitorInfo { device: "DP-1".into(), width: 1920, height: 1080, primary: true, ..Default::default() };
        let audio = vec![("@DEFAULT_MONITOR@".to_string(), 1.0), ("mic".to_string(), 0.5)];
        let a = record_args(&c, Path::new("/tmp/buf"), &m, &audio, "x264");
        let j = a.join(" ");
        assert!(j.contains("-f x11grab"));
        assert!(j.contains("-f pulse -ac 2 -ar 48000 -i @DEFAULT_MONITOR@"));
        assert!(j.contains("amix=inputs=2"));
        assert!(j.contains("libx264"));
        assert!(j.ends_with("seg%03d.ts"));
        let silent = record_args(&c, Path::new("/tmp/buf"), &m, &[], "nvenc").join(" ");
        assert!(!silent.contains("-c:a"));
        assert!(silent.contains("h264_nvenc"));
    }
}
