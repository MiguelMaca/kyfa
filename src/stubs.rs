//! Implementaciones vacias de lo que un sistema no tiene (en Linux: el motor
//! virtual, crear el dispositivo y los atajos globales; en otros, todo).
#![cfg_attr(target_os = "linux", allow(dead_code, unused_imports))]

use crate::config::{ClipCfg, Config};
use crate::core::{Core, Notify};
use crate::model::{EngineStatus, MonitorInfo, Snapshot};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

pub fn spawn_audio(
    _cfg: Arc<Mutex<Config>>,
    snap: Arc<Mutex<Snapshot>>,
    _stop: Arc<AtomicBool>,
    _beat: Arc<crate::core::Beat>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        snap.lock().unwrap().error = Some("Kyfa aún no tiene audio en este sistema (solo Windows y Linux).".into());
    })
}

pub fn spawn_engine(
    _cfg: Arc<Mutex<Config>>,
    _snap: Arc<Mutex<Snapshot>>,
    _status: Arc<Mutex<EngineStatus>>,
    _stop: Arc<AtomicBool>,
    _beat: Arc<crate::core::Beat>,
) -> JoinHandle<()> {
    thread::spawn(|| {})
}

pub fn set_default_device(_id: &str) -> Result<(), String> {
    Err("solo disponible en Windows".into())
}

pub fn create_virtual_device(_state: &Arc<Mutex<crate::model::SetupState>>) -> Result<(), String> {
    Err("El dispositivo virtual de Kyfa solo existe en Windows.".into())
}

pub fn rename_device(_id: &str, _name: &str) -> Result<(), String> {
    Err("Solo en Windows.".into())
}

pub fn spawn_hotkeys(_core: Arc<Core>, _stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::spawn(|| {})
}

pub fn list_monitors() -> Vec<MonitorInfo> {
    Vec::new()
}

pub fn monitor_thumbnail(_m: &MonitorInfo, _max_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    None
}

pub struct Recorder {
    cfg: ClipCfg,
    monitor: MonitorInfo,
}

impl Recorder {
    pub fn start(
        _cfg: Arc<Mutex<Config>>,
        _snap: Arc<Mutex<Snapshot>>,
        _notify: Notify,
    ) -> Result<Self, String> {
        Err("solo disponible en Windows".into())
    }
    pub fn is_alive(&self) -> bool {
        false
    }
    pub fn exit_reason(&self) -> String {
        String::new()
    }
    pub fn save_clip(&self, _out_dir: &Path) -> Result<PathBuf, String> {
        Err("solo disponible en Windows".into())
    }
    pub fn audio_warning(&self) -> Option<String> {
        None
    }
    pub fn mix_peak(&self) -> f32 {
        0.0
    }
    pub fn audio_sources(&self) -> u32 {
        0
    }
    pub fn saving(&self) -> u32 {
        0
    }
    pub fn started(&self) -> Instant {
        Instant::now()
    }
    pub fn config(&self) -> &ClipCfg {
        &self.cfg
    }
    pub fn monitor(&self) -> &MonitorInfo {
        &self.monitor
    }
    pub fn encoder(&self) -> &'static str {
        ""
    }
}
