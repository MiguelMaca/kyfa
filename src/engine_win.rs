//! Motor de audio de Kyfa: hace que Kyfa funcione "como un dispositivo".
//!
//! Igual que SteelSeries Sonar, los programas suenan por dispositivos VIRTUALES
//! (canales) en vez de hacerlo directo en los audifonos. Kyfa:
//!   1. escucha cada canal virtual (loopback del endpoint),
//!   2. los mezcla con el volumen general y el EQ (por software, sin Equalizer APO),
//!   3. reproduce el resultado en el dispositivo fisico elegido (audifonos o bocina).
//! Cambiar de audifonos a bocina es solo cambiar el paso 3: los programas no se
//! enteran, siguen sonando por su canal.
//!
//! Microfono: captura el micro fisico, aplica silencio y EQ, y lo escribe en un
//! dispositivo virtual (p. ej. "CABLE Input" o "Sonar - Microphone"); Discord y
//! los demas usan como micro la otra punta de ese cable.
//!
//! Crear un dispositivo de audio propio exige un driver de kernel firmado; por eso
//! los canales son los de un cable virtual ya instalado (VB-CABLE, Sonar,
//! Voicemeeter...). Kyfa detecta cualquiera de ellos.

use crate::config::{Config, EqCfg};
use crate::dsp::{self, Eq5, Resync};
use crate::loopback_win::{new_ring, Capture, Ring, Target, SAMPLE_RATE};
use crate::model::{auto_buses, physical, DeviceInfo, EngineStatus, Snapshot};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{Result, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, S_OK, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_UNSUPPORTED_FORMAT,
    AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

const CH: usize = 2;
/// Colchon antes de empezar a sacar audio de un canal (30 ms).
const PRIME_FRAMES: usize = SAMPLE_RATE as usize * 30 / 1000;
/// Si se acumula mas de esto (relojes distintos), se descarta lo viejo (100 ms).
const MAX_BACKLOG_FRAMES: usize = SAMPLE_RATE as usize / 10;
/// Buffer del dispositivo de salida (30 ms, en unidades de 100 ns).
const RENDER_BUFFER: i64 = 300_000;
/// Si la salida no pide audio en este tiempo, el flujo quedo colgado (pasa al
/// despertar de una suspension con algunos drivers): se recrea.
const STALL: Duration = Duration::from_secs(2);

pub fn spawn(
    cfg: Arc<Mutex<Config>>,
    snap: Arc<Mutex<Snapshot>>,
    status: Arc<Mutex<EngineStatus>>,
    stop: Arc<AtomicBool>,
    beat: Arc<crate::core::Beat>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("engine".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            control_loop(&cfg, &snap, &status, &stop, &beat);
            CoUninitialize();
        })
        .expect("no se pudo crear el hilo del motor")
}

/// Que hay que conectar con que (resuelto con los dispositivos presentes).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Plan {
    pub output: String,
    pub output_name: String,
    pub buses: Vec<(String, String)>,
    pub mic_in: String,
    pub mic_out: String,
    /// Abrir la salida fisica en modo exclusivo (evita el audio doble al transmitir).
    pub exclusive: bool,
}

/// Canales que escucha el motor: los elegidos, o los automaticos.
pub fn buses(cfg: &Config, outputs: &[DeviceInfo]) -> Vec<DeviceInfo> {
    let e = &cfg.engine;
    let ids = if e.buses.is_empty() {
        auto_buses(outputs, &e.mic_out)
    } else {
        e.buses.clone()
    };
    outputs
        .iter()
        .filter(|d| d.is_virtual && d.id != e.mic_out && ids.contains(&d.id))
        .cloned()
        .collect()
}

pub fn plan(cfg: &Config, snap: &Snapshot) -> std::result::Result<Plan, String> {
    if snap.outputs.is_empty() {
        return Err("Buscando dispositivos…".into());
    }
    let out = physical(&snap.outputs, &cfg.engine.output)
        .ok_or("No hay audífonos ni bocinas conectados.")?;
    let buses: Vec<(String, String)> = buses(cfg, &snap.outputs)
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect();
    let mic_out = if snap.outputs.iter().any(|d| d.id == cfg.engine.mic_out && d.is_virtual) {
        cfg.engine.mic_out.clone()
    } else {
        String::new()
    };
    let mic_in = if mic_out.is_empty() {
        String::new()
    } else {
        physical(&snap.inputs, &cfg.mic.device).map(|d| d.id).unwrap_or_default()
    };
    if buses.is_empty() && mic_out.is_empty() {
        return Err("No hay canales virtuales. Instala un cable virtual (por ejemplo VB-CABLE).".into());
    }
    Ok(Plan {
        output: out.id,
        output_name: out.name,
        buses,
        mic_in,
        mic_out,
        exclusive: cfg.engine.exclusive,
    })
}

/// Ajustes que el hilo de audio lee en cada bloque (sin tocar la config global).
#[derive(Clone, Default)]
struct Params {
    master: f32,
    muted: bool,
    out_eq: EqCfg,
    mic_eq: EqCfg,
    mic_muted: bool,
}

fn params_of(c: &Config) -> Params {
    Params {
        master: c.engine.master.clamp(0.0, 1.0),
        muted: c.engine.muted,
        out_eq: c.output_eq.clone(),
        mic_eq: c.mic_eq.clone(),
        mic_muted: c.mic.muted,
    }
}

struct Peak(AtomicU32);
impl Peak {
    fn new() -> Arc<Self> {
        Arc::new(Peak(AtomicU32::new(0)))
    }
    /// Sube al instante y cae suave (el medidor de la interfaz suaviza aparte).
    fn feed(&self, v: f32) {
        let old = f32::from_bits(self.0.load(Ordering::Relaxed));
        self.0.store(v.max(old * 0.8).to_bits(), Ordering::Relaxed);
    }
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Un canal capturado, con su colchon para absorber el jitter y la deriva de
/// reloj entre el canal virtual y la salida fisica.
struct Feed {
    ring: Ring,
    cap: Capture,
    sync: Resync,
    peak: Arc<Peak>,
}

impl Feed {
    fn start(target: Target, err: &Arc<Mutex<Option<String>>>) -> Self {
        let ring = new_ring();
        let cap = Capture::start(target, ring.clone(), err.clone());
        Self {
            ring,
            cap,
            sync: Resync::new(PRIME_FRAMES, MAX_BACKLOG_FRAMES),
            peak: Peak::new(),
        }
    }

    /// Suma su audio a `out` (o lo copia si `add` es falso).
    fn mix_into(&mut self, out: &mut [f32], add: bool) {
        // Nunca bloquear el hilo de salida: si la captura tiene el anillo, este
        // bloque sale sin este canal (antes se esperaba y podia cortarse).
        let pk = match self.ring.try_lock() {
            Ok(mut r) => self.sync.read(&mut r, out, 1.0, add),
            Err(_) => {
                if !add {
                    out.fill(0.0);
                }
                0.0
            }
        };
        self.peak.feed(pk);
    }
}

/// Reproduccion en un dispositivo; `fill` escribe cada bloque (audio intercalado).
struct Render {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    /// Se abrio en modo exclusivo (el audio no pasa por el mezclador de Windows).
    exclusive: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Render {
    /// `exclusive`: intentar el modo exclusivo (solo para la salida fisica).
    fn start(
        device: String,
        exclusive: bool,
        mut fill: Box<dyn FnMut(&mut [f32]) + Send>,
        err: Arc<Mutex<Option<String>>>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let excl = Arc::new(AtomicBool::new(false));
        let (s2, d2, x2) = (stop.clone(), done.clone(), excl.clone());
        let join = thread::Builder::new()
            .name("engine-render".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut r = Ok(());
                if exclusive {
                    r = render_exclusive(&device, &mut *fill, &s2, &x2);
                    x2.store(false, Ordering::Relaxed);
                }
                // Sin exclusivo (o si no se pudo), en modo compartido.
                if (!exclusive || r.is_err()) && !s2.load(Ordering::Relaxed) {
                    r = render_loop(&device, &mut *fill, &s2);
                }
                if let Err(e) = r {
                    if !s2.load(Ordering::Relaxed) {
                        *err.lock().unwrap() = Some(format!("salida: {}", e.message()));
                    }
                }
                drop(fill); // detiene las capturas antes de soltar COM
                d2.store(true, Ordering::Relaxed);
                CoUninitialize();
            })
            .ok();
        if join.is_none() {
            done.store(true, Ordering::Relaxed);
        }
        Self { stop, done, exclusive: excl, join }
    }

    fn finished(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }

    fn is_exclusive(&self) -> bool {
        self.exclusive.load(Ordering::Relaxed)
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Dispositivo de salida por id (vacio = el predeterminado de Windows).
unsafe fn render_device(device: &str) -> Result<IMMDevice> {
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    if device.is_empty() {
        en.GetDefaultAudioEndpoint(eRender, eConsole)
    } else {
        en.GetDevice(&HSTRING::from(device))
    }
}

fn stalled() -> windows::core::Error {
    windows::core::Error::new(AUDCLNT_E_DEVICE_INVALIDATED, "la salida de audio dejó de responder")
}

unsafe fn render_loop(device: &str, fill: &mut dyn FnMut(&mut [f32]), stop: &AtomicBool) -> Result<()> {
    let dev = render_device(device)?;
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let fmt = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: CH as u16,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        RENDER_BUFFER,
        0,
        &fmt,
        None,
    )?;
    let event = Event(CreateEventW(None, false, false, PCWSTR::null())?);
    client.SetEventHandle(event.0)?;
    let total = client.GetBufferSize()?;
    let rc: IAudioRenderClient = client.GetService()?;
    // Primer buffer en silencio para arrancar sin chasquido.
    rc.GetBuffer(total)?;
    rc.ReleaseBuffer(total, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
    client.Start()?;

    let mut progress = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let _ = WaitForSingleObject(event.0, 50);
        let free = total - client.GetCurrentPadding()?;
        if free == 0 {
            if progress.elapsed() > STALL {
                let _ = client.Stop();
                return Err(stalled());
            }
            continue;
        }
        progress = Instant::now();
        let ptr = rc.GetBuffer(free)?;
        let buf = std::slice::from_raw_parts_mut(ptr as *mut f32, free as usize * CH);
        buf.fill(0.0);
        fill(buf);
        rc.ReleaseBuffer(free, 0)?;
    }
    let _ = client.Stop();
    Ok(())
}

/// Formato de muestra que acepta el dispositivo en modo exclusivo.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sample {
    F32,
    I32,
    /// 24 bits utiles dentro de 32.
    I24In32,
    I16,
}

impl Sample {
    fn bytes(self) -> usize {
        if self == Sample::I16 {
            2
        } else {
            4
        }
    }
}

fn wave_ext(kind: Sample, channels: u16) -> WAVEFORMATEXTENSIBLE {
    // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT / _PCM.
    const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    let bytes = kind.bytes() as u16;
    let valid = match kind {
        Sample::F32 | Sample::I32 => 32,
        Sample::I24In32 => 24,
        Sample::I16 => 16,
    };
    let align = bytes * channels;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: 0xFFFE, // WAVE_FORMAT_EXTENSIBLE
            nChannels: channels,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * align as u32,
            nBlockAlign: align,
            wBitsPerSample: bytes * 8,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: valid },
        dwChannelMask: if channels == 2 { 0x3 } else { 0 }, // izquierda + derecha
        SubFormat: if kind == Sample::F32 { FLOAT } else { PCM },
    }
}

/// Copia la mezcla (estereo f32) al buffer del dispositivo en su formato.
unsafe fn write_frames(dst: *mut u8, src: &[f32], kind: Sample, channels: usize) {
    let frames = src.len() / CH;
    for f in 0..frames {
        let (l, r) = (src[f * 2], src[f * 2 + 1]);
        for c in 0..channels {
            // Mas de 2 canales: L y R en los dos primeros, el resto en silencio.
            let v = match c {
                0 => l,
                1 => r,
                _ => 0.0,
            }
            .clamp(-1.0, 1.0);
            let i = f * channels + c;
            match kind {
                Sample::F32 => *(dst as *mut f32).add(i) = v,
                Sample::I32 | Sample::I24In32 => {
                    let x = (v as f64 * 2147483647.0) as i32;
                    let x = if kind == Sample::I24In32 { x & !0xFF } else { x };
                    *(dst as *mut i32).add(i) = x;
                }
                Sample::I16 => *(dst as *mut i16).add(i) = (v * 32767.0) as i16,
            }
        }
    }
}

/// Reproduce en modo EXCLUSIVO: el audio va directo al driver sin pasar por el
/// mezclador de Windows. Asi los programas que graban "todo el audio del
/// sistema menos ellos" (Discord al transmitir la pantalla, OBS...) no oyen la
/// mezcla de Kyfa ademas de los programas originales (se oiria doble).
unsafe fn render_exclusive(
    device: &str,
    fill: &mut dyn FnMut(&mut [f32]),
    stop: &AtomicBool,
    exclusive: &AtomicBool,
) -> Result<()> {
    let dev = render_device(device)?;
    let probe: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    // El primer formato que acepte el dispositivo, en estereo o en sus canales.
    let mix = probe.GetMixFormat()?;
    let dev_ch = (*mix).nChannels.max(2);
    windows::Win32::System::Com::CoTaskMemFree(Some(mix as *const _));
    let mut chosen = None;
    'find: for ch in [2u16, dev_ch] {
        for kind in [Sample::F32, Sample::I32, Sample::I24In32, Sample::I16] {
            let w = wave_ext(kind, ch);
            if probe.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &w.Format, None) == S_OK {
                chosen = Some((kind, ch, w));
                break 'find;
            }
        }
    }
    let (kind, ch, w) = chosen.ok_or_else(|| windows::core::Error::from(AUDCLNT_E_UNSUPPORTED_FORMAT))?;
    let mut period = 0i64;
    probe.GetDevicePeriod(Some(&mut period), None)?;
    drop(probe);

    let mut client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let mut r = client.Initialize(
        AUDCLNT_SHAREMODE_EXCLUSIVE,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        period,
        period,
        &w.Format,
        None,
    );
    if let Err(e) = &r {
        if e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
            // Se vuelve a pedir con un periodo que sea multiplo exacto del buffer.
            let frames = client.GetBufferSize()? as i64;
            period = (10_000_000 * frames + SAMPLE_RATE as i64 / 2) / SAMPLE_RATE as i64;
            client = dev.Activate(CLSCTX_ALL, None)?;
            r = client.Initialize(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                period,
                period,
                &w.Format,
                None,
            );
        }
    }
    r?;
    let event = Event(CreateEventW(None, false, false, PCWSTR::null())?);
    client.SetEventHandle(event.0)?;
    let total = client.GetBufferSize()?;
    let rc: IAudioRenderClient = client.GetService()?;
    let mut mixbuf = vec![0.0f32; total as usize * CH];
    // Primer buffer en silencio.
    let p = rc.GetBuffer(total)?;
    std::ptr::write_bytes(p, 0, total as usize * ch as usize * kind.bytes());
    rc.ReleaseBuffer(total, 0)?;
    client.Start()?;
    exclusive.store(true, Ordering::Relaxed);

    let mut progress = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if WaitForSingleObject(event.0, 200) != WAIT_OBJECT_0 {
            // En exclusivo el driver avisa cada pocos ms; si deja de hacerlo, el
            // flujo murio sin error (tipico al despertar): se recrea.
            if progress.elapsed() > STALL {
                let _ = client.Stop();
                return Err(stalled());
            }
            continue;
        }
        progress = Instant::now();
        mixbuf.fill(0.0);
        fill(&mut mixbuf);
        let p = rc.GetBuffer(total)?;
        write_frames(p, &mixbuf, kind, ch as usize);
        rc.ReleaseBuffer(total, 0)?;
    }
    let _ = client.Stop();
    Ok(())
}

/// Reproduccion en la salida predeterminada de Windows (reproductor de clips).
/// `fill` recibe bloques estereo f32 a 48 kHz. Se detiene al soltarlo.
pub struct Playback {
    _render: Render,
}

impl Playback {
    pub fn start(fill: Box<dyn FnMut(&mut [f32]) + Send>) -> Self {
        Playback { _render: Render::start(String::new(), false, fill, Arc::new(Mutex::new(None))) }
    }
}

/// Diagnostico: reproduce un tono de 440 Hz en `device` mientras viva el valor.
#[cfg(debug_assertions)]
pub fn test_tone(device: String, amp: f32) -> impl Drop {
    let mut phase = 0.0f32;
    let step = std::f32::consts::TAU * 440.0 / SAMPLE_RATE as f32;
    Render::start(
        device,
        false,
        Box::new(move |buf: &mut [f32]| {
            for f in buf.chunks_exact_mut(2) {
                let v = phase.sin() * amp;
                f[0] = v;
                f[1] = v;
                phase = (phase + step) % std::f32::consts::TAU;
            }
        }),
        Arc::new(Mutex::new(None)),
    )
}

/// Diagnostico: pitidos de 20 ms cada 400 ms en `device` mientras viva el valor.
#[cfg(debug_assertions)]
pub fn test_bursts(device: String) -> impl Drop {
    let mut n = 0usize;
    let period = SAMPLE_RATE as usize * 400 / 1000;
    let len = SAMPLE_RATE as usize * 20 / 1000;
    Render::start(
        device,
        false,
        Box::new(move |buf: &mut [f32]| {
            for f in buf.chunks_exact_mut(2) {
                let i = n % period;
                let v = if i < len { (i as f32 * std::f32::consts::TAU * 1000.0 / SAMPLE_RATE as f32).sin() * 0.3 } else { 0.0 };
                f[0] = v;
                f[1] = v;
                n += 1;
            }
        }),
        Arc::new(Mutex::new(None)),
    )
}

/// Lo que esta sonando ahora.
struct Running {
    plan: Plan,
    out: Option<Render>,
    mic: Option<Render>,
    err: Arc<Mutex<Option<String>>>,
    bus_peaks: Vec<Arc<Peak>>,
    out_peak: Arc<Peak>,
    mic_peak: Arc<Peak>,
    /// Alguna captura murio (dispositivo reiniciado): reconstruir.
    broken: Arc<AtomicBool>,
}

impl Running {
    fn start(plan: Plan, params: &Arc<Mutex<Params>>) -> Self {
        let err = Arc::new(Mutex::new(None));
        let broken = Arc::new(AtomicBool::new(false));
        let out_peak = Peak::new();
        let mic_peak = Peak::new();

        let mut feeds: Vec<Feed> = plan
            .buses
            .iter()
            .map(|(id, _)| Feed::start(Target::Output(id.clone()), &err))
            .collect();
        let bus_peaks = feeds.iter().map(|f| f.peak.clone()).collect();
        let out = if feeds.is_empty() {
            None
        } else {
            let (p, pk, br) = (params.clone(), out_peak.clone(), broken.clone());
            let mut eq = Eq5::new(SAMPLE_RATE);
            let mut cur = Params::default();
            Some(Render::start(
                plan.output.clone(),
                plan.exclusive,
                Box::new(move |buf: &mut [f32]| {
                    // try_lock: nunca bloquear el audio; si esta ocupado, valen los de antes.
                    if let Ok(g) = p.try_lock() {
                        cur = g.clone();
                    }
                    for f in feeds.iter_mut() {
                        f.mix_into(buf, true);
                        if f.cap.finished() {
                            br.store(true, Ordering::Relaxed);
                        }
                    }
                    eq.process(&cur.out_eq, buf);
                    let g = if cur.muted { 0.0 } else { cur.master };
                    buf.iter_mut().for_each(|s| *s = (*s * g).clamp(-1.0, 1.0));
                    pk.feed(dsp::peak(buf));
                }),
                err.clone(),
            ))
        };

        let mic = if plan.mic_out.is_empty() || plan.mic_in.is_empty() {
            None
        } else {
            let mut feed = Feed::start(Target::Mic(plan.mic_in.clone()), &err);
            let (p, pk, br) = (params.clone(), mic_peak.clone(), broken.clone());
            let mut eq = Eq5::new(SAMPLE_RATE);
            let mut cur = Params::default();
            Some(Render::start(
                plan.mic_out.clone(),
                false,
                Box::new(move |buf: &mut [f32]| {
                    if let Ok(g) = p.try_lock() {
                        cur = g.clone();
                    }
                    feed.mix_into(buf, false);
                    if feed.cap.finished() {
                        br.store(true, Ordering::Relaxed);
                    }
                    if cur.mic_muted {
                        buf.fill(0.0);
                    } else {
                        eq.process(&cur.mic_eq, buf);
                        buf.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
                    }
                    pk.feed(dsp::peak(buf));
                }),
                err.clone(),
            ))
        };

        Self {
            plan,
            out,
            mic,
            err,
            bus_peaks,
            out_peak,
            mic_peak,
            broken,
        }
    }

    fn dead(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
            || self.out.as_ref().is_some_and(|r| r.finished())
            || self.mic.as_ref().is_some_and(|r| r.finished())
    }
}

unsafe fn control_loop(
    cfg: &Arc<Mutex<Config>>,
    snap: &Arc<Mutex<Snapshot>>,
    status: &Arc<Mutex<EngineStatus>>,
    stop: &AtomicBool,
    beat: &crate::core::Beat,
) {
    let params = Arc::new(Mutex::new(Params::default()));
    let mut running: Option<Running> = None;
    let mut retry_at: Option<Instant> = None;
    let mut last_err: Option<String> = None;
    let mut wake = crate::platform::WakeWatch::default();

    while !stop.load(Ordering::Relaxed) {
        beat.beat();
        // Al despertar de una suspension los flujos de WASAPI siguen "abiertos"
        // pero el audio sale roto o no sale: se sueltan y se recrean en limpio
        // cuando Windows termina de reactivar los dispositivos.
        if wake.woke() {
            drop(running.take());
            retry_at = Some(Instant::now() + Duration::from_millis(1500));
            last_err = None;
        }
        let c = cfg.lock().unwrap().clone();
        *params.lock().unwrap() = params_of(&c);
        let wanted = if c.engine.enabled {
            let s = snap.lock().unwrap();
            Some(plan(&c, &s))
        } else {
            None
        };

        match wanted {
            None => {
                running = None;
                last_err = None;
            }
            Some(Err(e)) => {
                running = None;
                last_err = Some(e);
            }
            Some(Ok(p)) => {
                if let Some(r) = &running {
                    if r.dead() {
                        last_err = r.err.lock().unwrap().take().or(last_err.take());
                        running = None;
                        retry_at = Some(Instant::now() + Duration::from_secs(2));
                    }
                }
                let changed = running.as_ref().is_none_or(|r| r.plan != p);
                let can = retry_at.is_none_or(|t| Instant::now() >= t);
                if changed && can {
                    drop(running.take()); // primero se suelta lo anterior (libera los dispositivos)
                    running = Some(Running::start(p, &params));
                    retry_at = None;
                    last_err = None;
                }
            }
        }

        if stop.load(Ordering::Relaxed) {
            break;
        }
        {
            let mut st = status.lock().unwrap();
            *st = EngineStatus::default();
            st.error = last_err.clone();
            if let Some(r) = &running {
                st.running = r.out.is_some() || r.mic.is_some();
                st.output_name = r.plan.output_name.clone();
                st.output_id = r.plan.output.clone();
                st.exclusive = r.out.as_ref().is_some_and(|o| o.is_exclusive());
                st.out_peak = r.out_peak.get();
                st.mic_running = r.mic.is_some();
                st.mic_peak = r.mic_peak.get();
                st.buses = r
                    .plan
                    .buses
                    .iter()
                    .zip(&r.bus_peaks)
                    .map(|((id, name), p)| (id.clone(), name.clone(), p.get()))
                    .collect();
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, def: bool, virt: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
            is_default: def,
            is_virtual: virt,
            ..Default::default()
        }
    }

    #[test]
    fn plan_con_sonar() {
        let mut cfg = Config::default();
        cfg.engine.enabled = true;
        let snap = Snapshot {
            outputs: vec![
                dev("g", "SteelSeries Sonar - Gaming (SteelSeries Sonar Virtual Audio Device)", true, true),
                dev("c", "SteelSeries Sonar - Chat (SteelSeries Sonar Virtual Audio Device)", false, true),
                dev("m", "SteelSeries Sonar - Microphone (SteelSeries Sonar Virtual Audio Device)", false, true),
                dev("s", "Speakers (Realtek(R) Audio)", false, false),
            ],
            inputs: vec![dev("mic", "Microphone Array", true, false)],
            ..Default::default()
        };
        let p = plan(&cfg, &snap).unwrap();
        // El predeterminado es virtual: la salida fisica es la bocina.
        assert_eq!(p.output, "s");
        // Escucha Gaming y Chat, no el canal de microfono.
        let ids: Vec<&str> = p.buses.iter().map(|(i, _)| i.as_str()).collect();
        assert_eq!(ids, ["g", "c"]);
        assert!(p.mic_out.is_empty() && p.mic_in.is_empty());

        cfg.engine.mic_out = "m".into();
        let p = plan(&cfg, &snap).unwrap();
        assert_eq!((p.mic_in.as_str(), p.mic_out.as_str()), ("mic", "m"));
        assert_eq!(p.buses.len(), 2);
    }

    #[test]
    fn sin_virtuales_avisa() {
        let mut cfg = Config::default();
        cfg.engine.enabled = true;
        let snap = Snapshot {
            outputs: vec![dev("s", "Speakers", true, false)],
            ..Default::default()
        };
        assert!(plan(&cfg, &snap).unwrap_err().contains("VB-CABLE"));
    }

    #[test]
    fn salida_pedida_gana_si_es_fisica() {
        let devs = [dev("a", "Speakers", true, false), dev("b", "Headphones", false, false), dev("v", "CABLE Input", false, true)];
        assert_eq!(physical(&devs, "b").unwrap().id, "b");
        assert_eq!(physical(&devs, "v").unwrap().id, "a");
        assert_eq!(physical(&devs, "").unwrap().id, "a");
    }
}
