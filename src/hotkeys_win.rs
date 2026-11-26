//! Atajos globales (funcionan con el juego en primer plano y la ventana minimizada).

use crate::core::{Core, Level};
use crate::hotkey_parse;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY};

pub fn spawn(core: Arc<Core>, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || unsafe {
            let mut registered: Vec<i32> = Vec::new();
            let mut version = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let v = core.hotkey_version.load(Ordering::Relaxed);
                if v != version {
                    version = v;
                    for id in registered.drain(..) {
                        let _ = UnregisterHotKey(None, id);
                    }
                    let hk = core.cfg.lock().unwrap().hotkeys.clone();
                    for (id, text) in [
                        (1, &hk.save_clip),
                        (2, &hk.toggle_buffer),
                        (3, &hk.toggle_mic),
                    ] {
                        match hotkey_parse::parse(text) {
                            Some((mods, vk)) => {
                                if RegisterHotKey(None, id, HOT_KEY_MODIFIERS(mods), vk).is_ok() {
                                    registered.push(id);
                                } else {
                                    core.log.push(
                                        Level::Warn,
                                        format!("Atajo '{text}' no disponible (otro programa lo usa)."),
                                    );
                                }
                            }
                            None if text.trim().is_empty() => {}
                            None => core.log.push(Level::Warn, format!("Atajo invalido: '{text}'")),
                        }
                    }
                }

                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_HOTKEY {
                        match msg.wParam.0 {
                            1 => core.save_clip(),
                            2 => core.toggle_buffer(),
                            3 => core.toggle_mic(),
                            _ => {}
                        }
                    }
                }
                thread::sleep(Duration::from_millis(25));
            }
            for id in registered {
                let _ = UnregisterHotKey(None, id);
            }
        })
        .expect("no se pudo crear el hilo de atajos")
}
