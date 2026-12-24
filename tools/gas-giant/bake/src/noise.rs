//! Gradient noise in three dimensions, the same on every machine.

pub type V = [f64; 3];

pub fn add(a: V, b: V) -> V { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
pub fn sub(a: V, b: V) -> V { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub fn mul(a: V, s: f64) -> V { [a[0] * s, a[1] * s, a[2] * s] }
pub fn dot(a: V, b: V) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
pub fn cross(a: V, b: V) -> V { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn unit(a: V) -> V { mul(a, 1.0 / dot(a, a).sqrt()) }

pub fn hash(x: i64, y: i64, z: i64, seed: u32) -> u32 {
    let mut h = seed.wrapping_mul(0x9e37_79b1) ^ (x as u32).wrapping_mul(0x85eb_ca77) ^ (y as u32).wrapping_mul(0xc2b2_ae3d) ^ (z as u32).wrapping_mul(0x27d4_eb2f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

fn grad(h: u32, x: f64, y: f64, z: f64) -> f64 {
    let (a, b) = match h % 12 {
        0 => (x, y), 1 => (-x, y), 2 => (x, -y), 3 => (-x, -y),
        4 => (x, z), 5 => (-x, z), 6 => (x, -z), 7 => (-x, -z),
        8 => (y, z), 9 => (-y, z), 10 => (y, -z), _ => (-y, -z),
    };
    a + b
}

fn fade(t: f64) -> f64 { t * t * t * (t * (t * 6.0 - 15.0) + 10.0) }
fn lerp(a: f64, b: f64, t: f64) -> f64 { a + (b - a) * t }

/// About -1 to 1. With `wrap`, it repeats every so many cells.
pub fn noise(p: V, seed: u32, wrap: [i64; 3]) -> f64 {
    let c = [p[0].floor(), p[1].floor(), p[2].floor()];
    let f = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
    let at = |d: [i64; 3]| {
        let mut q = [c[0] as i64 + d[0], c[1] as i64 + d[1], c[2] as i64 + d[2]];
        for i in 0..3 {
            if wrap[i] > 0 { q[i] = q[i].rem_euclid(wrap[i]); }
        }
        grad(hash(q[0], q[1], q[2], seed), f[0] - d[0] as f64, f[1] - d[1] as f64, f[2] - d[2] as f64)
    };
    let (u, v, w) = (fade(f[0]), fade(f[1]), fade(f[2]));
    let row = |y, z| lerp(at([0, y, z]), at([1, y, z]), u);
    lerp(lerp(row(0, 0), row(1, 0), v), lerp(row(0, 1), row(1, 1), v), w)
}

pub fn n3(p: V, per: f64, seed: u32) -> f64 { noise(mul(p, per), seed, [0; 3]) }

pub fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
