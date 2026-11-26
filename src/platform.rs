//! Selecciona la implementacion segun el sistema operativo.
//! En Windows se usa WASAPI/DXGI de verdad; en otros SO hay stubs para poder
//! compilar y probar la logica neutral (tests, interfaz).

#[cfg(windows)]
pub use crate::audio_win::spawn as spawn_audio;
#[cfg(all(windows, debug_assertions))]
pub use crate::audio_win::default_output_id;
#[cfg(windows)]
pub use crate::engine_win::spawn as spawn_engine;
#[cfg(windows)]
pub use crate::hotkeys_win::spawn as spawn_hotkeys;
#[cfg(windows)]
pub use crate::routing_win::set_default_device;
#[cfg(windows)]
pub use crate::monitors_win::{list as list_monitors, thumbnail as monitor_thumbnail};
#[cfg(windows)]
pub use crate::recorder_win::Recorder;
#[cfg(windows)]
pub use crate::virtual_setup_win::run_elevated as create_virtual_device;
#[cfg(windows)]
pub use crate::virtual_setup_win::rename_device;

#[cfg(not(windows))]
pub use crate::stubs::{
    list_monitors, monitor_thumbnail, set_default_device, create_virtual_device, rename_device, spawn_audio, spawn_engine, spawn_hotkeys,
    Recorder,
};

#[cfg(windows)]
pub use crate::sys_win::{foreground_window, pick_folder, recycle};

#[cfg(not(windows))]
pub fn foreground_window() -> isize {
    0
}
#[cfg(not(windows))]
pub fn pick_folder(_owner: isize, _initial: &std::path::Path, _title: &str) -> Option<std::path::PathBuf> {
    None
}
#[cfg(not(windows))]
pub fn recycle(path: &std::path::Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// Detecta que el equipo desperto de una suspension (o que el hilo estuvo
/// congelado varios segundos). Tras eso los flujos de audio de Windows suelen
/// quedar "vivos" pero rotos: hay que recrearlos.
pub struct WakeWatch {
    suspended: u64,
    wall: std::time::SystemTime,
}

impl Default for WakeWatch {
    fn default() -> Self {
        Self { suspended: suspended_ms(), wall: std::time::SystemTime::now() }
    }
}

impl WakeWatch {
    /// `true` una vez por cada despertar. Llamarlo al menos cada segundo.
    pub fn woke(&mut self) -> bool {
        let s = suspended_ms();
        let now = std::time::SystemTime::now();
        let gap = now.duration_since(self.wall).map(|d| d.as_secs()).unwrap_or(0);
        let woke = s >= self.suspended + 1000 || gap >= 10;
        self.suspended = s;
        self.wall = now;
        woke
    }
}

#[cfg(windows)]
fn suspended_ms() -> u64 {
    crate::sys_win::suspended_ms()
}
#[cfg(not(windows))]
fn suspended_ms() -> u64 {
    0
}
