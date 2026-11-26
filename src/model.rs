//! Tipos compartidos entre el hilo de audio y la interfaz.

#[derive(Clone, Default)]
pub struct SessionInfo {
    pub pid: u32,
    pub exe: String,
    pub category: usize,
    pub peak: f32,
    pub active: bool,
    /// Nombre del dispositivo de salida por el que suena.
    pub device: String,
    /// Mezclador/enrutador de audio (Sonar, Voicemeeter...): no se le cambia el
    /// volumen y no se graba por programa (duplicaria todo).
    pub router: bool,
}

/// Dispositivo de audio (salida o entrada) activo.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub peak: f32,
    pub is_default: bool,
    /// Dispositivo virtual de un enrutador (SteelSeries Sonar, Voicemeeter, VB-Cable...).
    pub is_virtual: bool,
}

/// Clave estable de un programa para reglas: nombre del .exe en minusculas y sin extension.
pub fn app_key(exe: &str) -> String {
    let l = exe.trim().to_lowercase();
    l.strip_suffix(".exe").unwrap_or(&l).to_string()
}

/// Procesos que reparten el audio de otros programas.
pub fn is_router(exe: &str) -> bool {
    const ROUTERS: [&str; 7] = [
        "steelseriessonar",
        "voicemeeter",
        "audiodg",
        "nahimic",
        "audiorelay",
        "sonar",
        "vbcable",
    ];
    let k = app_key(exe);
    // Onda misma (su motor reproduce la mezcla de todos) y su nombre anterior.
    k == "kyfa" || k == "onda" || k == "audiodeck" || ROUTERS.iter().any(|r| k.contains(r))
}

/// Salidas que graba el modo "Automatico".
///
/// Con SteelSeries Sonar cada programa suena por un canal virtual distinto
/// (Gaming, Chat, Media, Aux) y el predeterminado es solo uno de ellos: se
/// graban todos los canales (sin "Microphone", que es el retorno del micro).
/// Sin Sonar, el dispositivo predeterminado.
pub fn auto_outputs(outputs: &[DeviceInfo]) -> Vec<String> {
    let sonar: Vec<String> = outputs
        .iter()
        .filter(|d| {
            let n = d.name.to_lowercase();
            n.contains("sonar") && !n.contains("microphone") && !n.contains("micrófono")
        })
        .map(|d| d.id.clone())
        .collect();
    if !sonar.is_empty() {
        return sonar;
    }
    vec![outputs
        .iter()
        .find(|d| d.is_default)
        .map(|d| d.id.clone())
        .unwrap_or_default()]
}

/// Nombre de dispositivo que suena a cable/mezclador virtual.
pub fn is_virtual_device(name: &str) -> bool {
    let n = name.to_lowercase();
    ["sonar", "voicemeeter", "vb-audio", "cable", "virtual", "nahimic", "wave link"]
        .iter()
        .any(|k| n.contains(k))
}

/// Canal de voz (retorno de microfono) de un enrutador: no es audio de programas.
pub fn is_mic_like(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("microphone") || n.contains("micrófono") || n.contains("microfono") || n.contains(" mic")
}

/// Dispositivo fisico preferido: el pedido, el predeterminado o el primero
/// (nunca uno virtual: el motor no puede mandar su mezcla a un canal propio).
pub fn physical(devs: &[DeviceInfo], wanted: &str) -> Option<DeviceInfo> {
    let ok = |d: &&DeviceInfo| !d.is_virtual;
    devs.iter()
        .filter(ok)
        .find(|d| !wanted.is_empty() && d.id == wanted)
        .or_else(|| devs.iter().filter(ok).find(|d| d.is_default))
        .or_else(|| devs.iter().find(ok))
        .cloned()
}

pub fn physical_output(devs: &[DeviceInfo], wanted: &str) -> String {
    physical(devs, wanted).map(|d| d.id).unwrap_or_default()
}

/// Canales que el motor escucha en automatico: todos los virtuales de salida
/// menos los de microfono (retorno de voz) y el que recibe el micro de Onda.
pub fn auto_buses(outputs: &[DeviceInfo], mic_out: &str) -> Vec<String> {
    outputs
        .iter()
        .filter(|d| d.is_virtual && d.id != mic_out && !is_mic_like(&d.name))
        .map(|d| d.id.clone())
        .collect()
}

/// La otra punta de un cable virtual: el dispositivo de ENTRADA donde aparece lo
/// que se reproduce en `render_id` ("CABLE Input" -> "CABLE Output",
/// "Sonar - Microphone" -> "Sonar - Microphone").
pub fn capture_pair(outputs: &[DeviceInfo], inputs: &[DeviceInfo], render_id: &str) -> Option<DeviceInfo> {
    let render = outputs.iter().find(|d| d.id == render_id)?;
    let base = |n: &str| -> String {
        let b = n.split(" (").next().unwrap_or(n).to_lowercase();
        b.replace(" input", " output")
    };
    let want = base(&render.name);
    inputs.iter().find(|d| d.is_virtual && base(&d.name) == want).cloned()
}

/// Driver del VB-CABLE normal (no A+B ni C+D: esos se llaman "VB-Audio Cable A"...).
const CABLE_DRIVER: &str = "vb-audio virtual cable";

/// Las dos puntas del VB-CABLE (salida, entrada), con o sin renombrar a «Onda».
pub fn find_cable(outputs: &[DeviceInfo], inputs: &[DeviceInfo]) -> Option<(DeviceInfo, Option<DeviceInfo>)> {
    // El paquete 46 agrega "CABLE In 16ch": no es la punta del cable normal.
    let is = |d: &&DeviceInfo| {
        let n = d.name.to_lowercase();
        n.contains(CABLE_DRIVER) && !n.replace(' ', "").contains("16ch")
    };
    let render = outputs.iter().find(is)?.clone();
    Some((render, inputs.iter().find(is).cloned()))
}

/// Salidas extra del VB-CABLE que Onda no usa ("CABLE In 16ch"): se ocultan
/// para que en Windows solo se vea «Onda».
pub fn cable_extras(outputs: &[DeviceInfo]) -> Vec<String> {
    outputs
        .iter()
        .filter(|d| {
            let n = d.name.to_lowercase();
            n.contains(CABLE_DRIVER) && n.replace(' ', "").contains("16ch")
        })
        .map(|d| d.id.clone())
        .collect()
}

/// El dispositivo «Kyfa» (o «Onda», su nombre anterior) (la salida del VB-CABLE ya renombrada).
pub fn onda_output(outputs: &[DeviceInfo]) -> Option<&DeviceInfo> {
    outputs.iter().find(|d| {
        let n = d.name.to_lowercase();
        let base = n.split(" (").next();
        n.contains(CABLE_DRIVER) && (base == Some("kyfa") || base == Some("onda"))
    })
}

/// La punta de entrada de «Onda» (lo que Onda escucha; no es un microfono).
pub fn is_onda_return(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains(CABLE_DRIVER) && (n.starts_with("kyfa - retorno") || n.starts_with("onda - retorno"))
}

/// Tipo de dispositivo, para dibujar su icono.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DevKind {
    Headphones,
    Speakers,
    Display,
    Virtual,
    Mic,
}

pub fn device_kind(name: &str, is_input: bool) -> DevKind {
    let n = name.to_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if is_virtual_device(name) {
        DevKind::Virtual
    } else if is_input {
        DevKind::Mic
    } else if has(&["headphone", "headset", "auricular", "audífono", "audifono", "buds", "airpods", "earphone", "hands-free", "manos libres"]) {
        DevKind::Headphones
    } else if has(&["hdmi", "displayport", "display audio", "nvidia high definition", "monitor", " tv", "televis"]) {
        DevKind::Display
    } else {
        DevKind::Speakers
    }
}

/// Progreso de "Crear dispositivo Onda" (lo ve la interfaz).
#[derive(Clone, Default, PartialEq, Debug)]
pub enum SetupState {
    #[default]
    Idle,
    Working(String),
    Done(String),
    Failed(String),
}

/// Estado del motor de audio (lo llena su hilo, lo lee la interfaz).
#[derive(Clone, Default)]
pub struct EngineStatus {
    pub running: bool,
    /// La salida fisica esta en modo exclusivo (no se oye doble al transmitir).
    pub exclusive: bool,
    pub output_id: String,
    pub output_name: String,
    pub out_peak: f32,
    pub mic_running: bool,
    pub mic_peak: f32,
    /// (id, nombre, pico) de cada canal escuchado.
    pub buses: Vec<(String, String, f32)>,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub sessions: Vec<SessionInfo>,
    /// Pico por categoria (len = categorias + 1, el ultimo es "Otros").
    pub cat_peaks: Vec<f32>,
    pub outputs: Vec<DeviceInfo>,
    pub inputs: Vec<DeviceInfo>,
    pub mic_peak: f32,
    pub mic_ok: bool,
    pub mic_name: String,
    pub out_name: String,
    pub error: Option<String>,
    /// Fallo al mandar un programa a otro dispositivo.
    pub route_error: Option<String>,
}

/// Una pantalla tal como la numera ddagrab (adaptador + salida).
#[derive(Clone, Default, Debug, PartialEq)]
pub struct MonitorInfo {
    /// Nombre del dispositivo de Windows, p. ej. `\\.\DISPLAY1`.
    pub device: String,
    pub adapter: u32,
    pub output: u32,
    pub gpu: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

impl MonitorInfo {
    /// "Pantalla 1" a partir de `\\.\DISPLAY1`.
    pub fn label(&self) -> String {
        let n = self
            .device
            .trim_start_matches(r"\\.\DISPLAY")
            .parse::<u32>()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| self.device.clone());
        format!("Pantalla {n}")
    }

    pub fn resolution(&self) -> String {
        format!("{}×{}", self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombre_amigable_de_pantalla() {
        let m = MonitorInfo {
            device: r"\\.\DISPLAY2".into(),
            width: 2560,
            height: 1440,
            ..Default::default()
        };
        assert_eq!(m.label(), "Pantalla 2");
        assert_eq!(m.resolution(), "2560×1440");
    }

    fn dev(id: &str, name: &str, def: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
            is_default: def,
            ..Default::default()
        }
    }

    #[test]
    fn automatico_con_sonar_graba_todos_sus_canales() {
        let outs = [
            dev("a", "SteelSeries Sonar - Gaming (SteelSeries Sonar Virtual Audio Device)", true),
            dev("b", "SteelSeries Sonar - Chat (SteelSeries Sonar Virtual Audio Device)", false),
            dev("c", "SteelSeries Sonar - Microphone (SteelSeries Sonar Virtual Audio Device)", false),
            dev("d", "Headphones (H848 USB Gaming Headset)", false),
        ];
        assert_eq!(auto_outputs(&outs), vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn automatico_sin_sonar_usa_el_predeterminado() {
        let outs = [dev("x", "Speakers", false), dev("y", "Headphones", true)];
        assert_eq!(auto_outputs(&outs), vec!["y".to_string()]);
        assert_eq!(auto_outputs(&[]), vec![String::new()]);
    }

    #[test]
    fn pares_de_cable_virtual() {
        let mut v = dev("ci", "CABLE Input (VB-Audio Virtual Cable)", false);
        v.is_virtual = true;
        let mut co = dev("co", "CABLE Output (VB-Audio Virtual Cable)", false);
        co.is_virtual = true;
        let mut sm = dev("sm", "SteelSeries Sonar - Microphone (SteelSeries Sonar Virtual Audio Device)", false);
        sm.is_virtual = true;
        let outs = [v, sm.clone()];
        let mut smi = sm.clone();
        smi.id = "smi".into();
        let ins = [co, smi, dev("m", "Microphone Array", true)];
        assert_eq!(capture_pair(&outs, &ins, "ci").unwrap().id, "co");
        assert_eq!(capture_pair(&outs, &ins, "sm").unwrap().id, "smi");
        assert!(capture_pair(&outs, &ins, "nada").is_none());
        // El canal de micro no es un canal de programas.
        assert_eq!(auto_buses(&outs, ""), vec!["ci".to_string()]);
        assert!(auto_buses(&outs, "ci").is_empty());
    }

    #[test]
    fn cable_y_dispositivo_onda() {
        let mut ci = dev("ci", "CABLE Input (VB-Audio Virtual Cable)", false);
        ci.is_virtual = true;
        let co = dev("co", "CABLE Output (VB-Audio Virtual Cable)", false);
        let a = dev("a", "CABLE-A Input (VB-Audio Cable A)", false);
        let ch16 = dev("16", "CABLE In 16ch (VB-Audio Virtual Cable)", false);
        let outs = [dev("s", "Speakers", true), a, ch16, ci];
        let (r, c) = find_cable(&outs, &[co]).unwrap();
        assert_eq!((r.id.as_str(), c.unwrap().id.as_str()), ("ci", "co"));
        assert!(onda_output(&outs).is_none());
        let renamed = [dev("o", "Onda (VB-Audio Virtual Cable)", false)];
        assert_eq!(onda_output(&renamed).unwrap().id, "o");
        assert!(find_cable(&outs[..3], &[]).is_none());
        assert_eq!(cable_extras(&outs), vec!["16".to_string()]);
    }

    #[test]
    fn tipos_de_dispositivo() {
        assert_eq!(device_kind("Headphones (H848 USB Gaming Headset)", false), DevKind::Headphones);
        assert_eq!(device_kind("Speakers (Realtek(R) Audio)", false), DevKind::Speakers);
        assert_eq!(device_kind("LG ULTRAGEAR (NVIDIA High Definition Audio)", false), DevKind::Display);
        assert_eq!(device_kind("CABLE Input (VB-Audio Virtual Cable)", false), DevKind::Virtual);
        assert_eq!(device_kind("Microphone Array (Intel)", true), DevKind::Mic);
        assert!(is_mic_like("SteelSeries Sonar - Microphone (SteelSeries Sonar Virtual Audio Device)"));
        assert!(!is_mic_like("SteelSeries Sonar - Gaming"));
    }

    #[test]
    fn enrutadores_y_claves() {
        assert!(is_router("onda.exe"));
        assert!(!is_router("hondadriver.exe"));
        assert_eq!(app_key("Discord.EXE"), "discord");
        assert!(is_router("SteelSeriesSonar.exe"));
        assert!(!is_router("Discord.exe"));
        assert!(is_virtual_device("SteelSeries Sonar - Gaming"));
        assert!(!is_virtual_device("Headphones (H848 USB Gaming Headset)"));
    }
}
