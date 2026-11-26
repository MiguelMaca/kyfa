//! Acceso a PulseAudio / PipeWire (pipewire-pulse) por medio de `pactl`.
//!
//! Se usa la salida de texto de `pactl list ...` con `LC_ALL=C` (estable entre
//! versiones; el formato JSON solo existe desde pactl 16). Asi Kyfa no depende
//! de librerias de C para compilar ni para ejecutarse: basta con `pactl`, que
//! viene en `pulseaudio-utils` (Debian/Ubuntu) o `libpulse` (Arch, Fedora).

use std::collections::HashMap;
use std::process::{Command, Stdio};

/// Un bloque de `pactl list`: "Sink #53", sus campos y sus propiedades.
#[derive(Default, Debug, Clone)]
pub struct Block {
    pub index: u32,
    pub fields: HashMap<String, String>,
    pub props: HashMap<String, String>,
}

impl Block {
    pub fn field(&self, k: &str) -> &str {
        self.fields.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn prop(&self, k: &str) -> &str {
        self.props.get(k).map(String::as_str).unwrap_or("")
    }
}

/// Ejecuta `pactl` con la salida en ingles (para poder leerla).
pub fn pactl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("pactl")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "no se encontro `pactl`. Instala pulseaudio-utils (Debian/Ubuntu) o libpulse (Arch/Fedora).".to_string()
            } else {
                format!("no se pudo ejecutar pactl: {e}")
            }
        })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().next().unwrap_or("pactl fallo").trim().to_string())
    }
}

/// Lee la salida de `pactl list <tipo>`.
pub fn parse_list(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cur: Option<Block> = None;
    let mut in_props = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let tabs = line.len() - line.trim_start_matches('\t').len();
        let body = line.trim();
        if tabs == 0 && !line.starts_with(' ') {
            if let Some(b) = cur.take() {
                blocks.push(b);
            }
            let index = body.rsplit('#').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0);
            cur = Some(Block { index, ..Default::default() });
            in_props = false;
            continue;
        }
        let Some(b) = cur.as_mut() else { continue };
        if tabs == 1 {
            in_props = body == "Properties:";
            if let Some((k, v)) = body.split_once(':') {
                b.fields.insert(k.trim().to_string(), v.trim().to_string());
            }
        } else if in_props {
            if let Some((k, v)) = body.split_once(" = ") {
                b.props.insert(k.trim().to_string(), v.trim().trim_matches('"').to_string());
            }
        }
    }
    if let Some(b) = cur {
        blocks.push(b);
    }
    blocks
}

pub fn list(kind: &str) -> Result<Vec<Block>, String> {
    pactl(&["list", kind]).map(|t| parse_list(&t))
}

/// (salida predeterminada, entrada predeterminada) segun `pactl info`.
pub fn defaults() -> (String, String) {
    let text = pactl(&["info"]).unwrap_or_default();
    parse_defaults(&text)
}

pub fn parse_defaults(text: &str) -> (String, String) {
    let mut sink = String::new();
    let mut source = String::new();
    for l in text.lines() {
        if let Some(v) = l.strip_prefix("Default Sink:") {
            sink = v.trim().to_string();
        } else if let Some(v) = l.strip_prefix("Default Source:") {
            source = v.trim().to_string();
        }
    }
    (sink, source)
}

/// Volumen promedio (0..1) de un campo "Volume: front-left: 65536 / 100% / 0.00 dB, ...".
pub fn parse_volume(v: &str) -> f32 {
    let pcts: Vec<f32> = v
        .split('/')
        .filter_map(|p| p.trim().strip_suffix('%'))
        .filter_map(|p| p.trim().parse::<f32>().ok())
        .collect();
    if pcts.is_empty() {
        1.0
    } else {
        pcts.iter().sum::<f32>() / pcts.len() as f32 / 100.0
    }
}

/// Volumen 0..1 como argumento de pactl.
pub fn pct(v: f32) -> String {
    format!("{}%", (v.clamp(0.0, 1.5) * 100.0).round() as u32)
}

/// Una fuente que en realidad es el "monitor" de una salida (lo que suena).
pub fn is_monitor(b: &Block) -> bool {
    let of = b.field("Monitor of Sink");
    b.prop("device.class") == "monitor" || (!of.is_empty() && of != "n/a")
}

/// Nombre legible de un dispositivo.
pub fn description(b: &Block) -> String {
    let d = b.field("Description");
    if d.is_empty() {
        b.field("Name").to_string()
    } else {
        d.to_string()
    }
}

/// Cambia la salida o la entrada predeterminada y mueve ahi lo que ya suena.
pub fn set_default_device(id: &str) -> Result<(), String> {
    let sinks = list("sinks")?;
    if sinks.iter().any(|s| s.field("Name") == id) {
        pactl(&["set-default-sink", id])?;
        // PulseAudio no mueve los programas que ya suenan (PipeWire si): se hace a mano.
        for si in list("sink-inputs").unwrap_or_default() {
            let _ = pactl(&["move-sink-input", &si.index.to_string(), id]);
        }
        return Ok(());
    }
    pactl(&["set-default-source", id])?;
    for so in list("source-outputs").unwrap_or_default() {
        // Las grabaciones de monitores (clips) se quedan donde estan.
        if so.prop("application.process.binary") == "ffmpeg" {
            continue;
        }
        let _ = pactl(&["move-source-output", &so.index.to_string(), id]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINKS: &str = "Sink #53\n\tState: RUNNING\n\tName: alsa_output.pci-0000_00_1f.3.analog-stereo\n\tDescription: Built-in Audio Analog Stereo\n\tMute: no\n\tVolume: front-left: 42597 /  65% / -11.23 dB,   front-right: 42597 /  65% / -11.23 dB\n\t        balance 0.00\n\tProperties:\n\t\talsa.card = \"0\"\n\t\tdevice.description = \"Built-in Audio\"\n\tPorts:\n\t\tanalog-output-speaker: Speakers (type: Speaker, priority: 10000)\n\nSink #60\n\tState: SUSPENDED\n\tName: bluez_output.AA_BB.1\n\tDescription: WH-1000XM4\n\tMute: yes\n\tVolume: mono: 65536 / 100% / 0.00 dB\n\tProperties:\n\t\tdevice.form_factor = \"headphone\"\n";

    #[test]
    fn lee_bloques_de_pactl() {
        let b = parse_list(SINKS);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].index, 53);
        assert_eq!(b[0].field("Name"), "alsa_output.pci-0000_00_1f.3.analog-stereo");
        assert_eq!(description(&b[0]), "Built-in Audio Analog Stereo");
        assert_eq!(b[0].prop("alsa.card"), "0");
        // "Ports" no se confunde con propiedades.
        assert_eq!(b[0].prop("analog-output-speaker: Speakers (type: Speaker, priority: 10000)"), "");
        assert!((parse_volume(b[0].field("Volume")) - 0.65).abs() < 1e-3);
        assert_eq!(b[1].field("Mute"), "yes");
        assert_eq!(b[1].prop("device.form_factor"), "headphone");
    }

    #[test]
    fn predeterminados_y_volumen() {
        let info = "Server Name: PulseAudio (on PipeWire 1.0.5)\nDefault Sink: alsa_output.x\nDefault Source: alsa_input.y\n";
        assert_eq!(parse_defaults(info), ("alsa_output.x".into(), "alsa_input.y".into()));
        assert_eq!(pct(0.5), "50%");
        assert_eq!(pct(2.0), "150%");
    }

    #[test]
    fn monitores() {
        let src = "Source #1\n\tName: alsa_output.x.monitor\n\tMonitor of Sink: alsa_output.x\n\tProperties:\n\t\tdevice.class = \"monitor\"\nSource #2\n\tName: alsa_input.y\n\tMonitor of Sink: n/a\n";
        let b = parse_list(src);
        assert!(is_monitor(&b[0]));
        assert!(!is_monitor(&b[1]));
    }
}
