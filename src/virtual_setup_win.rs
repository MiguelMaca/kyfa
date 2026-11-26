//! "Crear dispositivo Kyfa": deja en Windows un dispositivo llamado «Kyfa».
//!
//! Windows no deja que un programa cree un dispositivo de audio sin un driver de
//! kernel firmado. Por eso Kyfa usa el driver firmado de VB-CABLE (donationware,
//! vb-audio.com/Cable): lo descarga de su web oficial, lo instala y renombra sus
//! dos puntas:
//!   "CABLE Input"  (salida)  -> «Kyfa»            : lo eliges en Windows y los programas suenan por ahi.
//!   "CABLE Output" (entrada) -> «Kyfa - retorno»  : lo que Kyfa escucha; no es un microfono.
//! Despues la app pone «Kyfa» como predeterminado de Windows y enciende el motor,
//! que manda la mezcla a los audifonos o bocina que elijas dentro de Kyfa.
//!
//! Instalar el driver requiere permisos de administrador: la app se relanza a si
//! misma elevada con `--crear-dispositivo` (un solo aviso de Windows) y ese
//! proceso instala, renombra y termina. Si VB-CABLE ya esta, solo se renombra
//! (Windows deja renombrar dispositivos sin ser administrador).

use crate::model::{cable_extras, find_cable, DeviceInfo, SetupState};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, PROPERTYKEY};
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0_0};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READWRITE,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// Paquete oficial de VB-CABLE (el que enlaza vb-audio.com/Cable).
const CABLE_URL: &str = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip";
pub const ARG: &str = "--crear-dispositivo";
pub const OUT_NAME: &str = "Kyfa";
pub const RETURN_NAME: &str = "Kyfa - retorno";

/// Nombre del dispositivo como se ve en Panel de sonido (sin el del driver).
const PKEY_DEVICE_DESC: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 2,
};

fn log_path() -> PathBuf {
    std::env::temp_dir().join("onda-crear-dispositivo.log")
}

// ------------------------------------------------------------------ App normal

/// Lanza el proceso elevado y espera a que termine.
pub fn run_elevated(state: &Arc<Mutex<SetupState>>) -> Result<(), String> {
    let set = |s: &str| *state.lock().unwrap() = SetupState::Working(s.into());
    // Con VB-CABLE ya instalado basta renombrarlo, y eso no pide administrador.
    let (outs, ins) = devices();
    if find_cable(&outs, &ins).is_some() {
        set("Renombrando VB-CABLE a «Kyfa»…");
        return setup(&|_| {});
    }
    set("Esperando permiso de administrador…");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log = log_path();
    let _ = std::fs::remove_file(&log);
    let params = format!("{ARG} \"{}\"", log.display());
    let code = unsafe {
        let file = HSTRING::from(exe.as_os_str());
        let args = HSTRING::from(params);
        let verb = HSTRING::from("runas");
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).map_err(|_| "Cancelaste el permiso de administrador.".to_string())?;
        set("Instalando el dispositivo Kyfa (puede tardar un minuto)…");
        let _ = WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        code
    };
    let msg = std::fs::read_to_string(&log).unwrap_or_default();
    let last = msg.lines().last().unwrap_or("").to_string();
    if code == 0 {
        Ok(())
    } else if last.is_empty() {
        Err(format!("La instalación terminó con el código {code}."))
    } else {
        Err(last)
    }
}

// ------------------------------------------------------------- Proceso elevado

/// Punto de entrada de `onda.exe --crear-dispositivo <log>` (ya elevado).
pub fn elevated_main() -> i32 {
    let log = std::env::args()
        .skip_while(|a| a != ARG)
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(log_path);
    let write = |m: &str| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(f, "{m}");
        }
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    match setup(&write) {
        Ok(()) => {
            write("Listo: el dispositivo Kyfa está creado.");
            0
        }
        Err(e) => {
            write(&e);
            1
        }
    }
}

fn devices() -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
    crate::audio_win::list_devices()
}

fn setup(write: &dyn Fn(&str)) -> Result<(), String> {
    let (outs, ins) = devices();
    if find_cable(&outs, &ins).is_none() {
        install_cable(write)?;
    }
    // El driver recien instalado tarda unos segundos en aparecer.
    let deadline = Instant::now() + Duration::from_secs(45);
    let (render, capture) = loop {
        let (outs, ins) = devices();
        if let Some(c) = find_cable(&outs, &ins) {
            break c;
        }
        if Instant::now() > deadline {
            return Err("VB-CABLE se instaló pero Windows aún no muestra el dispositivo. \
                        Reinicia el equipo y vuelve a pulsar «Crear dispositivo Kyfa»."
                .into());
        }
        std::thread::sleep(Duration::from_millis(1000));
    };
    // Para que en Windows solo se vea «Kyfa».
    let (outs, _) = devices();
    for id in cable_extras(&outs) {
        if let Err(e) = crate::routing_win::set_device_visible(&id, false) {
            write(&format!("No se pudo ocultar CABLE In 16ch: {e}"));
        }
    }
    write(&format!("Renombrando {}", render.name));
    rename(&render.id, OUT_NAME)?;
    if let Some(c) = capture {
        write(&format!("Renombrando {}", c.name));
        rename(&c.id, RETURN_NAME)?;
    }
    Ok(())
}

fn install_cable(write: &dyn Fn(&str)) -> Result<(), String> {
    let dir = std::env::temp_dir().join("onda-vbcable");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("vbcable.zip");
    write("Descargando VB-CABLE de vb-audio.com…");
    let script = format!(
        "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol='Tls12'; \
         Invoke-WebRequest -UseBasicParsing -Uri '{CABLE_URL}' -OutFile '{}'; \
         Expand-Archive -Force -LiteralPath '{}' -DestinationPath '{}'",
        zip.display(),
        zip.display(),
        dir.display()
    );
    powershell(&script).map_err(|e| format!("No se pudo descargar VB-CABLE: {e}"))?;

    let setup = setup_exe(&dir).ok_or("El paquete de VB-CABLE no trae el instalador esperado.")?;
    write("Instalando el driver de VB-CABLE…");
    // -i instala y -h lo hace sin ventana; si una version no los acepta, se ve
    // su ventana y basta con pulsar "Install Driver".
    let st = std::process::Command::new(&setup)
        .args(["-i", "-h"])
        .current_dir(&dir)
        .status()
        .map_err(|e| format!("No se pudo abrir el instalador de VB-CABLE: {e}"))?;
    if !st.success() {
        write(&format!("El instalador de VB-CABLE terminó con {st}."));
    }
    Ok(())
}

fn setup_exe(dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(target_arch = "aarch64") {
        "VBCABLE_Setup_ARM64.exe"
    } else if cfg!(target_pointer_width = "64") {
        "VBCABLE_Setup_x64.exe"
    } else {
        "VBCABLE_Setup.exe"
    };
    let p = dir.join(name);
    p.exists().then_some(p)
}

fn powershell(script: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("error desconocido").trim().to_string())
    }
}

/// Igual que `rename`, desde cualquier hilo (inicializa COM).
pub fn rename_device(id: &str, name: &str) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    rename(id, name)
}

/// Cambia el nombre que Windows muestra para el dispositivo.
pub fn rename(id: &str, name: &str) -> Result<(), String> {
    unsafe {
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let dev = en.GetDevice(&HSTRING::from(id)).map_err(|e| e.message())?;
        let store = dev
            .OpenPropertyStore(STGM_READWRITE)
            .map_err(|e| format!("Windows no dejó renombrar el dispositivo: {}", e.message()))?;
        let mut wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // VT_LPWSTR que apunta a nuestro buffer: SetValue copia el valor y no se
        // libera con PropVariantClear (el buffer es nuestro).
        let mut pv: PROPVARIANT = std::mem::zeroed();
        let inner: &mut PROPVARIANT_0_0 = &mut pv.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(wide.as_mut_ptr());
        let pv = std::mem::ManuallyDrop::new(pv);
        store
            .SetValue(&PKEY_DEVICE_DESC, &*pv)
            .map_err(|e| format!("No se pudo renombrar: {}", e.message()))?;
        store
            .Commit()
            .map_err(|e| format!("No se pudo guardar el nombre: {}", e.message()))?;
        Ok(())
    }
}
