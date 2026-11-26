//! Enumeracion de monitores (DXGI) y miniaturas de vista previa (GDI).
//!
//! ddagrab de ffmpeg identifica la pantalla por (adaptador, indice de salida del
//! adaptador). Aqui se obtienen exactamente esos indices con DXGI, junto con el
//! nombre del dispositivo (\\.\DISPLAY1), que es lo que se guarda en la
//! configuracion porque no cambia si se reordenan los adaptadores.

use crate::model::MonitorInfo;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HALFTONE, MONITORINFO, SRCCOPY,
};

const MONITORINFOF_PRIMARY: u32 = 1;

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

/// Lista de pantallas conectadas, en el orden en que ddagrab las numera.
pub fn list() -> Vec<MonitorInfo> {
    let mut out = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        let mut a = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            let gpu = adapter
                .GetDesc1()
                .map(|d| wide_to_string(&d.Description))
                .unwrap_or_default();
            let mut o = 0u32;
            while let Ok(output) = adapter.EnumOutputs(o) {
                if let Ok(d) = output.GetDesc() {
                    if d.AttachedToDesktop.as_bool() {
                        let r = d.DesktopCoordinates;
                        let mut mi = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        let primary = GetMonitorInfoW(d.Monitor, &mut mi).as_bool()
                            && mi.dwFlags & MONITORINFOF_PRIMARY != 0;
                        out.push(MonitorInfo {
                            device: wide_to_string(&d.DeviceName),
                            adapter: a,
                            output: o,
                            gpu: gpu.clone(),
                            x: r.left,
                            y: r.top,
                            width: (r.right - r.left).max(1) as u32,
                            height: (r.bottom - r.top).max(1) as u32,
                            primary,
                        });
                    }
                }
                o += 1;
            }
            a += 1;
        }
    }
    // Numeracion amigable: la principal primero, luego de izquierda a derecha.
    out.sort_by_key(|m| (!m.primary, m.x, m.y));
    out
}

/// Captura una miniatura RGBA de la pantalla (ancho maximo `max_w`).
pub fn thumbnail(m: &MonitorInfo, max_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    let w = max_w.min(m.width).max(16);
    let h = ((m.height as f32 * w as f32 / m.width as f32).round() as u32).max(9);
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w as i32, h as i32);
        let old = SelectObject(mem, bmp.into());
        SetStretchBltMode(mem, HALFTONE);
        let ok = StretchBlt(
            mem,
            0,
            0,
            w as i32,
            h as i32,
            Some(screen),
            m.x,
            m.y,
            m.width as i32,
            m.height as i32,
            SRCCOPY | CAPTUREBLT,
        )
        .as_bool();

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // de arriba hacia abajo
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let lines = if ok {
            GetDIBits(
                mem,
                bmp,
                0,
                h,
                Some(px.as_mut_ptr() as *mut _),
                &mut info,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if lines <= 0 {
            return None;
        }
        // BGRA -> RGBA opaco.
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        Some((w, h, px))
    }
}
