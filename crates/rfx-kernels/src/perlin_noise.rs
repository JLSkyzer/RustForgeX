//! Bruit de Perlin multi-octave : la somme d'octaves de `PerlinNoise.getValue` (ADR-082).
//!
//! Maturite : `EXPERIMENTAL`, jamais active. Verifie bit a bit contre le jeu
//! (`tests/perlin_noise.rs`, sorties de `tools/kernel-reference/ReferencePerlinNoise.java`).
//!
//! Chaque octave echantillonne l'entree a une frequence double de la precedente (et un poids
//! moitie moindre), apres un **enroulement** des coordonnees sur 2^25 pour que les tres
//! grandes valeurs gardent de la precision. Une octave d'amplitude nulle n'existe pas
//! (`None`) : elle n'est ni construite ni echantillonnee.

use crate::improved_noise::ImprovedNoise;

/// `2^25` : la periode d'enroulement des coordonnees.
const WRAP: f64 = 33_554_432.0;

/// `Mth.lfloor` : conversion en `long` avec correction pour les negatifs.
fn lfloor(value: f64) -> i64 {
    let truncated = value as i64;
    if value < truncated as f64 {
        truncated.wrapping_sub(1)
    } else {
        truncated
    }
}

/// `PerlinNoise.wrap` : ramene une coordonnee dans `[-2^24, 2^24)` en conservant sa phase.
fn wrap(value: f64) -> f64 {
    value - lfloor(value / WRAP + 0.5) as f64 * WRAP
}

/// Une octave : son bruit, absent si son amplitude est nulle, et son amplitude.
#[derive(Debug, Clone, PartialEq)]
pub struct Octave {
    /// Bruit de l'octave ; `None` si l'amplitude est nulle.
    pub noise: Option<ImprovedNoise>,
    /// Amplitude de l'octave (celle du jeu, y compris pour une octave absente).
    pub amplitude: f64,
}

/// Une somme d'octaves.
#[derive(Debug, Clone, PartialEq)]
pub struct PerlinNoise {
    octaves: Vec<Octave>,
    lowest_freq_value_factor: f64,
    lowest_freq_input_factor: f64,
}

impl PerlinNoise {
    /// Somme de ces octaves, de la plus basse frequence a la plus haute. Les deux facteurs sont
    /// ceux de la plus basse frequence : fournis par le jeu, non derives ici.
    #[must_use]
    pub fn new(
        octaves: Vec<Octave>,
        lowest_freq_value_factor: f64,
        lowest_freq_input_factor: f64,
    ) -> Self {
        Self {
            octaves,
            lowest_freq_value_factor,
            lowest_freq_input_factor,
        }
    }

    /// Valeur au point `(x, y, z)` (`PerlinNoise.getValue`). `flat` remplace la coordonnee y de
    /// chaque octave par l'oppose de son decalage vertical.
    #[must_use]
    pub fn value(&self, x: f64, y: f64, z: f64, y_scale: f64, y_fudge: f64, flat: bool) -> f64 {
        let mut sum = 0.0;
        let mut input_factor = self.lowest_freq_input_factor;
        let mut value_factor = self.lowest_freq_value_factor;
        for octave in &self.octaves {
            if let Some(noise) = &octave.noise {
                let sampled_y = if flat {
                    -noise.offset_y()
                } else {
                    wrap(y * input_factor)
                };
                let sample = noise.noise(
                    wrap(x * input_factor),
                    sampled_y,
                    wrap(z * input_factor),
                    y_scale * input_factor,
                    y_fudge * input_factor,
                );
                sum += octave.amplitude * sample * value_factor;
            }
            input_factor *= 2.0;
            value_factor /= 2.0;
        }
        sum
    }
}
