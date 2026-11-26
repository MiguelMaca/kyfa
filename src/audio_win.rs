//! Hilo de audio: enumera los dispositivos de salida/entrada y las sesiones
//! WASAPI (una por programa) de TODOS los dispositivos de salida, aplica
//! volumen/silencio por categoria, mide niveles y controla el microfono.
//!
//! Importante con enrutadores como SteelSeries Sonar o Voicemeeter: cada
//! programa puede sonar por un dispositivo virtual distinto (Gaming, Chat,
//! Media...). Por eso no basta con mirar el dispositivo predeterminado.
//!
//! Costos: la lista de dispositivos se refresca ~cada 1.4 s y la de sesiones
//! ~cada 0.35 s; en cada ciclo solo se leen los medidores ya en cache.

use crate::config::Config;
use crate::core::Beat;
use crate::model::{is_router, is_virtual_device, DeviceInfo, SessionInfo, Snapshot};
use crate::routing_win::{AppRouter, RouteError};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, AudioSessionStateActive, AudioSessionStateExpired, EDataFlow,
    IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

const TICK: Duration = Duration::from_millis(70);
const DEVICES_EVERY: u64 = 20;
const SESSIONS_EVERY: u64 = 5;

pub fn spawn(
    cfg: Arc<Mutex<Config>>,
    snap: Arc<Mutex<Snapshot>>,
    stop: Arc<AtomicBool>,
    beat: Arc<Beat>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("audio-worker".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            run(cfg, snap, stop, beat);
            CoUninitialize();
        })
        .expect("no se pudo crear el hilo de audio")
}

unsafe fn run(cfg: Arc<Mutex<Config>>, snap: Arc<Mutex<Snapshot>>, stop: Arc<AtomicBool>, beat: Arc<Beat>) {
    let mut enumerator: Option<IMMDeviceEnumerator> = None;
    let mut state = State::default();
    let mut wake = crate::platform::WakeWatch::default();
    while !stop.load(Ordering::Relaxed) {
        beat.beat();
        // Al despertar (o si Windows reinicio su servicio de audio) los objetos
        // COM de cada dispositivo quedan invalidos aunque el id sea el mismo:
        // medidores en cero, volumenes que no se aplican y el predeterminado
        // que no se actualiza. Se recrea todo desde cero.
        if wake.woke() || state.reset {
            let names = std::mem::take(&mut state.names);
            state = State { names, ..Default::default() };
            enumerator = None;
        }
        if enumerator.is_none() {
            match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                Ok(e) => enumerator = Some(e),
                Err(e) => {
                    snap.lock().unwrap().error = Some(format!("WASAPI no disponible: {}", e.message()));
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let en = enumerator.as_ref().unwrap();
        let cfg_now = cfg.lock().unwrap().clone();
        let mut out = Snapshot {
            cat_peaks: vec![0.0; cfg_now.categories.len() + 1],
            ..Default::default()
        };

        if let Err(e) = tick_render(en, &cfg_now, &mut state, &mut out) {
            state.reset = true;
            out.error = Some(format!("Salida de audio: {}", e.message()));
        }
        // Sin microfono no es un error global: la pagina Microfono lo indica.
        if tick_mic(en, &cfg_now, &mut state, &mut out).is_err() {
            state.mic = None;
            out.mic_ok = false;
        }
        state.tick += 1;
        if stop.load(Ordering::Relaxed) {
            break; // un hilo reemplazado por el supervisor no pisa al nuevo
        }
        *snap.lock().unwrap() = out;
        thread::sleep(TICK);
    }
}

struct Session {
    ctl: IAudioSessionControl,
    vol: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
    pid: u32,
    exe: String,
    key: (u32, u32),
}

struct OutDev {
    id: String,
    name: String,
    is_default: bool,
    mgr: IAudioSessionManager2,
    meter: IAudioMeterInformation,
    sessions: Vec<Session>,
}

struct InDev {
    id: String,
    name: String,
    is_default: bool,
    meter: IAudioMeterInformation,
}

struct MicDev {
    id: String,
    name: String,
    vol: IAudioEndpointVolume,
    meter: IAudioMeterInformation,
}

#[derive(Default)]
struct State {
    names: HashMap<u32, String>,
    /// Volumen aplicado por (dispositivo, pid, indice de sesion).
    applied: HashMap<(String, u32, u32), (f32, bool)>,
    applied_mic: Option<(String, f32, bool)>,
    tick: u64,
    outputs: Vec<OutDev>,
    inputs: Vec<InDev>,
    mic: Option<MicDev>,
    /// Programas enviados a otro dispositivo por su categoria: pid -> id.
    routed: HashMap<u32, String>,
    app_router: AppRouter,
    route_error: Option<String>,
    /// Programas que no se pudieron mover (pid -> aviso).
    route_failed: HashMap<u32, String>,
    /// Algo quedo invalido: recrear todo en el siguiente ciclo.
    reset: bool,
    /// Un dispositivo dejo de responder: volver a enumerar ya.
    stale: bool,
}

unsafe fn device_id(dev: &IMMDevice) -> String {
    match dev.GetId() {
        Ok(p) => {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        }
        Err(_) => String::new(),
    }
}

unsafe fn default_id(en: &IMMDeviceEnumerator, flow: EDataFlow) -> String {
    en.GetDefaultAudioEndpoint(flow, eConsole)
        .map(|d| device_id(&d))
        .unwrap_or_default()
}

/// Dispositivos activos de un tipo: (id, nombre, IMMDevice).
unsafe fn active_devices(
    en: &IMMDeviceEnumerator,
    flow: EDataFlow,
) -> windows::core::Result<Vec<(String, String, IMMDevice)>> {
    let col = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
    let mut v = Vec::new();
    for i in 0..col.GetCount()? {
        let Ok(d) = col.Item(i) else { continue };
        let id = device_id(&d);
        let name = friendly_name(&d).unwrap_or_else(|| "Dispositivo".into());
        v.push((id, name, d));
    }
    Ok(v)
}

/// Lista de dispositivos de salida/entrada (fuera del hilo de audio).
pub fn list_devices() -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
    unsafe {
        // Sin COM en este hilo, CoCreateInstance falla (si ya estaba, no pasa nada).
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return (Vec::new(), Vec::new());
        };
        let conv = |flow| {
            let def = default_id(&en, flow);
            active_devices(&en, flow)
                .unwrap_or_default()
                .into_iter()
                .map(|(id, name, _)| DeviceInfo {
                    is_default: id == def,
                    is_virtual: is_virtual_device(&name),
                    id,
                    name,
                    peak: 0.0,
                })
                .collect::<Vec<_>>()
        };
        (conv(eRender), conv(eCapture))
    }
}

/// Volumen (0..1) y silencio de un dispositivo (diagnostico).
#[cfg(debug_assertions)]
pub fn endpoint_volume(id: &str) -> Option<(f32, bool)> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let v: IAudioEndpointVolume = en.GetDevice(&HSTRING::from(id)).ok()?.Activate(CLSCTX_ALL, None).ok()?;
        Some((v.GetMasterVolumeLevelScalar().ok()?, v.GetMute().ok()?.as_bool()))
    }
}

/// Id del dispositivo de salida predeterminado (diagnostico).
#[cfg(debug_assertions)]
pub fn default_output_id() -> String {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map(|en| default_id(&en, eRender))
            .unwrap_or_default()
    }
}

unsafe fn process_name(state: &mut State, pid: u32) -> String {
    if pid == 0 {
        return "Sonidos del sistema".into();
    }
    if let Some(n) = state.names.get(&pid) {
        return n.clone();
    }
    let mut name = format!("pid {pid}");
    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
        {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            name = full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string();
        }
        let _ = CloseHandle(h);
    }
    state.names.insert(pid, name.clone());
    name
}

unsafe fn refresh_outputs(en: &IMMDeviceEnumerator, state: &mut State) -> windows::core::Result<()> {
    let def = default_id(en, eRender);
    let list = active_devices(en, eRender)?;
    let mut old: HashMap<String, OutDev> = state.outputs.drain(..).map(|d| (d.id.clone(), d)).collect();
    for (id, name, dev) in list {
        let entry = match old.remove(&id) {
            Some(mut d) => {
                d.name = name;
                d
            }
            None => {
                let (Ok(mgr), Ok(meter)) = (
                    dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None),
                    dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None),
                ) else {
                    continue;
                };
                OutDev {
                    id: id.clone(),
                    name,
                    is_default: false,
                    mgr,
                    meter,
                    sessions: Vec::new(),
                }
            }
        };
        state.outputs.push(entry);
    }
    for d in &mut state.outputs {
        d.is_default = d.id == def;
    }
    // El predeterminado primero; el resto en orden alfabetico.
    state
        .outputs
        .sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));

    let def_in = default_id(en, eCapture);
    state.inputs.clear();
    for (id, name, dev) in active_devices(en, eCapture).unwrap_or_default() {
        if let Ok(meter) = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
            state.inputs.push(InDev {
                is_default: id == def_in,
                id,
                name,
                meter,
            });
        }
    }
    state
        .inputs
        .sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));
    Ok(())
}

unsafe fn refresh_sessions(dev: &mut OutDev, names: &mut State) {
    let Ok(list) = dev.mgr.GetSessionEnumerator() else {
        return;
    };
    let count = list.GetCount().unwrap_or(0);
    let mut sessions = Vec::new();
    for i in 0..count {
        // Una sesion defectuosa no debe tumbar el resto.
        let Ok(ctl) = list.GetSession(i) else { continue };
        if ctl.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
            continue;
        }
        let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let pid = if ctl2.IsSystemSoundsSession() == S_OK {
            0
        } else {
            ctl2.GetProcessId().unwrap_or(0)
        };
        let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() else {
            continue;
        };
        let exe = process_name(names, pid);
        sessions.push(Session {
            meter: ctl.cast::<IAudioMeterInformation>().ok(),
            ctl,
            vol,
            pid,
            exe,
            key: (pid, i as u32),
        });
    }
    dev.sessions = sessions;
}

unsafe fn tick_render(
    en: &IMMDeviceEnumerator,
    cfg: &Config,
    state: &mut State,
    out: &mut Snapshot,
) -> windows::core::Result<()> {
    if state.outputs.is_empty() || state.stale || state.tick % DEVICES_EVERY == 0 {
        state.stale = false;
        refresh_outputs(en, state)?;
    }
    if state.tick % SESSIONS_EVERY == 0 {
        let mut outputs = std::mem::take(&mut state.outputs);
        for d in &mut outputs {
            refresh_sessions(d, state);
        }
        state.outputs = outputs;
    }

    let mut seen = HashSet::new();
    let mut outputs = std::mem::take(&mut state.outputs);
    // Un medidor que falla = objeto invalido (dispositivo reiniciado): se
    // descarta para crearlo de nuevo al volver a enumerar.
    let before = outputs.len();
    let mut peaks = HashMap::new();
    outputs.retain(|d| match d.meter.GetPeakValue() {
        Ok(p) => {
            peaks.insert(d.id.clone(), p);
            true
        }
        Err(_) => false,
    });
    if outputs.len() != before {
        state.stale = true;
    }
    for d in &outputs {
        if d.is_default {
            out.out_name = d.name.clone();
        }
        out.outputs.push(DeviceInfo {
            id: d.id.clone(),
            name: d.name.clone(),
            peak: peaks.get(&d.id).copied().unwrap_or(0.0),
            is_default: d.is_default,
            is_virtual: is_virtual_device(&d.name),
        });
        for s in &d.sessions {
            let Ok(st) = s.ctl.GetState() else { continue };
            if st == AudioSessionStateExpired {
                continue;
            }
            let active = st == AudioSessionStateActive;
            let peak = if active {
                s.meter.as_ref().and_then(|m| m.GetPeakValue().ok()).unwrap_or(0.0)
            } else {
                0.0
            };
            let router = s.pid != 0 && is_router(&s.exe);
            let cat = cfg.classify(&s.exe);

            // Volumen solo cuando cambia o aparece una sesion nueva. Los
            // enrutadores (Sonar...) llevan el audio de todos: no se tocan.
            if !router {
                let c = cfg.cat(cat);
                let want = (c.volume.clamp(0.0, 1.0), c.muted);
                let key = (d.id.clone(), s.key.0, s.key.1);
                if state.applied.get(&key) != Some(&want) {
                    let _ = s.vol.SetMasterVolume(want.0, std::ptr::null());
                    let _ = s.vol.SetMute(want.1, std::ptr::null());
                    state.applied.insert(key.clone(), want);
                }
                seen.insert(key);
                if cat < out.cat_peaks.len() {
                    out.cat_peaks[cat] = out.cat_peaks[cat].max(peak);
                }
            }
            out.sessions.push(SessionInfo {
                pid: s.pid,
                exe: s.exe.clone(),
                category: cat,
                peak,
                active,
                device: d.name.clone(),
                router,
            });
        }
    }
    state.outputs = outputs;
    state.applied.retain(|k, _| seen.contains(k));
    if state.tick % SESSIONS_EVERY == 0 {
        route_apps(cfg, state, &out.sessions, &out.outputs);
    }
    out.route_error = state.route_error.clone();
    if state.tick % 50 == 0 {
        let live: HashSet<u32> = out.sessions.iter().map(|s| s.pid).collect();
        state.names.retain(|p, _| live.contains(p));
    }

    let before = state.inputs.len();
    state.inputs.retain(|d| d.meter.GetPeakValue().is_ok());
    if state.inputs.len() != before {
        state.stale = true;
    }
    for d in &state.inputs {
        out.inputs.push(DeviceInfo {
            id: d.id.clone(),
            name: d.name.clone(),
            peak: d.meter.GetPeakValue().unwrap_or(0.0),
            is_default: d.is_default,
            is_virtual: is_virtual_device(&d.name),
        });
    }
    Ok(())
}

/// Manda cada programa al dispositivo de su categoria (si tiene uno elegido).
/// Solo se llama a Windows cuando cambia lo que se quiere para ese programa.
fn route_apps(cfg: &Config, state: &mut State, sessions: &[SessionInfo], outputs: &[DeviceInfo]) {
    let mut seen = HashSet::new();
    for s in sessions {
        if s.pid == 0 || s.router || !seen.insert(s.pid) {
            continue;
        }
        let want = &cfg.cat(s.category).device;
        if !want.is_empty() && !outputs.iter().any(|d| &d.id == want) {
            continue; // desconectado: Windows ya lo manda al predeterminado
        }
        let have = state.routed.get(&s.pid).map(String::as_str).unwrap_or("");
        if have == want {
            continue;
        }
        // Se marca como hecho aunque falle, para no reintentar en cada ciclo.
        match state.app_router.route(s.pid, want) {
            Ok(()) => {
                state.route_failed.remove(&s.pid);
            }
            // Windows no lo permite para ese programa: no es un error de Kyfa
            // ni algo que el usuario pueda arreglar (antes quedaba un aviso fijo).
            Err(RouteError::NotAllowed) => {
                state.route_failed.remove(&s.pid);
            }
            Err(RouteError::Failed(e)) => {
                let name = s.exe.trim_end_matches(".exe").to_string();
                state.route_failed.insert(s.pid, format!("«{name}» a su dispositivo: {e}"));
            }
        }
        if want.is_empty() {
            state.routed.remove(&s.pid);
        } else {
            state.routed.insert(s.pid, want.clone());
        }
    }
    state.routed.retain(|p, _| seen.contains(p));
    // El aviso desaparece cuando el programa que fallo se cierra.
    state.route_failed.retain(|p, _| seen.contains(p));
    state.route_error = state.route_failed.values().next().cloned();
}

/// Microfono elegido en la configuracion; si no existe, el predeterminado.
pub unsafe fn mic_device(en: &IMMDeviceEnumerator, id: &str) -> windows::core::Result<IMMDevice> {
    if !id.is_empty() {
        if let Ok(d) = en.GetDevice(&HSTRING::from(id)) {
            return Ok(d);
        }
    }
    en.GetDefaultAudioEndpoint(eCapture, eConsole)
}

unsafe fn tick_mic(
    en: &IMMDeviceEnumerator,
    cfg: &Config,
    state: &mut State,
    out: &mut Snapshot,
) -> windows::core::Result<()> {
    let wanted_changed = state
        .mic
        .as_ref()
        .is_some_and(|m| !cfg.mic.device.is_empty() && m.id != cfg.mic.device);
    if state.mic.is_none() || state.tick % 10 == 5 || wanted_changed {
        let dev = mic_device(en, &cfg.mic.device)?;
        let id = device_id(&dev);
        if state.mic.as_ref().is_none_or(|m| m.id != id) {
            state.mic = Some(MicDev {
                name: friendly_name(&dev).unwrap_or_default(),
                vol: dev.Activate(CLSCTX_ALL, None)?,
                meter: dev.Activate(CLSCTX_ALL, None)?,
                id,
            });
            state.applied_mic = None;
        }
    }
    let m = state.mic.as_ref().unwrap();
    let want = (m.id.clone(), cfg.mic.volume.clamp(0.0, 1.0), cfg.mic.muted);
    if state.applied_mic.as_ref() != Some(&want) {
        m.vol.SetMasterVolumeLevelScalar(want.1, std::ptr::null())?;
        m.vol.SetMute(want.2, std::ptr::null())?;
        state.applied_mic = Some(want.clone());
    }
    // Medidor invalido (micro reiniciado): se recrea en el siguiente ciclo.
    let peak = m.meter.GetPeakValue()?;
    out.mic_peak = if want.2 { 0.0 } else { peak };
    out.mic_ok = true;
    out.mic_name = m.name.clone();
    Ok(())
}

unsafe fn friendly_name(dev: &IMMDevice) -> Option<String> {
    let store = dev.OpenPropertyStore(STGM_READ).ok()?;
    let pv = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
    let s = pv.to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}
