//! Preuve bit a bit du noyau `ImprovedNoise` contre le bruit reel du jeu (voie A, ADR-082).
//!
//! `fixtures/improved_noise.bin` est produit par
//! `tools/kernel-reference/ReferenceImprovedNoise.java` : trois bruits construits par le
//! constructeur du jeu, leur table et leurs decalages lus par reflexion, puis la valeur que
//! le jeu rend pour 1 500 points chacun. Format (petit-boutiste) : `u32` magique, `u32`
//! nombre de bruits ; par bruit : 256 octets, 3 `f64` de decalage, `u32` nombre de points,
//! puis par point 6 `f64` (x, y, z, `y_scale`, `y_fudge`, valeur).

use rfx_kernels::improved_noise::{ImprovedNoise, LengthMismatch};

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
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().expect("4 octets"))
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().expect("8 octets"))
    }
}

struct Sample {
    x: f64,
    y: f64,
    z: f64,
    y_scale: f64,
    y_fudge: f64,
    expected: f64,
}

fn load() -> Vec<(ImprovedNoise, Vec<Sample>)> {
    let bytes = include_bytes!("fixtures/improved_noise.bin");
    let mut r = Reader { bytes, at: 0 };
    assert_eq!(r.u32(), 0x4B4E_4F49, "fichier de reference inattendu");
    let noises = r.u32();
    (0..noises)
        .map(|_| {
            let mut table = [0_u8; 256];
            table.copy_from_slice(r.take(256));
            let offset = [r.f64(), r.f64(), r.f64()];
            let count = r.u32();
            let samples = (0..count)
                .map(|_| Sample {
                    x: r.f64(),
                    y: r.f64(),
                    z: r.f64(),
                    y_scale: r.f64(),
                    y_fudge: r.f64(),
                    expected: r.f64(),
                })
                .collect();
            (ImprovedNoise::new(table, offset), samples)
        })
        .collect()
}

#[test]
fn every_value_matches_the_game_bit_for_bit() {
    let all = load();
    assert_eq!(all.len(), 3);
    let mut checked = 0;
    let mut vertical_steps = 0;
    for (noise, samples) in &all {
        for s in samples {
            let got = noise.noise(s.x, s.y, s.z, s.y_scale, s.y_fudge);
            assert_eq!(
                got.to_bits(),
                s.expected.to_bits(),
                "({}, {}, {}, {}, {}) : {got:e} au lieu de {:e}",
                s.x,
                s.y,
                s.z,
                s.y_scale,
                s.y_fudge,
                s.expected
            );
            checked += 1;
            vertical_steps += usize::from(s.y_scale != 0.0);
        }
    }
    assert_eq!(checked, 4_500);
    // La reference couvre aussi l'etagement vertical, pas seulement le cas courant.
    assert!(vertical_steps > 1_000, "{vertical_steps}");
}

#[test]
fn the_batch_equals_the_scalar_and_refuses_ragged_input() {
    let (noise, samples) = &load()[1];
    let (xs, ys, zs): (Vec<f64>, Vec<f64>, Vec<f64>) =
        samples.iter().map(|s| (s.x, s.y, s.z)).collect();
    let mut out = vec![0.0; xs.len()];
    noise
        .noise_batch(&xs, &ys, &zs, 0.0, 0.0, &mut out)
        .expect("lot");
    for (value, s) in out.iter().zip(samples) {
        assert_eq!(
            value.to_bits(),
            noise.noise(s.x, s.y, s.z, 0.0, 0.0).to_bits()
        );
    }
    let mut short = vec![9.0; xs.len() - 1];
    assert_eq!(
        noise.noise_batch(&xs, &ys, &zs, 0.0, 0.0, &mut short),
        Err(LengthMismatch)
    );
    assert!(
        short.iter().all(|v| (*v - 9.0).abs() < f64::EPSILON),
        "out intact"
    );
}
