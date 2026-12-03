//! Preuve bit a bit du noyau `PerlinNoise` contre la somme d'octaves reelle du jeu (ADR-082).
//!
//! `fixtures/perlin_noise.bin` : produit par `tools/kernel-reference/ReferencePerlinNoise.java`.
//! Format (petit-boutiste) : `u32` magique, `u32` nombre de bruits ; par bruit : `u32` nombre
//! d'octaves, puis par octave un octet de presence, si present 256 octets de table et trois
//! `f64` de decalage, puis un `f64` d'amplitude ; deux `f64` (facteur de valeur, facteur
//! d'entree de la plus basse frequence) ; `u32` points ; par point cinq `f64` (x, y, z,
//! `y_scale`, `y_fudge`), un octet `flat` et un `f64` de valeur.

use rfx_kernels::improved_noise::ImprovedNoise;
use rfx_kernels::perlin_noise::{Octave, PerlinNoise};

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let slice = &self.bytes[self.at..self.at + n];
        self.at += n;
        slice
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().expect("4 octets"))
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().expect("8 octets"))
    }
}

struct Sample {
    at: [f64; 5],
    flat: bool,
    expected: f64,
}

fn load() -> Vec<(PerlinNoise, Vec<Sample>)> {
    let bytes = include_bytes!("fixtures/perlin_noise.bin");
    let mut r = Reader { bytes, at: 0 };
    assert_eq!(r.u32(), 0x4B4C_5250, "fichier de reference inattendu");
    let count = r.u32();
    (0..count)
        .map(|_| {
            let octaves = (0..r.u32())
                .map(|_| {
                    let noise = (r.u8() == 1).then(|| {
                        let mut table = [0_u8; 256];
                        table.copy_from_slice(r.take(256));
                        ImprovedNoise::new(table, [r.f64(), r.f64(), r.f64()])
                    });
                    Octave {
                        noise,
                        amplitude: r.f64(),
                    }
                })
                .collect();
            let (value_factor, input_factor) = (r.f64(), r.f64());
            let points = r.u32();
            let samples = (0..points)
                .map(|_| Sample {
                    at: [r.f64(), r.f64(), r.f64(), r.f64(), r.f64()],
                    flat: r.u8() == 1,
                    expected: r.f64(),
                })
                .collect();
            (
                PerlinNoise::new(octaves, value_factor, input_factor),
                samples,
            )
        })
        .collect()
}

#[test]
fn every_sum_matches_the_game_bit_for_bit() {
    let all = load();
    assert_eq!(all.len(), 4);
    let (mut checked, mut flat) = (0, 0);
    for (perlin, samples) in &all {
        for s in samples {
            let [x, y, z, y_scale, y_fudge] = s.at;
            let got = perlin.value(x, y, z, y_scale, y_fudge, s.flat);
            assert_eq!(
                got.to_bits(),
                s.expected.to_bits(),
                "{:?} plat={} : {got:e} au lieu de {:e}",
                s.at,
                s.flat,
                s.expected
            );
            checked += 1;
            flat += usize::from(s.flat);
        }
    }
    assert_eq!(checked, 4_800);
    assert!(flat > 500, "{flat}");
}
