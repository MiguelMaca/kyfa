//! Pantallas en Linux (X11 / XWayland) via `xrandr`, y miniaturas con ffmpeg.

use crate::model::MonitorInfo;
use std::process::{Command, Stdio};

/// Pantallas conectadas. Sin `xrandr`, una sola pantalla "completa".
pub fn list() -> Vec<MonitorInfo> {
    let text = Command::new("xrandr")
        .arg("--listmonitors")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let v = parse_listmonitors(&text);
    if v.is_empty() {
        return vec![MonitorInfo {
            device: "Pantalla".into(),
            primary: true,
            ..Default::default()
        }];
    }
    v
}

/// Lee lineas como ` 0: +*DP-1 2560/597x1440/336+0+0  DP-1`.
pub fn parse_listmonitors(text: &str) -> Vec<MonitorInfo> {
    let mut v = Vec::new();
    for (i, line) in text.lines().skip(1).enumerate() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let flags = parts[1];
        let primary = flags.contains('*');
        let name = flags.trim_start_matches(['+', '*']).to_string();
        // geometria: W/mmW x H/mmH + X + Y
        let geo = parts[2];
        let mut it = geo.split('+');
        let size = it.next().unwrap_or("");
        let x = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let y = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let (w, h) = size.split_once('x').unwrap_or(("0", "0"));
        let num = |s: &str| s.split('/').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        v.push(MonitorInfo {
            device: name,
            adapter: 0,
            output: i as u32,
            gpu: String::new(),
            x,
            y,
            width: num(w),
            height: num(h),
            primary,
        });
    }
    v
}

/// Pantalla de X11 a grabar (`$DISPLAY`, normalmente ":0").
pub fn x_display() -> String {
    std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| ":0".into())
}

/// Argumentos de entrada de x11grab para una pantalla.
pub fn grab_input(m: &MonitorInfo, fps: u32) -> Vec<String> {
    let mut a: Vec<String> = vec!["-f".into(), "x11grab".into(), "-framerate".into(), fps.to_string(), "-draw_mouse".into(), "1".into()];
    if m.width > 0 && m.height > 0 {
        a.push("-video_size".into());
        a.push(format!("{}x{}", m.width, m.height));
    }
    a.push("-i".into());
    a.push(format!("{}+{},{}", x_display(), m.x, m.y));
    a
}

/// Miniatura RGBA de la pantalla (ancho maximo `max_w`).
pub fn thumbnail(m: &MonitorInfo, max_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    if m.width == 0 || m.height == 0 {
        return None;
    }
    let ffmpeg = crate::media::ffmpeg_path("").ok()?;
    let w = max_w.min(m.width).max(2) & !1;
    let h = ((w as u64 * m.height as u64 / m.width as u64) as u32).max(2) & !1;
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error"])
        .args(grab_input(m, 1))
        .args(["-frames:v", "1", "-vf"])
        .arg(format!("scale={w}:{h}"))
        .args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == (w * h * 4) as usize).then_some((w, h, out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_xrandr() {
        let t = "Monitors: 2\n 0: +*DP-1 2560/597x1440/336+0+0  DP-1\n 1: +HDMI-1 1920/530x1080/300+2560+0  HDMI-1\n";
        let v = parse_listmonitors(t);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].device.as_str(), v[0].width, v[0].height, v[0].primary), ("DP-1", 2560, 1440, true));
        assert_eq!((v[1].x, v[1].y, v[1].primary), (2560, 0, false));
        assert_eq!(v[1].label(), "Pantalla HDMI-1");
        let g = grab_input(&v[1], 60);
        assert!(g.contains(&"1920x1080".to_string()));
        assert!(g.last().unwrap().ends_with("+2560,0"));
    }
}
