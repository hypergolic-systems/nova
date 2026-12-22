//! Noise and the small functions recipes are written with.

pub type V = [f64; 3];

pub fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn length(a: V) -> f64 {
    dot(a, a).sqrt()
}
pub fn normalize(a: V) -> V {
    let l = length(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
/// 0 below `a`, 1 above `b`, smooth between. `a` may exceed `b`.
pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// The direction at a latitude and longitude, degrees.
pub fn direction(lat_deg: f64, lon_deg: f64) -> V {
    let (la, lo) = (lat_deg.to_radians(), lon_deg.to_radians());
    [libm::cos(la) * libm::cos(lo), libm::cos(la) * libm::sin(lo), libm::sin(la)]
}

/// A hash of a lattice point: every bit depends on every input.
pub fn hash(seed: u64, x: i64, y: i64, z: i64) -> u64 {
    let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
    for v in [x, y, z] {
        h = (h ^ v as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 29;
    }
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 32)
}
/// The `i`th number in [0, 1) that `h` stands for.
pub fn unit(h: u64, i: u64) -> f64 {
    (hash(h, i as i64, 0, 0) >> 11) as f64 / (1u64 << 53) as f64
}

fn gradient(h: u64, d: V) -> f64 {
    // The twelve edges of a cube, four of them twice.
    match h & 15 {
        0 | 12 => d[0] + d[1],
        1 | 13 => -d[0] + d[1],
        2 => d[0] - d[1],
        3 => -d[0] - d[1],
        4 => d[0] + d[2],
        5 => -d[0] + d[2],
        6 => d[0] - d[2],
        7 => -d[0] - d[2],
        8 => d[1] + d[2],
        9 | 14 => -d[1] + d[2],
        10 => d[1] - d[2],
        _ => -d[1] - d[2],
    }
}
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Gradient noise: smooth, zero on the lattice, features about one unit
/// across, from −1 to 1.
pub fn noise(seed: u64, p: V) -> f64 {
    let c = [p[0].floor(), p[1].floor(), p[2].floor()];
    let f = sub(p, c);
    let i = [c[0] as i64, c[1] as i64, c[2] as i64];
    let (u, v, w) = (fade(f[0]), fade(f[1]), fade(f[2]));
    let at = |x: i64, y: i64, z: i64| gradient(hash(seed, i[0] + x, i[1] + y, i[2] + z), [f[0] - x as f64, f[1] - y as f64, f[2] - z as f64]);
    let plane = |z: i64| lerp(lerp(at(0, 0, z), at(1, 0, z), u), lerp(at(0, 1, z), at(1, 1, z), u), v);
    (lerp(plane(0), plane(1), w) * 0.96).clamp(-1.0, 1.0)
}

/// How finely the ground is being looked at, and what that leaves out.
///
/// A feature smaller than twice the spacing cannot be drawn and would
/// alias, so an octave fades out as its wavelength nears that; `omitted_m`
/// adds up the most each could have changed the height by. A recipe that
/// scales what these functions return by more than one must scale
/// `omitted_m` with it, and must not feed a faded value to anything steeper
/// than one to one.
#[derive(Clone, Copy, Debug)]
pub struct Detail {
    pub spacing_m: f64,
    pub omitted_m: f64,
}

impl Detail {
    pub fn new(spacing_m: f64) -> Detail {
        Detail { spacing_m, omitted_m: 0.0 }
    }
    /// How much of a feature of this wavelength is drawn, 0 to 1.
    pub fn shown(&self, wavelength_m: f64) -> f64 {
        smoothstep(2.0, 4.0, wavelength_m / self.spacing_m.max(1e-9))
    }
    /// A sum of octaves from `wavelength_m` down, each `gain` the height of
    /// the last and half its size, within ±`amplitude_m`·Σgainⁱ. `shape`
    /// makes each octave's noise into its height, both from −1 to 1.
    pub fn octaves(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64, shape: impl Fn(f64) -> f64) -> f64 {
        let (mut sum, mut l, mut a) = (0.0, wavelength_m, amplitude_m);
        for i in 0..octaves {
            let w = self.shown(l);
            self.omitted_m += a * (1.0 - w);
            if w > 0.0 {
                sum += a * w * shape(noise(seed.wrapping_add(i as u64 * 7919), scale(p, 1.0 / l)));
            }
            l *= 0.5;
            a *= gain;
        }
        sum
    }
    pub fn fbm(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64) -> f64 {
        self.octaves(seed, p, wavelength_m, amplitude_m, octaves, gain, |n| n)
    }
    /// Sharp crests and round valleys.
    pub fn ridged(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32, gain: f64) -> f64 {
        self.octaves(seed, p, wavelength_m, amplitude_m, octaves, gain, |n| 1.0 - 2.0 * n.abs())
    }
    /// Mountains: sharp crests whose spurs are rough and whose valleys are
    /// smooth, each octave weighed by the one above it. From 0 to about
    /// 2·`amplitude_m`. (An octave that has a finer one below it shown is
    /// itself wholly shown, so the weights are the finest ground's.)
    pub fn crests(&mut self, seed: u64, p: V, wavelength_m: f64, amplitude_m: f64, octaves: u32) -> f64 {
        let (mut sum, mut l, mut a, mut weight) = (0.0, wavelength_m, amplitude_m, 1.0);
        for i in 0..octaves {
            let w = self.shown(l);
            self.omitted_m += a * (1.0 - w);
            if w > 0.0 {
                let n = 1.0 - noise(seed.wrapping_add(i as u64 * 7919), scale(p, 1.0 / l)).abs();
                let n = n * n * weight;
                sum += a * w * n;
                weight = (n * 1.8).min(1.0);
            }
            l *= 0.5;
            a *= 0.5;
        }
        sum
    }
    /// `h` pressed into beds `step_m` thick, `hard` from 0 to 1 as steep
    /// between them as `1 + hard` times what it was.
    pub fn strata(&mut self, h: f64, step_m: f64, hard: f64) -> f64 {
        self.omitted_m *= 1.0 + hard;
        let t = std::f64::consts::TAU;
        h - hard * step_m / t * libm::sin(h / step_m * t)
    }
}

/// Noise at full detail whatever the spacing, from −1 to 1: for masks and
/// warps, which decide where things are.
pub fn mask(seed: u64, p: V, wavelength_m: f64, octaves: u32) -> f64 {
    let (mut sum, mut k, mut a, mut total) = (0.0, 1.0 / wavelength_m, 1.0, 0.0);
    for i in 0..octaves {
        sum += a * noise(seed.wrapping_add(i as u64 * 104_729), scale(p, k));
        total += a;
        k *= 2.0;
        a *= 0.5;
    }
    sum / total
}
/// `p` moved by up to about `reach_m`, smoothly.
pub fn warp(seed: u64, p: V, wavelength_m: f64, reach_m: f64, octaves: u32) -> V {
    add(p, [0, 1, 2].map(|i| reach_m * mask(seed.wrapping_add(i * 15_485_863), p, wavelength_m, octaves)))
}
