//! Logica neutral del replay buffer: argumentos de ffmpeg y seleccion de segmentos.
//!
//! Diseno: ffmpeg graba la pantalla por GPU (ddagrab) y escribe segmentos de
//! 1 s en un anillo en DISCO (no en RAM). Cada segmento empieza exactamente en un
//! keyframe forzado, asi que al pulsar el atajo basta con unir los ultimos N
//! segmentos byte a byte (protocolo `concat:` de ffmpeg, timestamps continuos)
//! y remuxear a .mp4 con `-c copy`. Es casi instantaneo y el clip dura N s
//! (+ lo que lleve el segmento en curso, menos de 1 s).

use crate::config::ClipCfg;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const SEG_SECONDS: u32 = 1;

#[cfg_attr(not(windows), allow(dead_code))]
/// Fabricante de la GPU a la que esta conectada la pantalla capturada.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl Vendor {
    pub fn from_gpu_name(name: &str) -> Self {
        let n = name.to_lowercase();
        if n.contains("nvidia") || n.contains("geforce") || n.contains("rtx") {
            Vendor::Nvidia
        } else if n.contains("amd") || n.contains("radeon") {
            Vendor::Amd
        } else if n.contains("intel") {
            Vendor::Intel
        } else {
            Vendor::Other
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Pantalla que se va a grabar, tal como la numera ddagrab.
#[derive(Clone, Copy, Debug)]
pub struct CaptureTarget {
    pub adapter: u32,
    pub output: u32,
    pub vendor: Vendor,
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Codificador efectivo ("auto" se resuelve segun la GPU de la pantalla).
pub fn resolve_encoder(encoder: &str, vendor: Vendor) -> &'static str {
    match encoder {
        "nvenc" => "nvenc",
        "amf" => "amf",
        "qsv" => "qsv",
        "x264" => "x264",
        _ => match vendor {
            Vendor::Nvidia => "nvenc",
            Vendor::Amd => "amf",
            Vendor::Intel => "qsv",
            Vendor::Other => "x264",
        },
    }
}

/// Cantidad de segmentos que mantiene el anillo (clip + margen para que un
/// guardado lento no lea un segmento que ffmpeg ya esta sobrescribiendo).
pub fn ring_segments(seconds: u32) -> u32 {
    seconds.max(5).div_ceil(SEG_SECONDS) + 8
}

#[cfg_attr(not(windows), allow(dead_code))]
fn s(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn record_args(c: &ClipCfg, buffer_dir: &Path, t: CaptureTarget) -> Vec<String> {
    let fps = c.fps.clamp(10, 144);
    let br = c.bitrate_mbps.clamp(2, 100);
    let enc = resolve_encoder(&c.encoder, t.vendor);
    let mut a = s(&["-hide_banner", "-loglevel", "warning", "-nostats", "-y"]);

    // Cadena de pixeles: cada codificador recibe los cuadros por la via mas barata.
    let chain = match (enc, t.vendor) {
        // Misma GPU: los cuadros D3D11 van directo al codificador, sin copia.
        ("nvenc", Vendor::Nvidia) => String::new(),
        // Intel: conversion BGRA->NV12 en la GPU (vpp_qsv) sin pasar por la CPU.
        ("qsv", Vendor::Intel) => "hwmap=derive_device=qsv,format=qsv,vpp_qsv=format=nv12:\
             out_range=tv:out_color_matrix=bt709:out_color_primaries=bt709:out_color_transfer=bt709"
            .into(),
        ("x264", _) => "hwdownload,format=bgra,format=yuv420p".into(),
        // GPU distinta a la de la pantalla (laptops hibridas) o AMF: copia por CPU.
        _ => "hwdownload,format=bgra,format=nv12".into(),
    };
    let grab = format!(
        "ddagrab=output_idx={}:framerate={fps}:draw_mouse=1",
        t.output
    );
    let audio_in = s(&[
        "-thread_queue_size",
        "1024",
        "-f",
        "s16le",
        "-ar",
        "48000",
        "-ac",
        "2",
        "-i",
        "pipe:0",
    ]);

    if t.adapter == 0 {
        // Adaptador principal: ddagrab crea su propio dispositivo. (Con
        // -init_hw_device, nvenc intentaria usar ese dispositivo y fallaria en
        // laptops con la pantalla conectada a la GPU integrada.)
        a.extend(s(&["-thread_queue_size", "1024", "-f", "lavfi", "-i"]));
        a.push(grab);
        a.extend(audio_in);
        if !chain.is_empty() {
            a.push("-vf".into());
            a.push(chain);
        }
        a.extend(s(&["-map", "0:v:0", "-map", "1:a:0"]));
    } else {
        a.push("-init_hw_device".into());
        a.push(format!("d3d11va=dda:{}", t.adapter));
        a.extend(s(&["-filter_hw_device", "dda"]));
        a.extend(audio_in);
        let graph = if chain.is_empty() {
            format!("{grab}[v]")
        } else {
            format!("{grab},{chain}[v]")
        };
        a.push("-filter_complex".into());
        a.push(graph);
        a.extend(s(&["-map", "[v]", "-map", "0:a:0"]));
    }

    match enc {
        "nvenc" => a.extend(s(&[
            "-c:v",
            "h264_nvenc",
            "-preset",
            "p4",
            // "hq": un clip no necesita baja latencia, y "ll" bajaba mucho la calidad.
            "-tune",
            "hq",
            "-rc",
            "vbr",
            "-forced-idr",
            "1",
        ])),
        "amf" => a.extend(s(&[
            "-c:v",
            "h264_amf",
            "-quality",
            "speed",
            "-rc",
            "vbr_peak",
        ])),
        "qsv" => a.extend(s(&[
            "-c:v",
            "h264_qsv",
            "-preset",
            "veryfast",
            "-bf",
            "0",
            "-forced_idr",
            "1",
        ])),
        _ => a.extend(s(&[
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
        ])),
    }
    a.extend([
        "-b:v".into(),
        format!("{br}M"),
        "-maxrate".into(),
        format!("{}M", br + br / 2),
        "-bufsize".into(),
        format!("{}M", br * 2),
        "-g".into(),
        (fps * SEG_SECONDS).to_string(),
        // Keyframe exacto en cada limite de segmento: todos duran lo mismo.
        "-force_key_frames".into(),
        format!("expr:gte(t,n_forced*{SEG_SECONDS})"),
    ]);
    a.extend(s(&[
        "-c:a",
        "aac",
        "-b:a",
        "160k",
        "-ar",
        "48000",
        "-af",
        "aresample=async=1000:first_pts=0",
    ]));
    a.extend(s(&["-f", "segment", "-segment_format", "mpegts"]));
    a.extend([
        "-segment_time".into(),
        SEG_SECONDS.to_string(),
        "-segment_wrap".into(),
        ring_segments(c.seconds).to_string(),
        buffer_dir.join("seg%03d.ts").to_string_lossy().into_owned(),
    ]);
    a
}

/// Elige los segmentos para un clip de `seconds` (los completos necesarios mas
/// el que se esta escribiendo), ordenados del mas antiguo al mas nuevo.
pub fn select_segments(mut files: Vec<(PathBuf, SystemTime)>, seconds: u32) -> Vec<PathBuf> {
    files.sort_by_key(|(_, t)| *t);
    let want = (seconds.max(1).div_ceil(SEG_SECONDS) + 1) as usize;
    let skip = files.len().saturating_sub(want);
    files.into_iter().skip(skip).map(|(p, _)| p).collect()
}

/// Argumentos para unir los segmentos en un .mp4. Se ejecuta con el directorio
/// de trabajo en la carpeta del buffer, por eso basta con el nombre del archivo.
pub fn concat_args(segments: &[PathBuf], out: &Path) -> Vec<String> {
    let input = segments
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("|");
    let mut a = s(&["-hide_banner", "-loglevel", "error", "-y", "-i"]);
    a.push(format!("concat:{input}"));
    a.extend(s(&[
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-c",
        "copy",
        "-bsf:a",
        "aac_adtstoasc",
        "-avoid_negative_ts",
        "make_zero",
        "-movflags",
        "+faststart",
        "-f",
        "mp4",
    ]));
    a.push(out.to_string_lossy().into_owned());
    a
}

pub fn clip_name(y: u16, mo: u16, d: u16, h: u16, mi: u16, s: u16) -> String {
    format!("clip_{y:04}{mo:02}{d:02}_{h:02}{mi:02}{s:02}.mp4")
}

/// Ruta libre para el clip: agrega _2, _3... si ya existe uno con ese nombre.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = name.trim_end_matches(".mp4");
    (2..1000)
        .map(|i| dir.join(format!("{stem}_{i}.mp4")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::time::Duration;

    const PRIMARY_NV: CaptureTarget = CaptureTarget {
        adapter: 0,
        output: 0,
        vendor: Vendor::Nvidia,
    };

    #[test]
    fn anillo_tiene_margen() {
        assert_eq!(ring_segments(30), 38);
        assert_eq!(ring_segments(1), 13); // minimo 5 s
    }

    #[test]
    fn auto_elige_por_fabricante() {
        assert_eq!(resolve_encoder("auto", Vendor::Intel), "qsv");
        assert_eq!(resolve_encoder("auto", Vendor::Nvidia), "nvenc");
        assert_eq!(resolve_encoder("x264", Vendor::Nvidia), "x264");
        assert_eq!(Vendor::from_gpu_name("Intel(R) Graphics"), Vendor::Intel);
    }

    #[test]
    fn args_nvenc_misma_gpu_sin_copia() {
        let mut c = Config::default().clip;
        c.encoder = "nvenc".into();
        let j = record_args(&c, Path::new("buf"), PRIMARY_NV).join(" ");
        assert!(j.contains("ddagrab=output_idx=0:framerate=60"));
        assert!(j.contains("h264_nvenc"));
        assert!(j.contains("-tune hq"));
        assert!(!j.contains("hwdownload"));
        assert!(!j.contains("init_hw_device"));
        assert!(j.contains("-segment_wrap 38"));
        assert!(j.contains("-g 60"));
        assert!(j.contains("expr:gte(t,n_forced*1)"));
        assert!(j.ends_with("seg%03d.ts"));
    }

    #[test]
    fn args_nvenc_laptop_hibrida_copia_por_cpu() {
        let mut c = Config::default().clip;
        c.encoder = "nvenc".into();
        let t = CaptureTarget {
            vendor: Vendor::Intel,
            ..PRIMARY_NV
        };
        let j = record_args(&c, Path::new("buf"), t).join(" ");
        assert!(j.contains("hwdownload,format=bgra,format=nv12"));
    }

    #[test]
    fn args_qsv_en_intel_por_gpu() {
        let c = Config::default().clip; // auto
        let t = CaptureTarget {
            vendor: Vendor::Intel,
            ..PRIMARY_NV
        };
        let j = record_args(&c, Path::new("buf"), t).join(" ");
        assert!(j.contains("h264_qsv"));
        assert!(j.contains("vpp_qsv=format=nv12"));
        assert!(!j.contains("hwdownload"));
    }

    #[test]
    fn args_segundo_adaptador_usa_filter_complex() {
        let mut c = Config::default().clip;
        c.encoder = "x264".into();
        let t = CaptureTarget {
            adapter: 1,
            output: 2,
            vendor: Vendor::Amd,
        };
        let a = record_args(&c, Path::new("buf"), t);
        let j = a.join(" ");
        assert!(j.contains("-init_hw_device d3d11va=dda:1"));
        assert!(j.contains("ddagrab=output_idx=2:framerate=60:draw_mouse=1,hwdownload"));
        assert!(j.contains("-map [v] -map 0:a:0"));
    }

    #[test]
    fn selecciona_los_mas_recientes_en_orden() {
        let t0 = SystemTime::UNIX_EPOCH;
        let files: Vec<_> = (0..38u64)
            .map(|i| {
                (
                    PathBuf::from(format!("seg{i:03}.ts")),
                    t0 + Duration::from_secs((i * 7) % 38),
                )
            })
            .collect();
        let sel = select_segments(files, 30); // 30 completos + el actual
        assert_eq!(sel.len(), 31);
        let times: Vec<u64> = sel
            .iter()
            .map(|p| {
                let i: u64 = p.to_string_lossy()[3..6].parse().unwrap();
                (i * 7) % 38
            })
            .collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(times[0], 7);
    }

    #[test]
    fn concat_usa_protocolo_con_nombres_relativos() {
        let a = concat_args(
            &[Path::new("b").join("seg001.ts"), Path::new("b").join("seg002.ts")],
            Path::new("out.mp4"),
        );
        assert!(a.contains(&"concat:seg001.ts|seg002.ts".to_string()));
        assert!(a.contains(&"aac_adtstoasc".to_string()));
    }

    #[test]
    fn nombre_de_clip() {
        assert_eq!(clip_name(2026, 11, 4, 9, 5, 3), "clip_20261104_090503.mp4");
    }
}
