//! Configuracion persistente (TOML) en %APPDATA%\Onda\config.toml
//! (si no existe y hay una de AudioDeck, el nombre anterior, se copia la vieja).
//!
//! Todas las estructuras usan `#[serde(default)]`: si se agregan campos nuevos,
//! una configuracion vieja se sigue cargando (antes se perdia toda la config).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Frecuencias fijas del ecualizador de 5 bandas.
pub const EQ_FREQS: [f32; 5] = [80.0, 250.0, 1000.0, 4000.0, 10000.0];

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Category {
    pub name: String,
    /// Fragmentos del nombre del .exe (sin distinguir mayusculas). Ej: "discord".
    pub patterns: Vec<String>,
    pub volume: f32,
    pub muted: bool,
    /// Incluir el audio de esta categoria en los clips (modo "por categorias").
    pub clip_audio: bool,
    pub clip_gain: f32,
    /// Dispositivo de salida al que se mandan los programas de esta categoria.
    /// Vacio = el que use Windows (o el canal principal del motor).
    pub device: String,
}

impl Default for Category {
    fn default() -> Self {
        Self::new("Categoria", &[], true)
    }
}

impl Category {
    fn new(name: &str, patterns: &[&str], clip_audio: bool) -> Self {
        Self {
            name: name.to_string(),
            patterns: patterns.iter().map(|s| s.to_string()).collect(),
            volume: 1.0,
            muted: false,
            clip_audio,
            clip_gain: 1.0,
            device: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct MicCfg {
    /// Id del dispositivo de entrada. Vacio = el predeterminado de Windows.
    pub device: String,
    pub volume: f32,
    pub muted: bool,
    pub clip_audio: bool,
    pub clip_gain: f32,
}

impl Default for MicCfg {
    fn default() -> Self {
        Self {
            device: String::new(),
            volume: 1.0,
            muted: false,
            clip_audio: true,
            clip_gain: 1.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct EqCfg {
    pub enabled: bool,
    pub gains: [f32; 5],
    /// Texto para el comando "Device:" de Equalizer APO. Vacio = nombre del
    /// dispositivo predeterminado detectado automaticamente.
    pub apo_device: String,
}

impl Default for EqCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            gains: [0.0; 5],
            apo_device: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct HotkeyCfg {
    pub save_clip: String,
    pub toggle_buffer: String,
    pub toggle_mic: String,
}

impl Default for HotkeyCfg {
    fn default() -> Self {
        Self {
            save_clip: "Ctrl+Shift+F10".into(),
            toggle_buffer: "Ctrl+Shift+F9".into(),
            toggle_mic: "Ctrl+Shift+F11".into(),
        }
    }
}

/// De donde sale el audio de los clips.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClipAudioSource {
    /// Todo lo que suena en los dispositivos de salida elegidos (`ClipCfg::devices`).
    #[default]
    System,
    /// Solo ciertos programas (process loopback): por categoria y reglas por programa.
    Categories,
}

/// Regla de un programa para el audio de los clips (modo por programas).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppRule {
    /// Lo decide su categoria.
    Auto,
    Always,
    Never,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct ClipCfg {
    pub seconds: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    /// "auto" | "nvenc" | "amf" | "qsv" | "x264"
    pub encoder: String,
    /// Nombre de la pantalla (\\.\DISPLAY1). Vacio = pantalla principal.
    pub monitor_device: String,
    /// Indice heredado de versiones anteriores (solo como respaldo).
    pub monitor: u32,
    pub output_dir: String,
    pub buffer_dir: String,
    /// Vacio = buscar ffmpeg.exe junto al programa o en el PATH.
    pub ffmpeg_path: String,
    pub auto_start: bool,
    pub audio_source: ClipAudioSource,
    /// Ganancia del audio del sistema en modo `System`.
    pub system_gain: f32,
    /// Ids de los dispositivos de salida a grabar en modo `System`.
    /// Vacio = el dispositivo predeterminado (y lo sigue si cambia).
    pub devices: Vec<String>,
    /// Programas (clave de `model::app_key`) que siempre / nunca entran al clip.
    pub include_apps: Vec<String>,
    pub exclude_apps: Vec<String>,
}

impl Default for ClipCfg {
    fn default() -> Self {
        let videos = home_dir()
            .map(|p| p.join("Videos").join("Kyfa"))
            .unwrap_or_else(|| PathBuf::from("clips"));
        Self {
            seconds: 30,
            fps: 60,
            bitrate_mbps: 12,
            encoder: "auto".into(),
            monitor_device: String::new(),
            monitor: 0,
            output_dir: videos.to_string_lossy().into_owned(),
            buffer_dir: base_dir().join("buffer").to_string_lossy().into_owned(),
            ffmpeg_path: String::new(),
            auto_start: false,
            audio_source: ClipAudioSource::System,
            system_gain: 1.0,
            devices: Vec::new(),
            include_apps: Vec::new(),
            exclude_apps: Vec::new(),
        }
    }
}

impl ClipCfg {
    pub fn app_rule(&self, key: &str) -> AppRule {
        if self.include_apps.iter().any(|a| a == key) {
            AppRule::Always
        } else if self.exclude_apps.iter().any(|a| a == key) {
            AppRule::Never
        } else {
            AppRule::Auto
        }
    }

    pub fn set_app_rule(&mut self, key: &str, rule: AppRule) {
        self.include_apps.retain(|a| a != key);
        self.exclude_apps.retain(|a| a != key);
        match rule {
            AppRule::Always => self.include_apps.push(key.to_string()),
            AppRule::Never => self.exclude_apps.push(key.to_string()),
            AppRule::Auto => {}
        }
    }

    /// Ajustes que exigen reiniciar ffmpeg para aplicarse.
    pub fn video_key(&self) -> (u32, u32, u32, &str, &str, &str, &str) {
        (
            self.seconds,
            self.fps,
            self.bitrate_mbps,
            &self.encoder,
            &self.monitor_device,
            &self.buffer_dir,
            &self.ffmpeg_path,
        )
    }
}

/// Motor de audio: Onda escucha dispositivos virtuales (canales), los mezcla con
/// su volumen y EQ, y manda el resultado a los audifonos o bocinas elegidos.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct EngineCfg {
    pub enabled: bool,
    /// Dispositivo fisico de salida. Vacio = el predeterminado (si es fisico).
    pub output: String,
    /// Canales virtuales que se escuchan. Vacio = todos los virtuales detectados.
    pub buses: Vec<String>,
    /// Dispositivo virtual al que se envia el microfono procesado. Vacio = apagado.
    pub mic_out: String,
    pub master: f32,
    pub muted: bool,
    /// Salida fisica en modo exclusivo: Discord/OBS no graban la mezcla de Onda
    /// ademas de los programas (evita el audio doble al transmitir).
    pub exclusive: bool,
}

impl Default for EngineCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            output: String::new(),
            buses: Vec::new(),
            mic_out: String::new(),
            master: 1.0,
            muted: false,
            exclusive: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Config {
    pub categories: Vec<Category>,
    pub others: Category,
    pub mic: MicCfg,
    pub mic_eq: EqCfg,
    pub output_eq: EqCfg,
    pub hotkeys: HotkeyCfg,
    pub clip: ClipCfg,
    pub engine: EngineCfg,
}

pub const APP_NAME: &str = "Kyfa";
/// Carpeta de datos en %APPDATA%. Sigue siendo la de Onda (el nombre anterior)
/// para no perder la configuracion, el buffer ni el enlace de Equalizer APO.
const DATA_DIR: &str = "Onda";

fn appdata() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(windows)]
pub fn base_dir() -> PathBuf {
    appdata()
        .map(|p| p.join(DATA_DIR))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Linux y otros: `$XDG_CONFIG_HOME/kyfa` (normalmente `~/.config/kyfa`).
#[cfg(not(windows))]
pub fn base_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".config")))
        .map(|p| p.join("kyfa"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Carpeta personal del usuario (`%USERPROFILE%` en Windows, `$HOME` en Linux).
pub fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Carpeta de la version anterior (AudioDeck), para migrar la configuracion.
fn legacy_dir() -> Option<PathBuf> {
    appdata().map(|p| p.join("AudioDeck"))
}

pub fn config_path() -> PathBuf {
    base_dir().join("config.toml")
}

pub fn eq_file_path() -> PathBuf {
    base_dir().join("onda_eq.txt")
}

/// Nombre del archivo de EQ que escribia la version anterior (para limpiarlo).
pub const LEGACY_EQ_FILE: &str = "audiodeck_eq.txt";

impl Default for Config {
    fn default() -> Self {
        Self {
            categories: vec![
                Category::new("Discord", &["discord"], true),
                Category::new(
                    "Juegos",
                    &[
                        "steam",
                        "valorant",
                        "cs2",
                        "csgo",
                        "fortnite",
                        "minecraft",
                        "javaw",
                        "gta5",
                        "leagueclient",
                        "league of legends",
                        "overwatch",
                        "eldenring",
                        "rocketleague",
                        "apex",
                        "godot",
                        "roblox",
                        "eurotruck",
                    ],
                    true,
                ),
                Category::new(
                    "Musica",
                    &[
                        "spotify",
                        "vlc",
                        "musicbee",
                        "foobar2000",
                        "itunes",
                        "amazonmusic",
                        "tidal",
                    ],
                    false,
                ),
            ],
            others: Category::new("Otros", &[], true),
            mic: MicCfg::default(),
            mic_eq: EqCfg::default(),
            output_eq: EqCfg::default(),
            hotkeys: HotkeyCfg::default(),
            clip: ClipCfg::default(),
            engine: EngineCfg::default(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let path = config_path();
        let text = std::fs::read_to_string(&path).ok().or_else(|| {
            legacy_dir().and_then(|d| std::fs::read_to_string(d.join("config.toml")).ok())
        });
        let mut c: Config = text
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        if !path.exists() {
            // Primera vez como Onda: el buffer temporal se mueve a la carpeta nueva
            // (la de clips se respeta: ahi estan los videos del usuario).
            if let Some(old) = legacy_dir() {
                if std::path::Path::new(&c.clip.buffer_dir).starts_with(&old) {
                    c.clip.buffer_dir = base_dir().join("buffer").to_string_lossy().into_owned();
                }
            }
        }
        // Los codificadores de versiones viejas siguen siendo validos; "auto" es nuevo.
        if !["auto", "nvenc", "amf", "qsv", "x264"].contains(&c.clip.encoder.as_str()) {
            c.clip.encoder = "auto".into();
        }
        // El motor virtual (VB-CABLE + WASAPI) solo existe en Windows.
        if !cfg!(windows) {
            c.engine.enabled = false;
        }
        c
    }

    pub fn save(&self) {
        let path = config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = toml::to_string_pretty(self) {
            // Escritura atomica: un cierre a mitad de guardado no corrompe la config.
            // Nombre por hilo: la interfaz y otro hilo pueden guardar a la vez.
            let id = format!("{:?}", std::thread::current().id());
            let id: String = id.chars().filter(char::is_ascii_digit).collect();
            let tmp = path.with_extension(format!("toml.{id}.tmp"));
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// Indice de categoria para un .exe. `categories.len()` significa "Otros".
    /// Primero gana el nombre exacto (lo que agrega "Mover a..."), luego el fragmento.
    pub fn classify(&self, exe: &str) -> usize {
        let exe = exe.to_lowercase();
        let exe = exe.trim_end_matches(".exe");
        let norm = |p: &String| p.trim().to_lowercase().trim_end_matches(".exe").to_string();
        if let Some(i) = self
            .categories
            .iter()
            .position(|c| c.patterns.iter().any(|p| norm(p) == exe))
        {
            return i;
        }
        for (i, c) in self.categories.iter().enumerate() {
            if c.patterns.iter().any(|p| {
                let p = p.trim().to_lowercase();
                !p.is_empty() && exe.contains(p.trim_end_matches(".exe"))
            }) {
                return i;
            }
        }
        self.categories.len()
    }

    /// Si un programa entra al clip en el modo "por programas" (regla propia o
    /// la de su categoria; los enrutadores solo si se piden explicitamente).
    pub fn clip_includes(&self, key: &str, category: usize, router: bool) -> bool {
        match self.clip.app_rule(key) {
            AppRule::Always => true,
            AppRule::Never => false,
            AppRule::Auto => !router && self.cat(category).clip_audio,
        }
    }

    /// Mueve un programa (clave sin .exe) a la categoria `to` (`categories.len()` = Otros).
    pub fn move_app(&mut self, key: &str, to: usize) {
        for c in &mut self.categories {
            c.patterns
                .retain(|p| p.trim().to_lowercase().trim_end_matches(".exe") != key);
        }
        if let Some(c) = self.categories.get_mut(to) {
            c.patterns.push(key.to_string());
        }
    }

    /// Categoria por indice (el ultimo indice es `others`).
    pub fn cat(&self, i: usize) -> &Category {
        self.categories.get(i).unwrap_or(&self.others)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_vieja_sin_campos_nuevos_carga() {
        let old = r#"
            [clip]
            seconds = 60
            encoder = "qsv"
            monitor = 1
        "#;
        let c: Config = toml::from_str(old).unwrap();
        assert_eq!(c.clip.seconds, 60);
        assert_eq!(c.clip.encoder, "qsv");
        assert_eq!(c.clip.audio_source, ClipAudioSource::System);
        assert_eq!(c.categories.len(), 3);
    }

    #[test]
    fn mover_programa_gana_al_fragmento() {
        let mut c = Config::default();
        assert_eq!(c.classify("steamwebhelper.exe"), 1);
        c.move_app("steamwebhelper", 2);
        assert_eq!(c.classify("steamwebhelper.exe"), 2);
        c.move_app("steamwebhelper", 0);
        assert_eq!(c.classify("steamwebhelper.exe"), 0);
        assert!(!c.categories[2].patterns.contains(&"steamwebhelper".to_string()));
    }

    #[test]
    fn reglas_por_programa() {
        let mut c = ClipCfg::default();
        assert_eq!(c.app_rule("discord"), AppRule::Auto);
        c.set_app_rule("discord", AppRule::Never);
        assert_eq!(c.app_rule("discord"), AppRule::Never);
        c.set_app_rule("discord", AppRule::Always);
        assert_eq!(c.app_rule("discord"), AppRule::Always);
        assert!(c.exclude_apps.is_empty());
        c.set_app_rule("discord", AppRule::Auto);
        assert!(c.include_apps.is_empty());
    }

    #[test]
    fn clasifica_por_fragmento() {
        let c = Config::default();
        assert_eq!(c.classify("Discord.exe"), 0);
        assert_eq!(c.classify("VALORANT-Win64-Shipping.exe"), 1);
        assert_eq!(c.classify("notepad.exe"), 3);
    }
}
