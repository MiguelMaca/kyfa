//! Cambiar dispositivos de audio en Windows.
//!
//! Windows no tiene API publica para esto; se usan las mismas interfaces COM
//! que usan el panel de Sonido y "Volumen de aplicaciones y preferencias de
//! dispositivo" (y programas como EarTrumpet o SoundSwitch):
//!
//! - `IPolicyConfig::SetDefaultEndpoint`: dispositivo predeterminado global
//!   (salida o entrada) para los tres roles (consola, multimedia, comunicaciones).
//! - `IAudioPolicyConfigFactory::SetPersistedDefaultAudioEndpoint`: dispositivo
//!   de salida de UN programa (Windows lo recuerda por ejecutable).
//!
//! Se llaman por la tabla virtual (vtable) porque no estan en los metadatos de
//! Windows. Ambas requieren COM inicializado en el hilo que llama.

use std::ffi::c_void;
use windows::core::{Interface, GUID, HRESULT, HSTRING, IUnknown, PCWSTR};
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, EDataFlow, ERole};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::WinRT::RoGetActivationFactory;

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
/// IPolicyConfig: IUnknown (3) + 10 metodos antes de SetDefaultEndpoint.
const SLOT_SET_DEFAULT: usize = 13;
/// IPolicyConfig::SetEndpointVisibility (justo despues de SetDefaultEndpoint).
const SLOT_SET_VISIBILITY: usize = 14;

/// IAudioPolicyConfigFactory cambio de IID en Windows 10 21H2.
const IID_POLICY_FACTORY_21H2: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
const IID_POLICY_FACTORY_OLD: GUID = GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258);
/// IInspectable (6) + 19 metodos antes de SetPersistedDefaultAudioEndpoint.
const SLOT_SET_APP_DEFAULT: usize = 25;

const RENDER_IFACE: &str = "{e6327cad-dcec-4949-ae8a-991e976a79d2}";
const CAPTURE_IFACE: &str = "{2eef81be-33fa-4800-9670-1cd474972c3f}";

/// Pide la interfaz `iid` a `unk` y devuelve el puntero crudo (con su referencia).
unsafe fn query(unk: &IUnknown, iid: &GUID) -> Option<IUnknown> {
    let mut ptr: *mut c_void = std::ptr::null_mut();
    if unk.query(iid, &mut ptr).is_ok() && !ptr.is_null() {
        // IUnknown::from_raw toma la referencia: se libera al soltarlo.
        Some(IUnknown::from_raw(ptr))
    } else {
        None
    }
}

unsafe fn slot(obj: &IUnknown, index: usize) -> *const c_void {
    let vtbl = *(obj.as_raw() as *const *const *const c_void);
    *vtbl.add(index)
}

/// Hace de `id` el dispositivo predeterminado de Windows (los tres roles).
/// Se puede llamar desde cualquier hilo (inicializa COM si hace falta).
pub fn set_default_device(id: &str) -> Result<(), String> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let r = set_default_inner(id);
        if init {
            CoUninitialize();
        }
        r
    }
}

fn set_default_inner(id: &str) -> Result<(), String> {
    type SetDefault = unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT;
    unsafe {
        let unk: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
            .map_err(|e| format!("PolicyConfig no disponible: {}", e.message()))?;
        let pc = query(&unk, &IID_POLICY_CONFIG).ok_or("Windows no expone IPolicyConfig")?;
        let f: SetDefault = std::mem::transmute(slot(&pc, SLOT_SET_DEFAULT));
        let wid = HSTRING::from(id);
        for role in [eConsole, eMultimedia, eCommunications] {
            f(pc.as_raw(), PCWSTR(wid.as_ptr()), role)
                .ok()
                .map_err(|e| format!("no se pudo cambiar el dispositivo: {}", e.message()))?;
        }
    }
    Ok(())
}

/// Muestra u oculta un dispositivo en Windows (igual que "Deshabilitar" en el
/// panel de Sonido). Oculto, ningun programa lo ve ni lo puede usar.
pub fn set_device_visible(id: &str, visible: bool) -> Result<(), String> {
    type SetVisibility = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let r = (|| {
            let unk: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
                .map_err(|e| format!("PolicyConfig no disponible: {}", e.message()))?;
            let pc = query(&unk, &IID_POLICY_CONFIG).ok_or("Windows no expone IPolicyConfig")?;
            let f: SetVisibility = std::mem::transmute(slot(&pc, SLOT_SET_VISIBILITY));
            let wid = HSTRING::from(id);
            f(pc.as_raw(), PCWSTR(wid.as_ptr()), visible as i32)
                .ok()
                .map_err(|e| format!("no se pudo ocultar el dispositivo: {}", e.message()))
        })();
        if init {
            CoUninitialize();
        }
        r
    }
}

fn policy_factory() -> Option<IUnknown> {
    unsafe {
        let class = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        let unk: IUnknown = RoGetActivationFactory(&class).ok()?;
        query(&unk, &IID_POLICY_FACTORY_21H2).or_else(|| query(&unk, &IID_POLICY_FACTORY_OLD))
    }
}

/// Formato que espera AudioPolicyConfig: la ruta de interfaz del endpoint.
fn endpoint_path(id: &str, flow: EDataFlow) -> String {
    let iface = if flow == windows::Win32::Media::Audio::eRender {
        RENDER_IFACE
    } else {
        CAPTURE_IFACE
    };
    format!(r"\\?\SWD#MMDEVAPI#{id}#{iface}")
}

/// Router de programas: manda la salida de un proceso a un dispositivo.
/// La fabrica COM se crea una vez y se reutiliza.
pub struct AppRouter {
    factory: Option<IUnknown>,
    tried: bool,
}

impl Default for AppRouter {
    fn default() -> Self {
        Self {
            factory: None,
            tried: false,
        }
    }
}

/// Por que no se pudo mover un programa.
#[derive(Debug)]
pub enum RouteError {
    /// Windows no deja elegir la salida de ese programa (procesos del sistema,
    /// apps de la Tienda o con permisos de administrador): E_INVALIDARG.
    NotAllowed,
    Failed(String),
}

impl AppRouter {
    /// `id` vacio = devolver el programa al predeterminado de Windows.
    pub fn route(&mut self, pid: u32, id: &str) -> Result<(), RouteError> {
        type SetApp = unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut c_void) -> HRESULT;
        if !self.tried {
            self.tried = true;
            self.factory = policy_factory();
        }
        let fac = self.factory.as_ref().ok_or_else(|| {
            RouteError::Failed("esta version de Windows no permite elegir el dispositivo por programa".into())
        })?;
        let flow = windows::Win32::Media::Audio::eRender;
        let path = if id.is_empty() {
            HSTRING::new()
        } else {
            HSTRING::from(endpoint_path(id, flow))
        };
        unsafe {
            let f: SetApp = std::mem::transmute(slot(fac, SLOT_SET_APP_DEFAULT));
            // HSTRING es un puntero (nulo si esta vacio): se pasa tal cual.
            let raw = *(&path as *const HSTRING as *const *mut c_void);
            for role in [eConsole, eMultimedia] {
                f(fac.as_raw(), pid, flow, role, raw).ok().map_err(|e| {
                    if e.code() == windows::Win32::Foundation::E_INVALIDARG {
                        RouteError::NotAllowed
                    } else {
                        RouteError::Failed(e.message().to_string())
                    }
                })?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruta_de_endpoint() {
        let p = endpoint_path("{0.0.0.00000000}.{abc}", windows::Win32::Media::Audio::eRender);
        assert_eq!(
            p,
            r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{abc}#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
        );
    }
}
