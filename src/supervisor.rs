//! Supervisor: mantiene sanos los hilos de audio y la grabacion de clips.
//!
//! - Al despertar el equipo de una suspension, Windows reactiva los
//!   dispositivos de audio y la captura de pantalla. Los hilos de audio y del
//!   motor se recrean solos (ver `WakeWatch`); aqui se reinicia la grabacion de
//!   clips (ffmpeg pierde la captura de pantalla y el audio queda desfasado).
//! - Si un hilo deja de latir (una llamada de Windows colgada), se reemplaza por
//!   uno nuevo en vez de dejar la app sin audio ni cambio de dispositivos.
//! - Con el interruptor de clips encendido, si la grabacion se cae se vuelve a
//!   activar sola (esperando cada vez mas entre intentos).

use crate::config::Config;
use crate::core::{Beat, Core, Level};
use crate::platform::{self, WakeWatch};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Sin latido durante esto, el hilo se considera colgado.
const HUNG: Duration = Duration::from_secs(10);
/// Espera tras despertar antes de reactivar los clips (dispositivos y pantalla).
const AFTER_WAKE: Duration = Duration::from_secs(4);

type SpawnFn = Box<dyn Fn(Arc<AtomicBool>, Arc<Beat>) -> JoinHandle<()> + Send>;

struct Worker {
    name: &'static str,
    stop: Arc<AtomicBool>,
    beat: Arc<Beat>,
    handle: Option<JoinHandle<()>>,
    spawn: SpawnFn,
}

impl Worker {
    fn new(name: &'static str, spawn: SpawnFn) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let beat = Arc::new(Beat::default());
        let handle = Some(spawn(stop.clone(), beat.clone()));
        Self { name, stop, beat, handle, spawn }
    }

    /// Suelta el hilo colgado (sale solo si algun dia se desbloquea) y crea otro.
    fn replace(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        drop(self.handle.take());
        self.stop = Arc::new(AtomicBool::new(false));
        self.beat = Arc::new(Beat::default());
        self.handle = Some((self.spawn)(self.stop.clone(), self.beat.clone()));
    }

    fn shutdown(&mut self, deadline: Instant) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            while !h.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

/// Arranca los hilos de audio y del motor y los vigila hasta que `stop`.
pub fn spawn(core: Arc<Core>, engine_cfg: Arc<Mutex<Config>>, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("supervisor".into())
        .spawn(move || run(core, engine_cfg, stop))
        .expect("no se pudo crear el supervisor")
}

fn run(core: Arc<Core>, engine_cfg: Arc<Mutex<Config>>, stop: Arc<AtomicBool>) {
    let mut workers = {
        let (cfg, snap) = (core.cfg.clone(), core.snap.clone());
        let audio = Worker::new(
            "audio",
            Box::new(move |s, b| platform::spawn_audio(cfg.clone(), snap.clone(), s, b)),
        );
        let (snap, status) = (core.snap.clone(), core.engine.clone());
        let engine = Worker::new(
            "motor",
            Box::new(move |s, b| platform::spawn_engine(engine_cfg.clone(), snap.clone(), status.clone(), s, b)),
        );
        [audio, engine]
    };

    let mut wake = WakeWatch::default();
    let mut resume_at: Option<Instant> = None;
    let mut next_try = Instant::now();
    let mut backoff = Duration::from_secs(3);
    let mut up_since: Option<Instant> = None;

    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(250));

        if wake.woke() {
            // Los latidos tambien se detuvieron durante la suspension.
            for w in &workers {
                w.beat.beat();
            }
            if core.clips_on() {
                // ffmpeg sigue "vivo" pero con la captura rota: se suelta ya y
                // se vuelve a crear cuando los dispositivos esten listos.
                core.stop_recording();
                resume_at = Some(Instant::now() + AFTER_WAKE);
            }
            core.log.push(Level::Info, "El equipo se reanudó: se reiniciaron el audio y los dispositivos.");
        }

        for w in workers.iter_mut() {
            if w.beat.age() > HUNG {
                core.log.push(
                    Level::Warn,
                    format!("El hilo de {} dejó de responder (Windows no contestaba); se reinició.", w.name),
                );
                w.replace();
            }
        }

        if let Some(t) = resume_at {
            if Instant::now() < t {
                continue;
            }
            resume_at = None;
            next_try = Instant::now();
            backoff = Duration::from_secs(3);
        }

        // Interruptor encendido: la grabacion debe estar viva.
        if core.clips_on() {
            if core.is_recording() {
                let since = *up_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(60) {
                    backoff = Duration::from_secs(3);
                }
            } else if Instant::now() >= next_try {
                up_since = None;
                core.start_recording();
                next_try = Instant::now() + backoff;
                backoff = (backoff * 2).min(Duration::from_secs(60));
            }
        } else {
            up_since = None;
            backoff = Duration::from_secs(3);
        }
    }

    let deadline = Instant::now() + Duration::from_secs(2);
    for w in workers.iter_mut() {
        w.shutdown(deadline);
    }
}
