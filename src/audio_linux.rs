//! Hilo de audio en Linux (PulseAudio o PipeWire con pipewire-pulse).
//!
//! Equivalente a `audio_win`: enumera salidas y entradas, lista los programas
//! que suenan (sink-inputs), les aplica el volumen/silencio de su categoria, los
//! manda al dispositivo elegido para su categoria y controla el microfono.
//!
//! Todo pasa por `pactl` (ver `pulse_linux`). Los medidores de nivel no estan
//! disponibles por esta via: se muestran en cero.

use crate::config::Config;
use crate::core::Beat;
use crate::model::{is_router, is_virtual_device, DeviceInfo, SessionInfo, Snapshot};
use crate::pulse_linux::{self as pulse, Block};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(350);
/// Los dispositivos cambian poco: se vuelven a leer cada ~1.4 s.
const DEVICES_EVERY: u64 = 4;

pub fn spawn(
    cfg: Arc<Mutex<Config>>,
    snap: Arc<Mutex<Snapshot>>,
    stop: Arc<AtomicBool>,
    beat: Arc<Beat>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("audio-worker".into())
        .spawn(move || run(cfg, snap, stop, beat))
        .expect("no se pudo crear el hilo de audio")
}

#[derive(Default)]
struct State {
    tick: u64,
    sinks: Vec<Block>,
    sources: Vec<Block>,
    default_sink: String,
    default_source: String,
    /// Volumen aplicado por sink-input.
    applied: HashMap<u32, (f32, bool)>,
    applied_mic: Option<(String, f32, bool)>,
    /// sink-inputs que Kyfa movio al dispositivo de su categoria.
    routed: HashMap<u32, String>,
    /// sink-inputs que no se pudieron mover (indice -> aviso).
    route_failed: HashMap<u32, String>,
}

fn run(cfg: Arc<Mutex<Config>>, snap: Arc<Mutex<Snapshot>>, stop: Arc<AtomicBool>, beat: Arc<Beat>) {
    let mut st = State::default();
    while !stop.load(Ordering::Relaxed) {
        beat.beat();
        let cfg_now = cfg.lock().unwrap().clone();
        let mut out = Snapshot {
            cat_peaks: vec![0.0; cfg_now.categories.len() + 1],
            ..Default::default()
        };
        if let Err(e) = tick(&cfg_now, &mut st, &mut out) {
            out.error = Some(format!("Audio: {e}"));
            // Se reintenta todo desde cero (servidor de audio reiniciado...).
            st = State::default();
        }
        st.tick += 1;
        if stop.load(Ordering::Relaxed) {
            break;
        }
        *snap.lock().unwrap() = out;
        thread::sleep(TICK);
    }
}

fn device_info(b: &Block, default: &str) -> DeviceInfo {
    let name = pulse::description(b);
    let id = b.field("Name").to_string();
    DeviceInfo {
        is_default: id == default,
        is_virtual: is_virtual_device(&name) || b.prop("factory.name").contains("null") || b.field("Driver").contains("null"),
        id,
        name,
        peak: 0.0,
    }
}

/// Lista de dispositivos de salida/entrada (fuera del hilo de audio).
pub fn list_devices() -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
    let (ds, dsrc) = pulse::defaults();
    let outs = pulse::list("sinks").unwrap_or_default().iter().map(|b| device_info(b, &ds)).collect();
    let ins = pulse::list("sources")
        .unwrap_or_default()
        .iter()
        .filter(|b| !pulse::is_monitor(b))
        .map(|b| device_info(b, &dsrc))
        .collect();
    (outs, ins)
}

fn tick(cfg: &Config, st: &mut State, out: &mut Snapshot) -> Result<(), String> {
    if st.sinks.is_empty() || st.tick % DEVICES_EVERY == 0 {
        st.sinks = pulse::list("sinks")?;
        st.sources = pulse::list("sources")?.into_iter().filter(|b| !pulse::is_monitor(b)).collect();
        let (s, src) = pulse::defaults();
        st.default_sink = s;
        st.default_source = src;
    }

    let mut outputs: Vec<DeviceInfo> = st.sinks.iter().map(|b| device_info(b, &st.default_sink)).collect();
    outputs.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));
    let mut inputs: Vec<DeviceInfo> = st.sources.iter().map(|b| device_info(b, &st.default_source)).collect();
    inputs.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));
    out.out_name = outputs.iter().find(|d| d.is_default).map(|d| d.name.clone()).unwrap_or_default();

    // Indice de sink -> (nombre, descripcion).
    let sink_by_index: HashMap<u32, (String, String)> =
        st.sinks.iter().map(|b| (b.index, (b.field("Name").to_string(), pulse::description(b)))).collect();

    let inputs_now = pulse::list("sink-inputs")?;
    let mut seen = HashSet::new();
    for si in &inputs_now {
        let pid: u32 = si.prop("application.process.id").parse().unwrap_or(0);
        let mut exe = si.prop("application.process.binary").to_string();
        if exe.is_empty() {
            exe = si.prop("application.name").to_string();
        }
        if exe.is_empty() {
            exe = format!("stream {}", si.index);
        }
        let router = is_router(&exe);
        let cat = cfg.classify(&exe);
        let sink_idx: u32 = si.field("Sink").parse().unwrap_or(u32::MAX);
        let (sink_name, sink_desc) = sink_by_index
            .get(&sink_idx)
            .map(|(n, d)| (n.to_string(), d.clone()))
            .unwrap_or_default();
        let active = si.field("Corked") != "yes";

        if !router {
            let c = cfg.cat(cat);
            let want = (c.volume.clamp(0.0, 1.0), c.muted);
            if st.applied.get(&si.index) != Some(&want) {
                let idx = si.index.to_string();
                let _ = pulse::pactl(&["set-sink-input-volume", &idx, &pulse::pct(want.0)]);
                let _ = pulse::pactl(&["set-sink-input-mute", &idx, if want.1 { "1" } else { "0" }]);
                st.applied.insert(si.index, want);
            }
            route(cfg, st, si.index, cat, &exe, &sink_name, &outputs);
        }
        seen.insert(si.index);
        out.sessions.push(SessionInfo {
            pid,
            exe,
            category: cat,
            peak: 0.0,
            active,
            device: sink_desc,
            router,
        });
    }
    st.applied.retain(|k, _| seen.contains(k));
    st.routed.retain(|k, _| seen.contains(k));
    st.route_failed.retain(|k, _| seen.contains(k));
    out.route_error = st.route_failed.values().next().cloned();

    tick_mic(cfg, st, out, &inputs);
    out.outputs = outputs;
    out.inputs = inputs;
    Ok(())
}

/// Manda el programa al dispositivo de su categoria (o lo devuelve al
/// predeterminado si la categoria ya no tiene uno).
fn route(cfg: &Config, st: &mut State, idx: u32, cat: usize, exe: &str, current: &str, outputs: &[DeviceInfo]) {
    let want = &cfg.cat(cat).device;
    if st.route_failed.contains_key(&idx) {
        return;
    }
    let target = if want.is_empty() {
        // Solo se devuelve lo que Kyfa movio.
        if !st.routed.contains_key(&idx) {
            return;
        }
        st.default_sink.clone()
    } else {
        if !outputs.iter().any(|d| &d.id == want) {
            return; // desconectado: el servidor de audio ya lo manda al predeterminado
        }
        want.clone()
    };
    if target.is_empty() || target == current {
        if want.is_empty() {
            st.routed.remove(&idx);
        }
        return;
    }
    match pulse::pactl(&["move-sink-input", &idx.to_string(), &target]) {
        Ok(_) => {
            if want.is_empty() {
                st.routed.remove(&idx);
            } else {
                st.routed.insert(idx, target);
            }
        }
        Err(e) => {
            st.route_failed.insert(idx, format!("«{exe}» a su dispositivo: {e}"));
        }
    }
}

fn tick_mic(cfg: &Config, st: &mut State, out: &mut Snapshot, inputs: &[DeviceInfo]) {
    let mic = inputs
        .iter()
        .find(|d| !cfg.mic.device.is_empty() && d.id == cfg.mic.device)
        .or_else(|| inputs.iter().find(|d| d.is_default))
        .or(inputs.first());
    let Some(mic) = mic else {
        out.mic_ok = false;
        return;
    };
    let want = (mic.id.clone(), cfg.mic.volume.clamp(0.0, 1.0), cfg.mic.muted);
    if st.applied_mic.as_ref() != Some(&want) {
        let ok = pulse::pactl(&["set-source-volume", &want.0, &pulse::pct(want.1)]).is_ok()
            && pulse::pactl(&["set-source-mute", &want.0, if want.2 { "1" } else { "0" }]).is_ok();
        if ok {
            st.applied_mic = Some(want);
        }
    }
    out.mic_ok = true;
    out.mic_name = mic.name.clone();
    out.mic_peak = 0.0;
}
