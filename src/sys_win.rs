//! Utilidades de Windows que no son de audio:
//! - `suspended_ms`: cuanto tiempo estuvo suspendido el equipo (para reiniciar el
//!   audio y la grabacion al despertar, cuando los dispositivos quedan "zombis").
//! - `pick_folder`: el selector de carpetas nativo de Windows.
//! - `recycle`: enviar un archivo a la Papelera de reciclaje.

use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SHFileOperationW,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOS_FORCEFILESYSTEM,
    FOS_PICKFOLDERS, FO_DELETE, SHFILEOPSTRUCTW, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Milisegundos que el equipo paso suspendido o hibernando desde que encendio.
/// Sube de golpe al despertar: quien lo compare entre dos lecturas sabe que
/// hubo una suspension aunque su propio hilo no se haya enterado.
pub fn suspended_ms() -> u64 {
    unsafe {
        let total = GetTickCount64();
        let mut awake = 0u64;
        if !QueryUnbiasedInterruptTime(&mut awake).as_bool() {
            return 0;
        }
        total.saturating_sub(awake / 10_000)
    }
}

/// Ventana en primer plano (la de Kyfa al hacer clic) para que el dialogo sea modal.
pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

/// Selector de carpetas de Windows. Bloquea hasta que el usuario elige o cancela,
/// asi que se llama desde un hilo aparte (crea su propio apartamento COM).
pub fn pick_folder(owner: isize, initial: &Path, title: &str) -> Option<PathBuf> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        let r = (|| -> Option<PathBuf> {
            let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            let t = HSTRING::from(title);
            let _ = dlg.SetTitle(PCWSTR(t.as_ptr()));
            if initial.is_dir() {
                let p = HSTRING::from(initial.as_os_str());
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(p.as_ptr()), None) {
                    let _ = dlg.SetFolder(&item);
                }
            }
            dlg.Show(Some(HWND(owner as *mut _))).ok()?;
            let item = dlg.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = name.to_string().ok();
            CoTaskMemFree(Some(name.0 as *const _));
            s.map(PathBuf::from)
        })();
        if init {
            CoUninitialize();
        }
        r
    }
}

/// Manda un archivo a la Papelera (se puede recuperar).
pub fn recycle(path: &Path) -> Result<(), String> {
    let mut from: Vec<u16> = path.as_os_str().encode_wide_vec();
    from.push(0);
    from.push(0); // lista terminada en doble nulo
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r == 0 && !op.fAnyOperationsAborted.as_bool() {
        Ok(())
    } else {
        Err(format!("Windows no pudo mover el archivo a la Papelera (código {r})"))
    }
}

trait EncodeWide {
    fn encode_wide_vec(&self) -> Vec<u16>;
}

impl EncodeWide for std::ffi::OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().collect()
    }
}
