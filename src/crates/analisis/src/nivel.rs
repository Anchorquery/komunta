// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! How loud a take's voice is: its integrated loudness (ITU-R BS.1770, the
//! LUFS platforms measure by) and its highest peak, over the stretches
//! where somebody speaks. The montage evens its takes out with it.

use std::path::Path;

use concat_media::{AudioDecoder, AudioOptions, SampleFormat};
use serde::{Deserialize, Serialize};

/// The rate it is measured at: enough for the voice and its peaks.
const MUESTREO: usize = 24_000;
/// In stereo, as the export mixes it, so a mono file measures what it
/// will sound like there.
const CANALES: usize = 2;
/// Blocks quieter than this are not part of the programme.
const PUERTA: f64 = -70.0;

/// A take's level, as `analisis.json` keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nivel {
    /// Integrated loudness, in LUFS, to the tenth.
    pub lufs: f64,
    /// The highest peak, in dBFS, to the tenth.
    pub pico_db: f64,
}

impl Nivel {
    /// Measures the file at `ruta` over its `voz` stretches (seconds).
    /// None when nothing is loud enough to measure.
    pub fn de_archivo(ruta: &Path, voz: &[(f64, f64)]) -> Result<Option<Self>, concat_media::Error> {
        let opciones = AudioOptions {
            rate: MUESTREO as u32,
            channels: CANALES as _,
            format: SampleFormat::F32,
            ..AudioOptions::default()
        };
        let audio = AudioDecoder::open(ruta, &opciones)?.collect_f32()?;
        Ok(Self::medir(&audio, MUESTREO, voz))
    }

    /// As [`Nivel::de_archivo`], of interleaved stereo at `muestreo`.
    pub fn medir(audio: &[f32], muestreo: usize, voz: &[(f64, f64)]) -> Option<Self> {
        let marcos = audio.len() / CANALES;
        let mut pico = 0f32;
        // The mean square of each 100 ms, both channels added; a block is
        // four of them in a row.
        let paso = muestreo / 10;
        let mut bloques: Vec<f64> = Vec::new();
        for &(inicio, fin) in voz {
            let desde = ((inicio.max(0.0) * muestreo as f64) as usize).min(marcos);
            let hasta = ((fin.max(0.0) * muestreo as f64) as usize).clamp(desde, marcos);
            let tramo = &audio[desde * CANALES..hasta * CANALES];
            pico = tramo.iter().fold(pico, |alto, muestra| alto.max(muestra.abs()));
            let mut filtros = [Filtro::nuevo(muestreo as f64), Filtro::nuevo(muestreo as f64)];
            let pasos: Vec<f64> = tramo
                .chunks_exact(paso * CANALES)
                .map(|trozo| {
                    trozo
                        .chunks_exact(CANALES)
                        .map(|marco| {
                            filtros
                                .iter_mut()
                                .zip(marco)
                                .map(|(filtro, &muestra)| filtro.pasar(f64::from(muestra)).powi(2))
                                .sum::<f64>()
                        })
                        .sum::<f64>()
                        / paso as f64
                })
                .collect();
            bloques.extend(pasos.windows(4).map(|cuatro| cuatro.iter().sum::<f64>() / 4.0));
        }
        bloques.retain(|energia| sonoridad(*energia) > PUERTA);
        let relativa = sonoridad(media(&bloques)?) - 10.0;
        bloques.retain(|energia| sonoridad(*energia) > relativa);
        let decimas = |valor: f64| (valor * 10.0).round() / 10.0;
        Some(Self {
            lufs: decimas(sonoridad(media(&bloques)?)),
            pico_db: decimas(20.0 * f64::from(pico.max(1e-6)).log10()),
        })
    }
}

fn media(valores: &[f64]) -> Option<f64> {
    (!valores.is_empty()).then(|| valores.iter().sum::<f64>() / valores.len() as f64)
}

fn sonoridad(energia: f64) -> f64 {
    -0.691 + 10.0 * (energia + 1e-15).log10()
}

/// The K weighting: a shelf for the head and a high-pass, each a biquad
/// whose coefficients are worked out for the rate.
struct Filtro([Biquad; 2]);

struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Filtro {
    fn nuevo(muestreo: f64) -> Self {
        let (f, q) = (1_681.974_450_955_533, 0.707_175_236_955_419_6);
        let k = (std::f64::consts::PI * f / muestreo).tan();
        let vh = 10f64.powf(3.999_843_853_973_347 / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        let repisa = Biquad {
            b: [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        };
        let (f, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
        let k = (std::f64::consts::PI * f / muestreo).tan();
        let a0 = 1.0 + k / q + k * k;
        let graves = Biquad {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        };
        Self([repisa, graves])
    }

    fn pasar(&mut self, muestra: f64) -> f64 {
        self.0.iter_mut().fold(muestra, |x, etapa| {
            let y = etapa.b[0] * x + etapa.z[0];
            etapa.z[0] = etapa.b[1] * x - etapa.a[0] * y + etapa.z[1];
            etapa.z[1] = etapa.b[2] * x - etapa.a[1] * y;
            y
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `segundos` of a 997 Hz sine in both channels.
    fn seno(db: f64, segundos: f64) -> Vec<f32> {
        let amplitud = 10f64.powf(db / 20.0);
        (0..(segundos * MUESTREO as f64) as usize)
            .flat_map(|n| {
                let fase = std::f64::consts::TAU * 997.0 * n as f64 / MUESTREO as f64;
                [(amplitud * fase.sin()) as f32; CANALES]
            })
            .collect()
    }

    /// The standard's own check: a 997 Hz sine at -23 dBFS in both
    /// channels measures -23 LUFS.
    #[test]
    fn the_reference_tone_measures_what_the_standard_says() {
        let nivel = Nivel::medir(&seno(-23.0, 5.0), MUESTREO, &[(0.0, 5.0)]).unwrap();
        assert!((nivel.lufs + 23.0).abs() <= 0.2, "{nivel:?}");
        assert!((nivel.pico_db + 23.0).abs() <= 0.1, "{nivel:?}");
    }

    #[test]
    fn only_the_voice_is_measured() {
        let mut audio = seno(-6.0, 2.0);
        audio.extend(seno(-20.0, 3.0));
        let nivel = Nivel::medir(&audio, MUESTREO, &[(2.0, 5.0)]).unwrap();
        assert!((nivel.lufs + 20.0).abs() <= 0.2, "{nivel:?}");
        assert!((nivel.pico_db + 20.0).abs() <= 0.1, "{nivel:?}");
    }

    #[test]
    fn silence_and_stretches_past_the_end_have_no_level() {
        assert_eq!(Nivel::medir(&vec![0.0; MUESTREO * 4], MUESTREO, &[(0.0, 2.0)]), None);
        assert_eq!(Nivel::medir(&seno(-10.0, 1.0), MUESTREO, &[(5.0, 9.0)]), None);
        assert_eq!(Nivel::medir(&[], MUESTREO, &[]), None);
    }
}
