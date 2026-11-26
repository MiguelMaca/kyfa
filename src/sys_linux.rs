//! Utilidades del escritorio en Linux: elegir carpeta, papelera, abrir archivos
//! y reproducir audio (todo con programas estandar del escritorio).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

/// Selector de carpetas: zenity (GNOME/GTK) o kdialog (KDE).
pub fn pick_folder(initial: &Path, title: &str) -> Option<PathBuf> {
    let mut start = initial.to_string_lossy().into_owned();
    if !start.ends_with('/') {
        start.push('/');
    }
    let tries: [(&str, Vec<String>); 2] = [
        (
            "zenity",
            vec!["--file-selection".into(), "--directory".into(), format!("--title={title}"), format!("--filename={start}")],
        ),
        ("kdialog", vec!["--getexistingdirectory".into(), start.clone(), "--title".into(), title.into()]),
    ];
    for (prog, args) in tries {
        match Command::new(prog).args(&args).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            Ok(o) => {
                let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
                return (o.status.success() && !p.is_empty()).then(|| PathBuf::from(p));
            }
            Err(_) => continue, // no instalado: probar el siguiente
        }
    }
    None
}

/// Manda a la papelera (gio / kioclient / trash-cli); si no hay ninguno, borra.
pub fn recycle(path: &Path) -> Result<(), String> {
    let tries: [(&str, &[&str]); 3] = [("gio", &["trash"]), ("kioclient5", &["move"]), ("trash-put", &[])];
    for (prog, pre) in tries {
        let mut c = Command::new(prog);
        c.args(pre).arg(path);
        if prog == "kioclient5" {
            c.arg("trash:/");
        }
        if let Ok(s) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
            if s.success() {
                return Ok(());
            }
        }
    }
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// Abre un archivo o carpeta con la aplicacion predeterminada.
pub fn open(p: &Path) {
    let _ = Command::new("xdg-open").arg(p).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Muestra el archivo en el gestor de archivos (o abre su carpeta).
pub fn reveal(p: &Path) {
    let uri = format!("file://{}", p.display());
    let shown = Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{uri}"))
        .arg("string:")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !shown {
        open(p.parent().unwrap_or(p));
    }
}

/// Salida de audio para el reproductor de clips: f32 estereo 48 kHz hacia la
/// salida predeterminada, por medio de `pacat` (PulseAudio / PipeWire).
pub struct Playback {
    stop: Arc<AtomicBool>,
    child: Option<Child>,
    thread: Option<JoinHandle<()>>,
}

impl Playback {
    pub fn start(mut fill: Box<dyn FnMut(&mut [f32]) + Send>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let child = Command::new("pacat")
            .args([
                "--playback",
                "--raw",
                "--format=float32le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=40",
                "--client-name=Kyfa",
                "--stream-name=Clip",
                // Para que el mezclador de Kyfa no lo trate como un programa mas.
                "--property=application.process.binary=kyfa",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        let mut child = child;
        let thread = child.as_mut().and_then(|c| c.stdin.take()).map(|mut stdin| {
            shrink_pipe(&stdin);
            let stop = stop.clone();
            thread::spawn(move || {
                // 10 ms por bloque; escribir bloquea cuando pacat va adelantado.
                let mut buf = vec![0f32; 480 * 2];
                let mut bytes = Vec::with_capacity(buf.len() * 4);
                while !stop.load(Ordering::Relaxed) {
                    buf.iter_mut().for_each(|s| *s = 0.0);
                    fill(&mut buf);
                    bytes.clear();
                    for s in &buf {
                        bytes.extend_from_slice(&s.to_le_bytes());
                    }
                    if stdin.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })
        });
        Playback { stop, child, thread }
    }
}

/// Tubo pequeno hacia pacat: el reloj del reproductor no se adelanta al audio.
fn shrink_pipe(stdin: &std::process::ChildStdin) {
    use std::os::fd::AsRawFd;
    unsafe {
        libc::fcntl(stdin.as_raw_fd(), libc::F_SETPIPE_SZ, 8192);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Fecha y hora local (anio, mes, dia, hora, minuto, segundo).
pub fn local_time() -> (u16, u16, u16, u16, u16, u16) {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (
            (tm.tm_year + 1900) as u16,
            (tm.tm_mon + 1) as u16,
            tm.tm_mday as u16,
            tm.tm_hour as u16,
            tm.tm_min as u16,
            tm.tm_sec as u16,
        )
    }
}
