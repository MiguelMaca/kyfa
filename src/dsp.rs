//! Procesamiento de audio del motor de Kyfa (sin dependencias de Windows).
//!
//! - `Eq5`: ecualizador de 5 bandas con filtros biquad (formulas de R. Bristow-
//!   Johnson), las mismas frecuencias y tipos que se escriben para Equalizer APO:
//!   shelf de graves a 80 Hz, campanas en 250 Hz / 1 kHz / 4 kHz y shelf de
//!   agudos a 10 kHz. Lleva preamp negativo para no saturar al subir bandas.
//! - `peak`: pico absoluto de un bloque (para los medidores).

use crate::config::{EqCfg, EQ_FREQS};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    fn new(shape: Shape, fc: f32, gain_db: f32, q: f32, rate: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * fc / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let sa = 2.0 * a.sqrt() * alpha;
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::Peak => (
                1.0 + alpha * a,
                -2.0 * cos,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos,
                1.0 - alpha / a,
            ),
            Shape::LowShelf => (
                a * ((a + 1.0) - (a - 1.0) * cos + sa),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                a * ((a + 1.0) - (a - 1.0) * cos - sa),
                (a + 1.0) + (a - 1.0) * cos + sa,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                (a + 1.0) + (a - 1.0) * cos - sa,
            ),
            Shape::HighShelf => (
                a * ((a + 1.0) + (a - 1.0) * cos + sa),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - sa),
                (a + 1.0) - (a - 1.0) * cos + sa,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - sa,
            ),
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

/// EQ estereo (audio intercalado L R L R ...).
pub struct Eq5 {
    key: Option<[f32; 5]>,
    filters: [Biquad; 5],
    /// Estado (z1, z2) por filtro y canal.
    z: [[[f32; 2]; 2]; 5],
    preamp: f32,
    rate: f32,
}

impl Eq5 {
    pub fn new(rate: u32) -> Self {
        Self {
            key: None,
            filters: [Biquad::default(); 5],
            z: [[[0.0; 2]; 2]; 5],
            preamp: 1.0,
            rate: rate as f32,
        }
    }

    /// Recalcula los filtros solo si cambiaron las ganancias.
    fn update(&mut self, gains: &[f32; 5]) {
        if self.key.as_ref() == Some(gains) {
            return;
        }
        for (i, (&fc, &g)) in EQ_FREQS.iter().zip(gains.iter()).enumerate() {
            let (shape, q) = match i {
                0 => (Shape::LowShelf, 0.7),
                4 => (Shape::HighShelf, 0.7),
                _ => (Shape::Peak, 1.0),
            };
            self.filters[i] = Biquad::new(shape, fc, g, q, self.rate);
        }
        let max_gain = gains.iter().cloned().fold(0.0f32, f32::max);
        self.preamp = 10f32.powf(-max_gain / 20.0);
        self.key = Some(*gains);
    }

    /// Aplica el EQ si esta activo y tiene alguna banda distinta de 0 dB.
    pub fn process(&mut self, cfg: &EqCfg, buf: &mut [f32]) {
        if !cfg.enabled || cfg.gains.iter().all(|g| g.abs() < 0.05) {
            if self.key.is_some() {
                self.key = None;
                self.z = [[[0.0; 2]; 2]; 5];
            }
            return;
        }
        self.update(&cfg.gains);
        for frame in buf.chunks_exact_mut(2) {
            for (c, s) in frame.iter_mut().enumerate() {
                let mut x = *s * self.preamp;
                for (f, z) in self.filters.iter().zip(self.z.iter_mut()) {
                    // Forma directa II transpuesta.
                    let y = f.b0 * x + z[c][0];
                    z[c][0] = f.b1 * x - f.a1 * y + z[c][1];
                    z[c][1] = f.b2 * x - f.a2 * y;
                    x = y;
                }
                *s = x;
            }
        }
    }
}

pub fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

/// Cuadros de rampa al empezar o al quedarse sin datos (~1.3 ms): evita chasquidos.
const FADE_FRAMES: usize = 64;
/// Correccion maxima de velocidad (0.4 %, inaudible) para seguir a otro reloj.
const MAX_SKEW: f64 = 0.004;

/// Lee audio estereo intercalado de un anillo que llena OTRO reloj (otra tarjeta,
/// un cable virtual, el reloj del sistema...).
///
/// Dos relojes de audio nunca van exactamente a la misma velocidad, y tras
/// suspender el equipo la diferencia puede crecer. Antes se descartaba audio o se
/// esperaba a rellenar el colchon cada pocos segundos, lo que se oia como
/// chasquidos o audio "roto". Aqui se remuestrea con una velocidad ajustada
/// (±0.4 %) para mantener el colchon cerca del objetivo, con rampas suaves cuando
/// de verdad faltan datos.
pub struct Resync {
    /// Colchon objetivo (cuadros) antes de empezar a sonar.
    prime: usize,
    /// Si el colchon supera esto, se descarta lo viejo de golpe (latencia acotada).
    max: usize,
    primed: bool,
    /// Posicion fraccionaria dentro del anillo (en cuadros).
    frac: f64,
    /// Nivel del colchon suavizado (cuadros).
    level: f64,
    /// Cuadros de rampa de entrada que faltan.
    fade_in: usize,
}

impl Resync {
    pub fn new(prime_frames: usize, max_frames: usize) -> Self {
        Self {
            prime: prime_frames.max(1),
            max: max_frames.max(prime_frames + 1),
            primed: false,
            frac: 0.0,
            level: prime_frames as f64,
            fade_in: 0,
        }
    }

    /// Velocidad de lectura segun el colchon (1.0 = igual que el productor).
    pub fn ratio(&self) -> f64 {
        let err = (self.level - self.prime as f64) / self.prime as f64;
        1.0 + (err * 0.01).clamp(-MAX_SKEW, MAX_SKEW)
    }

    /// Escribe `out.len() / 2` cuadros en `out` (sumandolos si `add`), con `gain`.
    /// Devuelve el pico de lo escrito. Si no hay datos deja `out` como estaba.
    pub fn read(&mut self, ring: &mut VecDeque<f32>, out: &mut [f32], gain: f32, add: bool) -> f32 {
        let n_out = out.len() / 2;
        let mut avail = ring.len() / 2;
        if !self.primed {
            if avail < self.prime {
                if !add {
                    out.fill(0.0);
                }
                return 0.0;
            }
            self.primed = true;
            self.frac = 0.0;
            self.level = avail as f64;
            self.fade_in = FADE_FRAMES;
        }
        // Atraso grande (p. ej. el equipo se suspendio): se salta a lo reciente.
        if avail > self.max + n_out {
            let drop = avail - self.prime;
            ring.drain(..drop * 2);
            avail -= drop;
            self.frac = 0.0;
            self.level = avail as f64;
        }

        let ratio = self.ratio();
        let end = self.frac + n_out as f64 * ratio;
        let mut pk = 0.0f32;
        let mut put = |i: usize, c: usize, v: f32, fade: f32| {
            let v = v * gain * fade;
            pk = pk.max(v.abs());
            let o = &mut out[i * 2 + c];
            if add {
                *o += v;
            } else {
                *o = v;
            }
        };

        if (end.floor() as usize) < avail {
            // Caso normal: interpolacion lineal a la velocidad ajustada.
            for i in 0..n_out {
                let p = self.frac + i as f64 * ratio;
                let idx = p as usize;
                let t = (p - idx as f64) as f32;
                let fade = if self.fade_in > 0 {
                    self.fade_in -= 1;
                    1.0 - self.fade_in as f32 / FADE_FRAMES as f32
                } else {
                    1.0
                };
                for c in 0..2 {
                    let a = ring[idx * 2 + c];
                    let b = ring[idx * 2 + 2 + c];
                    put(i, c, a + (b - a) * t, fade);
                }
            }
            let used = end.floor() as usize;
            self.frac = end - used as f64;
            ring.drain(..used * 2);
            let left = (ring.len() / 2) as f64;
            self.level += (left - self.level) * 0.02;
        } else {
            // Se acabo el audio: lo que quede, con rampa de salida, y a esperar
            // otro colchon. Lo que falta queda en silencio.
            let take = avail.min(n_out);
            for i in 0..take {
                let fade = ((take - i) as f32 / FADE_FRAMES as f32).min(1.0);
                for c in 0..2 {
                    put(i, c, ring[i * 2 + c], fade);
                }
            }
            if !add {
                out[take * 2..].fill(0.0);
            }
            ring.drain(..take * 2);
            self.primed = false;
        }
        pk
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, n: usize) -> Vec<f32> {
        (0..n)
            .flat_map(|i| {
                let v = 0.25 * (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin();
                [v, v]
            })
            .collect()
    }

    /// Pico de la segunda mitad (ya sin el transitorio inicial).
    fn settled_peak(b: &[f32]) -> f32 {
        peak(&b[b.len() / 2..])
    }

    #[test]
    fn plano_no_toca_el_audio() {
        let mut eq = Eq5::new(48_000);
        let orig = sine(1000.0, 4800);
        let mut b = orig.clone();
        eq.process(&EqCfg { enabled: true, ..Default::default() }, &mut b);
        assert_eq!(b, orig);
    }

    #[test]
    fn subir_una_banda_sube_esa_frecuencia_y_no_otra() {
        let cfg = EqCfg {
            enabled: true,
            gains: [0.0, 0.0, 6.0, 0.0, 0.0],
            apo_device: String::new(),
        };
        // 1 kHz: +6 dB de banda y -6 dB de preamp => queda igual.
        let mut b = sine(1000.0, 9600);
        Eq5::new(48_000).process(&cfg, &mut b);
        assert!((settled_peak(&b) - 0.25).abs() < 0.02, "{}", settled_peak(&b));
        // 80 Hz casi no lo toca la banda de 1 kHz: solo baja por el preamp (-6 dB).
        let mut b = sine(80.0, 19200);
        Eq5::new(48_000).process(&cfg, &mut b);
        assert!((settled_peak(&b) - 0.125).abs() < 0.02, "{}", settled_peak(&b));
    }

    /// Productor y consumidor con relojes distintos: nunca se queda sin datos
    /// ni acumula retraso (antes habia cortes cada pocos segundos).
    #[test]
    fn resync_sigue_un_reloj_distinto() {
        for producer_rate in [47_950.0f64, 48_000.0, 48_060.0] {
            let mut ring = VecDeque::new();
            let mut rs = Resync::new(1440, 4800);
            let mut produced = 0.0f64;
            let mut underruns = 0;
            let mut out = vec![0.0f32; 480 * 2];
            // 60 s en bloques de 10 ms.
            for step in 0..6000 {
                let target = producer_rate * (step + 1) as f64 / 100.0;
                while produced < target {
                    ring.extend([0.5f32, 0.5]);
                    produced += 1.0;
                }
                rs.read(&mut ring, &mut out, 1.0, false);
                if step > 50 && out.iter().any(|s| *s < 0.49) {
                    underruns += 1;
                }
            }
            assert_eq!(underruns, 0, "productor a {producer_rate}");
            assert!(ring.len() / 2 < 4800, "retraso acumulado: {}", ring.len() / 2);
        }
    }

    #[test]
    fn resync_espera_colchon_y_suma() {
        let mut ring: VecDeque<f32> = std::iter::repeat_n(0.25f32, 100).collect();
        let mut rs = Resync::new(1440, 4800);
        let mut out = vec![0.1f32; 64];
        assert_eq!(rs.read(&mut ring, &mut out, 1.0, true), 0.0);
        assert!(out.iter().all(|s| *s == 0.1), "sin colchon no toca la salida");
        ring.extend(std::iter::repeat_n(0.25f32, 4000));
        rs.read(&mut ring, &mut out, 2.0, true);
        assert!(out.iter().all(|s| *s >= 0.1 && *s <= 0.6 + 1e-6));
    }

    #[test]
    fn graves_con_shelf() {
        let cfg = EqCfg {
            enabled: true,
            gains: [-12.0, 0.0, 0.0, 0.0, 0.0],
            apo_device: String::new(),
        };
        let mut b = sine(30.0, 48_000);
        Eq5::new(48_000).process(&cfg, &mut b);
        // -12 dB => ~0.063 (con algo de margen por la pendiente del shelf).
        assert!(settled_peak(&b) < 0.09, "{}", settled_peak(&b));
    }
}
