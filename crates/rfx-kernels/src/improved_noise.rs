//! Bruit de Perlin ameliore : l'echantillon unitaire d'une octave (ADR-082).
//!
//! Cahier des charges : voie A (ADR-081). Maturite : `EXPERIMENTAL`, jamais active.
//!
//! La verification est la comparaison **bit a bit** avec le bruit reel du jeu
//! (`tests/improved_noise.rs`, sorties produites par
//! `tools/kernel-reference/ReferenceImprovedNoise.java`). Les doubles sont combines dans le
//! meme ordre que le jeu : une addition de plus ou de moins change les bits, et l'oracle de
//! C-24 est strict (ADR-074). Aucune instruction fusionnee (FMA) : Rust n'en emet pas sans
//! demande explicite.

/// Les seize directions de gradient : les douze aretes d'un cube, puis quatre repetees.
const GRADIENT: [[i32; 3]; 16] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
    [1, 1, 0],
    [0, -1, 1],
    [-1, 1, 0],
    [0, -1, -1],
];

/// `(double) 1.0E-7F` : la constante du jeu est un `float` elargi, pas `1.0E-7`.
const SHIFT_UP_EPSILON: f64 = 1.000_000_011_686_097_4e-7;

/// Une octave de bruit : table de permutation et decalages, fournis par l'appelant.
#[derive(Debug, Clone, PartialEq)]
pub struct ImprovedNoise {
    permutation: [u8; 256],
    offset: [f64; 3],
}

/// `Mth.floor` : conversion entiere avec correction pour les negatifs. `as i32` sature et
/// rend 0 pour NaN, comme `d2i` de la JVM.
fn floor(value: f64) -> i32 {
    let truncated = value as i32;
    if value < f64::from(truncated) {
        truncated.wrapping_sub(1)
    } else {
        truncated
    }
}

/// `Mth.smoothstep` : dans l'ordre exact des operations du jeu.
fn smoothstep(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn lerp2(x: f64, y: f64, v00: f64, v10: f64, v01: f64, v11: f64) -> f64 {
    lerp(y, lerp(x, v00, v10), lerp(x, v01, v11))
}

fn gradient_dot(hash: i32, x: f64, y: f64, z: f64) -> f64 {
    let g = GRADIENT[(hash & 15) as usize];
    f64::from(g[0]) * x + f64::from(g[1]) * y + f64::from(g[2]) * z
}

impl ImprovedNoise {
    /// Octave de table `permutation` et de decalages `offset` (x, y, z).
    ///
    /// La table et les decalages viennent du generateur aleatoire du jeu a la construction ;
    /// ce noyau ne les derive pas, il n'echantillonne que.
    #[must_use]
    pub fn new(permutation: [u8; 256], offset: [f64; 3]) -> Self {
        Self {
            permutation,
            offset,
        }
    }

    /// Decalage vertical de l'octave (`yo`).
    #[must_use]
    pub fn offset_y(&self) -> f64 {
        self.offset[1]
    }

    fn p(&self, index: i32) -> i32 {
        i32::from(self.permutation[(index & 255) as usize])
    }

    /// Valeur du bruit au point `(x, y, z)`. `y_scale` et `y_fudge` sont ceux du jeu
    /// (`y_scale` nul : pas d'etagement vertical).
    #[must_use]
    pub fn noise(&self, x: f64, y: f64, z: f64, y_scale: f64, y_fudge: f64) -> f64 {
        let d0 = x + self.offset[0];
        let d1 = y + self.offset[1];
        let d2 = z + self.offset[2];
        let i = floor(d0);
        let j = floor(d1);
        let k = floor(d2);
        let xr = d0 - f64::from(i);
        let yr = d1 - f64::from(j);
        let zr = d2 - f64::from(k);
        let y_step = if y_scale == 0.0 {
            0.0
        } else {
            let capped = if y_fudge >= 0.0 && y_fudge < yr {
                y_fudge
            } else {
                yr
            };
            f64::from(floor(capped / y_scale + SHIFT_UP_EPSILON)) * y_scale
        };
        self.sample_and_lerp(i, j, k, [xr, yr - y_step, zr], yr)
    }

    fn sample_and_lerp(&self, x: i32, y: i32, z: i32, rel: [f64; 3], yr_original: f64) -> f64 {
        let [xr, yr, zr] = rel;
        let i = self.p(x);
        let j = self.p(x.wrapping_add(1));
        let k = self.p(i.wrapping_add(y));
        let l = self.p(i.wrapping_add(y).wrapping_add(1));
        let i1 = self.p(j.wrapping_add(y));
        let j1 = self.p(j.wrapping_add(y).wrapping_add(1));
        let at = |a: i32, dz: i32| self.p(a.wrapping_add(z).wrapping_add(dz));
        let d0 = gradient_dot(at(k, 0), xr, yr, zr);
        let d1 = gradient_dot(at(i1, 0), xr - 1.0, yr, zr);
        let d2 = gradient_dot(at(l, 0), xr, yr - 1.0, zr);
        let d3 = gradient_dot(at(j1, 0), xr - 1.0, yr - 1.0, zr);
        let d4 = gradient_dot(at(k, 1), xr, yr, zr - 1.0);
        let d5 = gradient_dot(at(i1, 1), xr - 1.0, yr, zr - 1.0);
        let d6 = gradient_dot(at(l, 1), xr, yr - 1.0, zr - 1.0);
        let d7 = gradient_dot(at(j1, 1), xr - 1.0, yr - 1.0, zr - 1.0);
        let sx = smoothstep(xr);
        let sy = smoothstep(yr_original);
        let sz = smoothstep(zr);
        lerp(
            sz,
            lerp2(sx, sy, d0, d1, d2, d3),
            lerp2(sx, sy, d4, d5, d6, d7),
        )
    }

    /// Echantillonne un lot de points : `out[n] = noise(xs[n], ys[n], zs[n], ..)`. Un seul
    /// appel pour tout un chunk plutot qu'un par point (R-700).
    ///
    /// # Errors
    ///
    /// [`LengthMismatch`] si les quatre tableaux n'ont pas la meme longueur ; `out` n'est
    /// alors pas touche.
    pub fn noise_batch(
        &self,
        xs: &[f64],
        ys: &[f64],
        zs: &[f64],
        y_scale: f64,
        y_fudge: f64,
        out: &mut [f64],
    ) -> Result<(), LengthMismatch> {
        if xs.len() != ys.len() || xs.len() != zs.len() || xs.len() != out.len() {
            return Err(LengthMismatch);
        }
        for (((x, y), z), slot) in xs.iter().zip(ys).zip(zs).zip(out.iter_mut()) {
            *slot = self.noise(*x, *y, *z, y_scale, y_fudge);
        }
        Ok(())
    }
}

/// Les tableaux d'un lot n'ont pas la meme longueur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LengthMismatch;
