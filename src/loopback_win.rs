//! Captura de audio para los clips. Tres tipos de fuente:
//! - `Output(id)`: todo lo que suena en un dispositivo de salida (loopback del endpoint).
//! - `Process(pid)`: un programa y sus hijos (WASAPI process loopback, Win10 21H2+),
//!   sin importar por que dispositivo suene.
//! - `Mic(id)`: un microfono (id vacio = el predeterminado).
//!
//! Todo se convierte a f32 estereo 48 kHz (AUTOCONVERTPCM) y se deja en un buffer
//! circular pequeno que consume el mezclador. La captura es por eventos: el hilo
//! duerme hasta que WASAPI avisa que hay datos (y despierta cada 20 ms por si el
//! evento no llega, que pasa con algunos drivers en modo loopback).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::{implement, w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, E_FAIL, HANDLE};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::BLOB;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

pub const SAMPLE_RATE: u32 = 48_000;
/// Maximo de audio retenido por fuente (0.5 s estereo) para acotar RAM y latencia.
const RING_MAX_SAMPLES: usize = SAMPLE_RATE as usize;

pub type Ring = Arc<Mutex<VecDeque<f32>>>;

pub fn new_ring() -> Ring {
    Arc::new(Mutex::new(VecDeque::with_capacity(RING_MAX_SAMPLES)))
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Target {
    /// Id del dispositivo de salida (vacio = el predeterminado).
    Output(String),
    Process(u32),
    Mic(String),
    /// Todo el audio de todos los programas menos este (y sus hijos): lo que
    /// graba Discord al transmitir la pantalla. Solo para diagnostico.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    AllExcept(u32),
}

/// Estado compartido de una captura (diagnostico).
#[derive(Default)]
pub struct CaptureStats {
    /// Muestras recibidas desde que inicio.
    pub samples: AtomicU64,
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    /// El hilo de captura termino (error o dispositivo desconectado).
    done: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub stats: Arc<CaptureStats>,
}

impl Capture {
    pub fn start(target: Target, ring: Ring, err: Arc<Mutex<Option<String>>>) -> Capture {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(CaptureStats::default());
        let (stop2, done2, stats2) = (stop.clone(), done.clone(), stats.clone());
        let join = thread::Builder::new()
            .name("capture".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                if let Err(e) = capture_loop(&target, &ring, &stop2, &stats2) {
                    if !stop2.load(Ordering::Relaxed) {
                        let what = match &target {
                            Target::Output(_) => "dispositivo de salida".to_string(),
                            Target::Mic(_) => "microfono".to_string(),
                            Target::Process(p) => format!("programa (pid {p})"),
                            Target::AllExcept(p) => format!("todo menos pid {p}"),
                        };
                        *err.lock().unwrap() = Some(format!("{what}: {}", e.message()));
                    }
                }
                done2.store(true, Ordering::Relaxed);
                CoUninitialize();
            })
            .ok();
        if join.is_none() {
            done.store(true, Ordering::Relaxed);
        }
        Capture {
            stop,
            done,
            join,
            stats,
        }
    }

    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }
}

impl Drop for Capture {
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

unsafe fn endpoint(id: &str, flow: windows::Win32::Media::Audio::EDataFlow) -> Result<IMMDevice> {
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    if !id.is_empty() {
        if let Ok(d) = en.GetDevice(&HSTRING::from(id)) {
            return Ok(d);
        }
    }
    en.GetDefaultAudioEndpoint(flow, eConsole)
}

unsafe fn capture_loop(
    target: &Target,
    ring: &Ring,
    stop: &AtomicBool,
    stats: &CaptureStats,
) -> Result<()> {
    let (client, loopback) = match target {
        Target::Mic(id) => (endpoint(id, eCapture)?.Activate::<IAudioClient>(CLSCTX_ALL, None)?, false),
        Target::Output(id) => (endpoint(id, eRender)?.Activate::<IAudioClient>(CLSCTX_ALL, None)?, true),
        Target::Process(pid) => (activate_process_loopback(*pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE)?, true),
        Target::AllExcept(pid) => (activate_process_loopback(*pid, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE)?, true),
    };

    let fmt = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: 2,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    if loopback {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    // Buffer de 100 ms (unidades de 100 ns).
    client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &fmt, None)?;
    let event = Event(CreateEventW(None, false, false, PCWSTR::null())?);
    client.SetEventHandle(event.0)?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;

    while !stop.load(Ordering::Relaxed) {
        // Despierta con el evento o cada 20 ms; en ambos casos vacia lo pendiente.
        let _ = WaitForSingleObject(event.0, 20);
        loop {
            let n = cap.GetNextPacketSize()?;
            if n == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut fl = 0u32;
            cap.GetBuffer(&mut data, &mut frames, &mut fl, None, None)?;
            let samples = frames as usize * 2;
            let silent = fl & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null();
            {
                let mut r = ring.lock().unwrap();
                if silent {
                    r.extend(std::iter::repeat_n(0.0f32, samples));
                } else {
                    let slice = std::slice::from_raw_parts(data as *const f32, samples);
                    r.extend(slice.iter().copied());
                }
                let over = r.len().saturating_sub(RING_MAX_SAMPLES);
                if over > 0 {
                    r.drain(..over);
                }
            }
            cap.ReleaseBuffer(frames)?;
            stats.samples.fetch_add(samples as u64, Ordering::Relaxed);
        }
    }
    let _ = client.Stop();
    Ok(())
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Handler {
    tx: Sender<()>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Handler_Impl {
    fn ActivateCompleted(
        &self,
        _op: windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> Result<()> {
        let _ = self.tx.send(());
        Ok(())
    }
}

const VAD_PROCESS_LOOPBACK: PCWSTR = w!("VAD\\Process_Loopback");

unsafe fn activate_process_loopback(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: mode,
            },
        },
    };

    // PROPVARIANT de tipo VT_BLOB apuntando a `params` (vive en la pila). No debe
    // liberarse con PropVariantClear, por eso se envuelve en ManuallyDrop.
    let pv = std::mem::ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: &mut params as *mut _ as *mut u8,
                    },
                },
            }),
        },
    });

    let (tx, rx) = channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Handler { tx }.into();
    let op = ActivateAudioInterfaceAsync(
        VAD_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some(&*pv as *const PROPVARIANT),
        &handler,
    )?;
    rx.recv_timeout(Duration::from_secs(3))
        .map_err(|_| windows::core::Error::from(E_FAIL))?;

    let mut hr = windows::core::HRESULT(0);
    let mut unk: Option<windows::core::IUnknown> = None;
    op.GetActivateResult(&mut hr, &mut unk)?;
    hr.ok()?;
    unk.ok_or_else(|| windows::core::Error::from(E_FAIL))?
        .cast::<IAudioClient>()
}

/// Diagnostico: captura `secs` segundos y cuenta cuantas veces empieza un sonido
/// (bloques de 5 ms que pasan de silencio a sonido).
#[cfg(debug_assertions)]
pub fn count_onsets(target: Target, secs: f32) -> std::result::Result<usize, String> {
    let ring = new_ring();
    let err = Arc::new(Mutex::new(None));
    let cap = Capture::start(target, ring.clone(), err.clone());
    let mut all = Vec::new();
    let end = std::time::Instant::now() + Duration::from_secs_f32(secs);
    while std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(50));
        all.extend(ring.lock().unwrap().drain(..));
    }
    drop(cap);
    if let Some(e) = err.lock().unwrap().take() {
        return Err(e);
    }
    let block = SAMPLE_RATE as usize / 200 * 2;
    let mut onsets = 0;
    let mut on = false;
    for b in all.chunks(block) {
        let pk = b.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if pk > 0.02 && !on {
            onsets += 1;
        }
        on = pk > 0.01;
    }
    Ok(onsets)
}

/// Diagnostico: captura `secs` segundos de una fuente y devuelve (muestras, pico).
#[cfg(debug_assertions)]
pub fn probe(target: Target, secs: f32) -> std::result::Result<(u64, f32), String> {
    let ring = new_ring();
    let err = Arc::new(Mutex::new(None));
    let cap = Capture::start(target, ring.clone(), err.clone());
    let mut peak = 0.0f32;
    let end = std::time::Instant::now() + Duration::from_secs_f32(secs);
    while std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(50));
        let mut r = ring.lock().unwrap();
        for s in r.drain(..) {
            peak = peak.max(s.abs());
        }
    }
    let n = cap.stats.samples.load(Ordering::Relaxed);
    drop(cap);
    if let Some(e) = err.lock().unwrap().take() {
        return Err(e);
    }
    Ok((n, peak))
}
