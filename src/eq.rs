//! Generacion del archivo de Equalizer APO (EQ de 5 bandas).
//! Equalizer APO aplica filtros por DISPOSITIVO (no por aplicacion), por eso se
//! usa para el microfono y para la salida general.

use crate::config::{EqCfg, EQ_FREQS};
use std::fmt::Write;

fn section(out: &mut String, device: &str, eq: &EqCfg) {
    if !eq.enabled || device.trim().is_empty() {
        return;
    }
    let max_gain = eq.gains.iter().cloned().fold(0.0f32, f32::max);
    let _ = writeln!(out, "Device: {}", device.trim());
    // Preamp negativo para evitar saturacion cuando se sube alguna banda.
    let _ = writeln!(out, "Preamp: {:.1} dB", -max_gain);
    for (i, (&fc, &g)) in EQ_FREQS.iter().zip(eq.gains.iter()).enumerate() {
        let kind = match i {
            0 => "LSC",
            4 => "HSC",
            _ => "PK",
        };
        if kind == "PK" {
            let _ = writeln!(
                out,
                "Filter {}: ON PK Fc {:.0} Hz Gain {:.1} dB Q 1.0",
                i + 1,
                fc,
                g
            );
        } else {
            let _ = writeln!(
                out,
                "Filter {}: ON {} Fc {:.0} Hz Gain {:.1} dB Q 0.7",
                i + 1,
                kind,
                fc,
                g
            );
        }
    }
}

/// Texto completo del archivo que incluye el config.txt de Equalizer APO.
pub fn apo_text(mic_dev: &str, mic: &EqCfg, out_dev: &str, out: &EqCfg) -> String {
    let mut s = String::from("# Generado por Kyfa. No editar a mano.\n");
    let mic_dev = if mic.apo_device.trim().is_empty() {
        mic_dev
    } else {
        &mic.apo_device
    };
    let out_dev = if out.apo_device.trim().is_empty() {
        out_dev
    } else {
        &out.apo_device
    };
    section(&mut s, mic_dev, mic);
    section(&mut s, out_dev, out);
    s.push_str("Device: all\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genera_bandas_y_preamp() {
        let eq = EqCfg {
            enabled: true,
            gains: [4.0, 0.0, -2.0, 3.0, 0.0],
            apo_device: String::new(),
        };
        let t = apo_text("Microphone (USB)", &eq, "Speakers", &EqCfg::default());
        assert!(t.contains("Device: Microphone (USB)"));
        assert!(t.contains("Preamp: -4.0 dB"));
        assert!(t.contains("Filter 1: ON LSC Fc 80 Hz Gain 4.0 dB"));
        assert!(t.contains("Filter 3: ON PK Fc 1000 Hz Gain -2.0 dB Q 1.0"));
        assert!(t.contains("Filter 5: ON HSC Fc 10000 Hz"));
        assert!(!t.contains("Speakers"));
    }

    #[test]
    fn override_de_dispositivo() {
        let eq = EqCfg {
            enabled: true,
            gains: [1.0; 5],
            apo_device: "Mi Mic".into(),
        };
        assert!(apo_text("Otro", &eq, "", &EqCfg::default()).contains("Device: Mi Mic"));
    }
}
