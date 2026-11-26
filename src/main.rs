#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// Fuera de Windows no se usan el motor virtual ni su DSP: sin avisos por eso.
#![cfg_attr(not(windows), allow(dead_code))]

mod clips;
mod config;
mod core;
mod dsp;
mod eq;
mod hotkey_parse;
mod media;
mod model;
mod platform;
mod supervisor;
mod ui;

#[cfg(windows)]
mod audio_win;
#[cfg(windows)]
mod engine_win;
#[cfg(windows)]
mod hotkeys_win;
#[cfg(windows)]
mod loopback_win;
#[cfg(windows)]
mod monitors_win;
#[cfg(windows)]
mod recorder_win;
#[cfg(windows)]
mod routing_win;
#[cfg(windows)]
mod sys_win;
#[cfg(windows)]
mod virtual_setup_win;
#[cfg(not(windows))]
mod stubs;
#[cfg(target_os = "linux")]
mod audio_linux;
#[cfg(target_os = "linux")]
mod monitors_linux;
#[cfg(target_os = "linux")]
mod pulse_linux;
#[cfg(target_os = "linux")]
mod recorder_linux;
#[cfg(target_os = "linux")]
mod sys_linux;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn main() -> eframe::Result {
    // DPI por monitor: coordenadas reales de cada pantalla (miniaturas nitidas)
    // y la interfaz se reescala sola al mover la ventana a otro monitor.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Proceso elevado de "Crear dispositivo Kyfa": hace su trabajo y sale.
    #[cfg(windows)]
    if std::env::args().any(|a| a == virtual_setup_win::ARG) {
        std::process::exit(virtual_setup_win::elevated_main());
    }

    #[cfg(all(windows, debug_assertions))]
    if std::env::args().any(|a| a == "--selftest") {
        selftest::run();
        return Ok(());
    }

    let core = Arc::new(core::Core::new(config::Config::load()));
    let stop = Arc::new(AtomicBool::new(false));

    // KYFA_SHOT (capturas del diseno): sin motor, para no tocar el audio real.
    let shot = cfg!(debug_assertions) && std::env::var_os("KYFA_SHOT").is_some();
    if shot {
        core.suspend_clips_for_shot();
    }
    let engine_cfg = if shot {
        let mut c = core.cfg.lock().unwrap().clone();
        c.engine.enabled = false;
        std::sync::Arc::new(std::sync::Mutex::new(c))
    } else {
        core.cfg.clone()
    };
    // Hilos de audio y del motor, vigilados; tambien reactiva los clips si el
    // interruptor quedo encendido la ultima vez.
    let supervisor = supervisor::spawn(core.clone(), engine_cfg, stop.clone());
    let hotkeys = platform::spawn_hotkeys(core.clone(), stop.clone());

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(config::APP_NAME)
            // Linux: une la ventana con kyfa.desktop (icono y nombre en el panel).
            .with_app_id("kyfa")
            .with_icon(std::sync::Arc::new(eframe::egui::IconData {
                rgba: include_bytes!("../assets/kyfa-64.rgba").to_vec(),
                width: 64,
                height: 64,
            }))
            .with_inner_size(shot_size().unwrap_or([1120.0, 760.0]))
            .with_min_inner_size([480.0, 520.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let app_core = core.clone();
    let result = eframe::run_native(
        config::APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, app_core)))),
    );

    stop.store(true, Ordering::Relaxed);
    let _ = supervisor.join();
    core.stop_recording();
    core.save_cfg();
    let _ = hotkeys.join();
    result
}

/// Solo en desarrollo: `KYFA_SIZE=1400x1500` (para capturas del diseno).
fn shot_size() -> Option<[f32; 2]> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let v = std::env::var("KYFA_SIZE").ok()?;
    let (w, h) = v.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

/// Diagnostico de desarrollo: `cargo run -- --selftest`
#[cfg(all(windows, debug_assertions))]
mod selftest {
    use crate::loopback_win::{probe, Target};
    use crate::{config, core, monitors_win};
    use std::sync::Arc;
    use std::time::Duration;

    /// `--devices`: prueba el cambio de dispositivo y el motor sin cambiar nada
    /// (re-aplica el predeterminado actual y rutea este mismo proceso).
    fn devices() {
        let (outs, ins) = crate::audio_win::list_devices();
        for d in outs.iter().chain(&ins) {
            println!(
                "{} virtual={} pred={} volumen={:?}",
                d.name,
                d.is_virtual,
                d.is_default,
                crate::audio_win::endpoint_volume(&d.id)
            );
        }
        if let Some(d) = outs.iter().find(|d| d.is_default) {
            println!("re-aplicar salida predeterminada: {:?}", crate::platform::set_default_device(&d.id));
            let mut r = crate::routing_win::AppRouter::default();
            let pid = std::process::id();
            println!("rutear este proceso: {:?}", r.route(pid, &d.id));
            println!("devolverlo al predeterminado: {:?}", r.route(pid, ""));
        }
        if let Some(d) = ins.iter().find(|d| d.is_default) {
            println!("re-aplicar micro predeterminado: {:?}", crate::platform::set_default_device(&d.id));
        }
        let mut cfg = config::Config::default();
        cfg.engine.enabled = true;
        let snap = crate::model::Snapshot { outputs: outs, inputs: ins, ..Default::default() };
        println!("plan del motor: {:?}", crate::engine_win::plan(&cfg, &snap));
        let c = Arc::new(std::sync::Mutex::new(cfg));
        let s = Arc::new(std::sync::Mutex::new(snap));
        let st = Arc::new(std::sync::Mutex::new(crate::model::EngineStatus::default()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let h = crate::platform::spawn_engine(c, s, st.clone(), stop.clone(), Default::default());
        std::thread::sleep(Duration::from_millis(800));
        // Con --beep suena un aviso corto por la salida de Windows (un canal virtual
        // si esta Sonar) y se mide si sale por el motor.
        // Con --beep, Kyfa misma reproduce un tono suave en el canal predeterminado
        // (Sonar Gaming aqui) y se mide si sale por el motor hacia la salida fisica.
        let tone = if std::env::args().any(|a| a == "--beep") {
            let target = crate::platform::default_output_id();
            Some(crate::engine_win::test_tone(target, 0.2))
        } else {
            None
        };
        let mut max_out = 0.0f32;
        let mut max_bus = 0.0f32;
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            let e = st.lock().unwrap();
            max_out = max_out.max(e.out_peak);
            max_bus = e.buses.iter().fold(max_bus, |m, b| m.max(b.2));
        }
        drop(tone);
        println!("pico en canales={max_bus:.3} pico en la salida={max_out:.3}");
        {
            let e = st.lock().unwrap();
            println!(
                "motor: running={} salida={} canales={} error={:?}",
                e.running,
                e.output_name,
                e.buses.len(),
                e.error
            );
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = h.join();
    }

    /// `--crear-onda`: hace lo mismo que el boton "Crear dispositivo Kyfa" y
    /// comprueba que el audio que entra en «Kyfa» sale por la salida fisica.
    /// Al terminar devuelve la salida de Windows y la config como estaban.
    fn crear_onda() {
        let cfg_path = config::config_path();
        let cfg_backup = std::fs::read(&cfg_path).ok();
        let prev_out = crate::platform::default_output_id();
        let c = Arc::new(core::Core::new(config::Config::load()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let audio = crate::platform::spawn_audio(c.cfg.clone(), c.snap.clone(), stop.clone(), Default::default());
        let engine = crate::platform::spawn_engine(c.cfg.clone(), c.snap.clone(), c.engine.clone(), stop.clone(), Default::default());
        std::thread::sleep(Duration::from_millis(1500));
        c.create_onda_device();
        let mut last = String::new();
        let ok = loop {
            let st = c.setup.lock().unwrap().clone();
            let now = format!("{st:?}");
            if now != last {
                println!("estado: {now}");
                last = now;
            }
            match st {
                crate::model::SetupState::Done(_) => break true,
                crate::model::SetupState::Failed(_) => break false,
                _ => std::thread::sleep(Duration::from_millis(200)),
            }
        };
        if ok {
            let snap = c.snap.lock().unwrap().clone();
            for d in snap.outputs.iter().chain(&snap.inputs) {
                println!("dispositivo: {} pred={}", d.name, d.is_default);
            }
            std::thread::sleep(Duration::from_secs(2));
            let onda = crate::model::onda_output(&snap.outputs).map(|d| d.id.clone()).unwrap_or_default();
            let tone = crate::engine_win::test_tone(onda, 0.1);
            let (mut bus, mut out) = (0.0f32, 0.0f32);
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(100));
                let e = c.engine.lock().unwrap();
                out = out.max(e.out_peak);
                bus = e.buses.iter().fold(bus, |m, b| m.max(b.2));
            }
            drop(tone);
            let e = c.engine.lock().unwrap().clone();
            println!(
                "motor: running={} salida={} canales={:?} error={:?}",
                e.running, e.output_name, e.buses.iter().map(|b| &b.1).collect::<Vec<_>>(), e.error
            );
            println!("pico en «Kyfa»={bus:.3} pico en la salida fisica={out:.3}");
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = engine.join();
        let _ = audio.join();
        println!("devolver la salida de Windows: {:?}", crate::platform::set_default_device(&prev_out));
        match cfg_backup {
            Some(b) => {
                let _ = std::fs::write(&cfg_path, b);
            }
            None => {
                let _ = std::fs::remove_file(&cfg_path);
            }
        }
        println!("config restaurada");
    }

    /// `--doble`: lo que oye Discord al transmitir la pantalla. Un proceso hijo
    /// suena en «Kyfa»; este proceso corre el motor (Kyfa -> bocinas) y graba
    /// "todo menos un proceso ajeno", como Discord. Cada pitido deberia
    /// contarse una vez; si se cuenta dos, el audio se oye doble.
    fn doble() {
        let (outs, _) = crate::audio_win::list_devices();
        let Some(onda) = crate::model::onda_output(&outs).cloned() else {
            println!("no hay dispositivo Kyfa");
            return;
        };
        if let Some(id) = std::env::args().skip_while(|a| a != "--pitidos").nth(1) {
            let _t = crate::engine_win::test_bursts(id);
            std::thread::sleep(Duration::from_secs(6));
            return;
        }
        let mut cfg = config::Config::load();
        cfg.engine.enabled = true;
        cfg.engine.buses = vec![onda.id.clone()];
        cfg.engine.mic_out.clear();
        let snap = crate::model::Snapshot { outputs: outs, ..Default::default() };
        let c = Arc::new(std::sync::Mutex::new(cfg));
        let s = Arc::new(std::sync::Mutex::new(snap));
        let st = Arc::new(std::sync::Mutex::new(crate::model::EngineStatus::default()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let h = crate::platform::spawn_engine(c, s, st.clone(), stop.clone(), Default::default());
        let exe = std::env::current_exe().unwrap();
        let mut child = std::process::Command::new(exe)
            .args(["--selftest", "--doble", "--pitidos", &onda.id])
            .spawn()
            .unwrap();
        // Proceso ajeno que hace de "Discord" (no suena).
        let mut discord = std::process::Command::new("cmd").args(["/c", "ping -n 8 127.0.0.1 >nul"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let r = crate::loopback_win::count_onsets(crate::loopback_win::Target::AllExcept(discord.id()), 3.2);
        {
            let e = st.lock().unwrap();
            println!("motor: running={} exclusivo={} salida={} error={:?}", e.running, e.exclusive, e.output_name, e.error);
        }
        println!("pitidos enviados en 3.2 s: 8; pitidos que oye \"Discord\": {r:?}");
        let _ = child.wait();
        let _ = discord.kill();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = h.join();
    }

    pub fn run() {
        if std::env::args().any(|a| a == "--doble") {
            doble();
            return;
        }
        if std::env::args().any(|a| a == "--crear-onda") {
            crear_onda();
            return;
        }
        if std::env::args().any(|a| a == "--devices") {
            devices();
            return;
        }
        for m in monitors_win::list() {
            let t = monitors_win::thumbnail(&m, 320).map(|(w, h, _)| (w, h));
            println!("pantalla: {m:?} miniatura={t:?}");
        }
        // Cada salida mientras suena una alarma: muestra por cual pasa el audio.
        let _beep = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "$p=New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Alarm01.wav'; $p.PlayLooping(); Start-Sleep 30",
            ])
            .spawn();
        std::thread::sleep(Duration::from_millis(800));
        let (outs, ins) = crate::audio_win::list_devices();
        for d in &outs {
            let r = probe(Target::Output(d.id.clone()), 1.5);
            println!("salida '{}' pred={} -> {:?}", d.name, d.is_default, r);
        }
        if let Ok(mut b) = _beep {
            println!("programa (pid {}) -> {:?}", b.id(), probe(Target::Process(b.id()), 1.5));
            let _ = b.kill();
        }
        for d in &ins {
            println!("entrada '{}' pred={}", d.name, d.is_default);
        }
        println!("microfono 2 s: {:?}", probe(Target::Mic(String::new()), 2.0));

        // Grabacion real: buffer de 6 s, se reproduce un sonido y se guarda un clip.
        let secs: u32 = std::env::args()
            .skip_while(|a| a != "--clip")
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if secs == 0 {
            return;
        }
        let mut cfg = config::Config::load();
        cfg.clip.seconds = secs;
        let out = std::env::temp_dir().join("onda-selftest");
        cfg.clip.output_dir = out.to_string_lossy().into_owned();
        cfg.clip.buffer_dir = out.join("buffer").to_string_lossy().into_owned();
        if let Some(enc) = std::env::args().skip_while(|a| a != "--enc").nth(1) {
            cfg.clip.encoder = enc;
        }
        let c = Arc::new(core::Core::new(cfg));
        // Igual que la app: el hilo de audio llena la lista de dispositivos y programas.
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let audio = crate::platform::spawn_audio(c.cfg.clone(), c.snap.clone(), stop.clone(), Default::default());
        std::thread::sleep(Duration::from_millis(500));
        c.start_recording();
        let _sound = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "$p=New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Alarm01.wav'; $p.PlayLooping(); Start-Sleep 60",
            ])
            .spawn();
        std::thread::sleep(Duration::from_secs(secs as u64 + 3));
        let st = c.clip_status();
        println!(
            "grabando={} buffer={:.1}s pico_audio={:.3} aviso={:?}",
            st.recording, st.buffered, st.mix_peak, st.audio_warning
        );
        c.save_clip();
        std::thread::sleep(Duration::from_secs(4));
        for e in c.log.entries() {
            println!("[{:?}] {} {:?}", e.level, e.msg, e.path);
        }
        c.stop_recording();
        if let Ok(mut s) = _sound {
            let _ = s.kill();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = audio.join();
    }
}
