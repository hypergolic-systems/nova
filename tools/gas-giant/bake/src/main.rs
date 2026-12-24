//! Bakes a gas giant's clouds: `gas-giant-bake <planet.txt> <out dir>`.
//!
//! The clouds are carried by a wind: jets, waves on them and eddies between
//! them. Where a texel's cloud was some time ago says what it is, so shapes are
//! wound up and drawn out as real ones are; each size of detail is carried only
//! as long as it would last.
//!
//! Writes, raw RGBA with 8 bits each and no mips, the first row at the top:
//!   base.raw    six faces of a cube (+X -X +Y -Y +Z -Z): warmth, brightness
//!               and height of small clouds, turbulence, tone
//!   storms.raw  the same of the storms: warmth, tone, height, cover
//!   detail.raw  a tile, streaks along x: streaks, billows, wisps, and how high
//!               heaped cloud stands
mod noise;

use noise::*;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicUsize, Ordering};

const BASE: usize = 2048;
const STORMS: usize = 1024;
const DETAIL: usize = 1024;
const DEG: f64 = PI / 180.0;

struct Storm { at: V, east: V, long: f64, high: f64, tone: f64, warm: f64, turns: f64, wake: f64 }
#[derive(Default)]
struct Planet { jets: Vec<(f64, f64)>, belts: Vec<[f64; 5]>, storms: Vec<Storm> }

fn read(path: &str) -> Planet {
    let mut p = Planet::default();
    for line in std::fs::read_to_string(path).expect(path).lines() {
        let f: Vec<&str> = line.split('#').next().unwrap().split_whitespace().collect();
        let Some(what) = f.first() else { continue };
        let n: Vec<f64> = f[1..].iter().map(|x| x.parse().unwrap_or_else(|_| panic!("{line}"))).collect();
        match *what {
            "jet" => p.jets.push((n[0] * DEG, n[1])),
            "belt" => p.belts.push([n[0] * DEG, n[1], n[2], n[3], n[4] * DEG]),
            "storm" => {
                let (la, lo) = (n[0] * DEG, n[1] * DEG);
                p.storms.push(Storm {
                    at: [la.cos() * lo.cos(), la.sin(), la.cos() * lo.sin()], east: [-lo.sin(), 0.0, lo.cos()],
                    long: n[2] * DEG, high: n[3] * DEG, tone: n[4], warm: n[5], turns: n[6], wake: n[7],
                });
            }
            "storms" => {}
            _ => panic!("{line}"),
        }
    }
    p
}

impl Planet {
    /// -1 to 1: which way the jets blow at a latitude.
    fn wind(&self, lat: f64) -> f64 {
        let i = self.jets.windows(2).position(|w| lat < w[1].0).unwrap_or(self.jets.len() - 2);
        let (a, b) = (self.jets[i], self.jets[i + 1]);
        let t = smooth(a.0, b.0, lat);
        let way = |j: usize, v: f64| if j == 0 || j == self.jets.len() - 1 { 0.0 } else { v.signum() * (0.45 + 0.55 * (v.abs() / 90.0).min(1.0)) };
        way(i, a.1) * (1.0 - t) + way(i + 1, b.1) * t
    }
    /// Tone, turbulence and warmth; its edges `wide` times as wide as said.
    fn belt(&self, lat: f64, wide: f64) -> [f64; 3] {
        let mut r = [self.belts[0][1], self.belts[0][2], self.belts[0][3]];
        for w in self.belts.windows(2) {
            let t = smooth(w[0][0] - 0.5 * wide * w[0][4], w[0][0] + 0.5 * wide * w[0][4], lat);
            for (k, r) in r.iter_mut().enumerate() { *r += (w[1][k + 1] - w[0][k + 1]) * t; }
        }
        r
    }
}

fn latitude(p: V) -> f64 { p[1].clamp(-1.0, 1.0).asin() }

/// Its derivative along the sphere, turned a quarter, is the eddies' wind.
fn stream(planet: &Planet, p: V) -> f64 {
    let lat = latitude(p);
    let rough = planet.belt(lat, 3.0)[1];
    let mut s = 0.0;
    // Eddies, longer than high.
    let q = [p[0], p[1] * 1.7, p[2]];
    for (i, (per, size)) in [(5.5, 0.0052), (12.0, 0.0034), (26.0, 0.0017), (55.0, 0.0007)].into_iter().enumerate() {
        // Stronger here, calm there.
        let gust = smooth(-0.35, 0.45, n3(p, 2.6 + i as f64, 40 + i as u32));
        s += n3(q, per, 10 + i as u32) * size * (0.25 + 1.1 * rough) * (0.35 + 0.9 * gust);
    }
    // Waves along the jets.
    let lon = p[2].atan2(p[0]);
    for (j, &(at, speed)) in planet.jets.iter().enumerate().skip(1) {
        if at > 1.5 { continue; }
        let waves = [0.0, 9.0, 11.0, 14.0, 13.0, 17.0, 16.0, 12.0, 11.0, 15.0, 18.0, 13.0, 14.0, 10.0, 8.0][j.min(14)];
        let near = (-((lat - at) / (2.6 * DEG)).powi(2)).exp();
        if near < 1e-4 { continue; }
        let ring = [at.cos() * lon.cos(), at.sin(), at.cos() * lon.sin()];
        let turn = waves * lon + 2.4 * n3(ring, 2.0, 60 + j as u32) * PI;
        s += near * turn.cos() * 0.0012 * (0.5 + speed.abs() / 90.0) * (0.35 + 1.0 * smooth(-0.3, 0.4, n3(ring, 1.7, 80 + j as u32)));
    }
    // Cyclones round each pole: one on it and a ring of them.
    for (pole, count) in [(1.0, 6usize), (-1.0, 5)] {
        if p[1] * pole < 0.9 { continue; }
        for k in 0..=count {
            let (la, lo) = if k == 0 { (89.2 * DEG, 1.0) } else { ((81.6 + 0.9 * (k as f64 * 2.4).sin()) * DEG, (k as f64 + 0.18 * (k as f64 * 5.1).sin()) * 2.0 * PI / count as f64) };
            let c = [la.cos() * lo.cos(), la.sin() * pole, la.cos() * lo.sin()];
            let away = sub(p, c);
            s += pole * 0.012 * (-dot(away, away) / (2.9 * DEG).powi(2)).exp();
        }
    }
    s
}

fn cube(face: usize, u: f64, v: f64) -> V {
    unit(match face {
        0 => [1.0, -v, -u], 1 => [-1.0, -v, u], 2 => [u, 1.0, v],
        3 => [u, -1.0, -v], 4 => [u, -v, 1.0], _ => [-u, -v, -1.0],
    })
}
fn face(p: V) -> (usize, f64, f64) {
    let a = [p[0].abs(), p[1].abs(), p[2].abs()];
    if a[0] >= a[1] && a[0] >= a[2] {
        if p[0] > 0.0 { (0, -p[2] / a[0], -p[1] / a[0]) } else { (1, p[2] / a[0], -p[1] / a[0]) }
    } else if a[1] >= a[2] {
        if p[1] > 0.0 { (2, p[0] / a[1], p[2] / a[1]) } else { (3, p[0] / a[1], -p[2] / a[1]) }
    } else if p[2] > 0.0 { (4, p[0] / a[2], -p[1] / a[2]) } else { (5, -p[0] / a[2], -p[1] / a[2]) }
}

/// Rows of `width` values made on every core.
fn rows<T: Send + Clone + Default>(width: usize, count: usize, make: impl Fn(usize, &mut [T]) + Sync) -> Vec<T> {
    let mut all = vec![T::default(); width * count];
    let next = AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<&mut [T]>> = all.chunks_mut(width).map(std::sync::Mutex::new).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(12);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(slot) = slots.get(i) else { break };
                make(i, &mut slot.lock().unwrap());
            });
        }
    });
    drop(slots);
    all
}

/// The wind, on a grid over a cube's faces whose edges belong to both.
struct Wind { side: usize, at: Vec<[f32; 3]> }
impl Wind {
    fn new(planet: &Planet, side: usize) -> Wind {
        let at = rows(side + 1, 6 * (side + 1), |row, out: &mut [[f32; 3]]| {
            let (f, j) = (row / (side + 1), row % (side + 1));
            for (i, o) in out.iter_mut().enumerate() {
                let p = cube(f, 2.0 * i as f64 / side as f64 - 1.0, 2.0 * j as f64 / side as f64 - 1.0);
                const E: f64 = 1e-4;
                let mut slope = [0.0; 3];
                for k in 0..3 {
                    let (mut a, mut b) = (p, p);
                    a[k] += E;
                    b[k] -= E;
                    slope[k] = (stream(planet, unit(a)) - stream(planet, unit(b))) / (2.0 * E);
                }
                let lat = latitude(p);
                let east = [-p[2], 0.0, p[0]]; // as long as the circle is wide
                let v = add(cross(p, slope), mul(east, 0.34 * planet.wind(lat)));
                *o = [v[0] as f32, v[1] as f32, v[2] as f32];
            }
        });
        Wind { side, at }
    }
    fn get(&self, p: V) -> V {
        let (f, u, v) = face(p);
        let n = self.side as f64;
        let (x, y) = ((u + 1.0) * 0.5 * n, (v + 1.0) * 0.5 * n);
        let (i, j) = ((x as usize).min(self.side - 1), (y as usize).min(self.side - 1));
        let (a, b) = (x - i as f64, y - j as f64);
        let at = |i: usize, j: usize| self.at[(f * (self.side + 1) + j) * (self.side + 1) + i];
        let (c00, c10, c01, c11) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
        std::array::from_fn(|k| (c00[k] as f64 * (1.0 - a) + c10[k] as f64 * a) * (1.0 - b) + (c01[k] as f64 * (1.0 - a) + c11[k] as f64 * a) * b)
    }
}

/// Each size of detail: how often it comes on a sphere of radius 1, for how
/// much of the time it was carried, and how strong it is.
const SIZES: [(f64, f64, f64); 7] = [(7.0, 1.0, 0.30), (16.0, 0.85, 0.32), (36.0, 0.62, 0.30), (80.0, 0.42, 0.26), (170.0, 0.27, 0.22), (340.0, 0.16, 0.17), (640.0, 0.09, 0.12)];

fn base(planet: &Planet, wind: &Wind, p: V) -> [f64; 4] {
    const STEPS: usize = 72;
    let mut q = p;
    let mut fine = 0.0;
    let mut coarse = 0.0;
    let mut warm = 0.0;
    let dt = 1.0 / STEPS as f64;
    let mut next = SIZES.len();
    for step in 0..=STEPS {
        while next > 0 && SIZES[next - 1].1 <= step as f64 * dt + 1e-9 {
            next -= 1;
            let (per, _, size) = SIZES[next];
            // Clouds lie along the wind from the start.
            let n = n3([q[0], q[1] * 3.4, q[2]], per, 100 + next as u32) * 1.5 * size;
            if next < 3 { coarse += n } else { fine += n }
            if next < 2 { warm += n3([q[0], q[1] * 2.2, q[2]], per * 0.7, 120 + next as u32); }
        }
        if step == STEPS { break; }
        let half = unit(sub(q, mul(wind.get(q), dt * 0.5)));
        q = unit(sub(q, mul(wind.get(half), dt)));
    }
    let lat = latitude(q);
    let here = planet.belt(latitude(p), 2.0);
    // Edges are sharp here and washed out there.
    let [tone, _, warmth] = planet.belt(lat + 0.8 * DEG * coarse, 1.0 + 1.6 * smooth(-0.1, 0.5, n3(q, 3.1, 131)));
    // Thin bands within the belts, that come and go round the planet.
    let thin = [q[0] * 0.8, q[1] * 24.0, q[2] * 0.8];
    let bands = noise(thin, 132, [0; 3]) + 0.6 * noise(mul(thin, 2.3), 133, [0; 3]);
    let rough = here[1];
    [warmth + 0.10 * warm, 0.5 + 0.62 * (fine + 0.45 * coarse) * (0.55 + 0.6 * rough), rough, tone + 0.19 * bands + coarse * (0.13 + 0.12 * rough) + fine * 0.08]
}

fn storms(planet: &Planet, p: V) -> [f64; 4] {
    let mut r = [0.5, 0.5, 0.5, 0.0];
    for (k, s) in planet.storms.iter().enumerate() {
        let seed = 200 + 10 * k as u32;
        if dot(p, s.at) < (s.long * 4.5).min(1.2).cos() { continue; }
        // About its middle, in half lengths.
        let (e, n) = (dot(p, s.east).atan2(dot(p, s.at)) * latitude(s.at).cos() / s.long, (latitude(p) - latitude(s.at)) / s.high);
        let r2 = e * e + n * n;
        let ring = r2.sqrt();
        // Wound up, more toward the middle, and the smaller the shape the
        // less, as in base().
        let wound = |part: f64| {
            let turn = s.turns * part * 2.0 * PI * (-r2 * 1.1).exp() * latitude(s.at).signum();
            let (c, d) = (turn.cos(), turn.sin());
            [e * c - n * d, e * d + n * c]
        };
        let mut rag = 0.0;
        for (i, (per, part, size)) in [(1.3, 0.55, 0.50), (2.8, 0.42, 0.42), (6.0, 0.30, 0.34), (13.0, 0.18, 0.24), (27.0, 0.10, 0.15)].into_iter().enumerate() {
            let q = wound(part);
            // Drawn out round it.
            rag += size * noise([q[0] * per, q[1] * per, 0.3 + i as f64], seed + 20 + i as u32, [0; 3]);
        }
        // Pointed east and west, where the winds part round it.
        let lens = (e.abs().powf(1.7) + n.abs().powf(2.2)).sqrt();
        let edge = lens + 0.13 * rag;
        let mut cover = 1.0 - smooth(0.92, 1.14, edge);
        let heart = 1.0 - smooth(0.62, 0.80, edge + 0.10 * rag);
        // A pale collar about a dark one, and the other way round; broken.
        let rim = (1.0 - heart) * (0.75 + 0.7 * rag).clamp(0.0, 1.0);
        let pale = s.tone > 0.6;
        // Light and dark lie in rings, as thread on a spool.
        let rings = noise([ring * 5.5 + 0.6 * rag, 0.5, 0.5], seed + 9, [0; 3]);
        let mut tone = s.tone + 0.20 * rag + 0.16 * rings + rim * if pale { -0.12 } else { 0.50 * (s.high / (5.0 * DEG)).min(1.0) };
        let mut warm = s.warm + 0.12 * rag + (0.52 - s.warm) * rim;
        let mut height = 0.5 + 0.40 * rag + 0.08 * heart;
        // The wake: broken cloud thrown off to the west, on the side of the
        // equator, thinning out.
        if s.wake > 0.0 && ring > 0.75 {
            let west = -e;
            let side = n * -latitude(s.at).signum();
            let sway = 0.25 * (west * 2.4 + seed as f64).sin();
            let along = smooth(0.2, 1.0, west) * (1.0 - smooth(1.6, 4.0, west));
            let across = 1.0 - smooth(0.15, 0.75, (side - 0.45 - sway).abs());
            let b = noise([e * 2.6 + 0.8 * rag, n * 2.2 + sway * 2.0, 1.5], seed + 3, [0; 3]) + 0.6 * noise([e * 6.0, n * 5.0 + rag, 2.5], seed + 4, [0; 3]);
            let w = along * across * smooth(-0.35, 0.25, b) * s.wake * 0.92;
            if w > cover {
                cover = w;
                tone = 0.40 + 0.75 * b;
                height = 0.5 + 0.55 * b;
                warm = 0.54;
            }
        }
        if cover > r[3] { r = [warm, tone, height, cover]; }
    }
    r
}

/// Domes about scattered middles, `n` by `n` to a tile: the highest at a place.
fn domes(x: f64, y: f64, n: i64, seed: u32) -> f64 {
    let (x, y) = (x * n as f64, y * n as f64);
    let mut high: f64 = 0.0;
    for j in -1..=1 {
        for i in -1..=1 {
            let (a, b) = (x.floor() as i64 + i, y.floor() as i64 + j);
            let any = |k: u32| {
                let mut h = (a.rem_euclid(n) as u32).wrapping_mul(0x9E37_79B1) ^ (b.rem_euclid(n) as u32).wrapping_mul(0x85EB_CA77) ^ (seed + k).wrapping_mul(0xC2B2_AE3D);
                h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
                h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
                (h ^ (h >> 15)) as f64 / u32::MAX as f64
            };
            let (dx, dy) = (a as f64 + any(0) - x, b as f64 + any(1) - y);
            // Some large, some hardly there.
            let size = 0.55 + 0.45 * any(2);
            let dome = size * (1.0 - (dx * dx + dy * dy) / (size * size)).max(0.0).sqrt();
            // Together where they meet, with a soft crease.
            let k = 0.12;
            let t = (0.5 + 0.5 * (dome - high) / k).clamp(0.0, 1.0);
            high = high * (1.0 - t) + dome * t + k * t * (1.0 - t);
        }
    }
    high
}

/// Of a tile: streaks drawn out along x, billows, long wisps, and heaps.
fn detail(u: f64, v: f64) -> [f64; 4] {
    let at = |x: f64, y: f64, nx: i64, ny: i64, seed: u32| noise([x * nx as f64, y * ny as f64, 0.5], seed, [nx, ny, 0]);
    let bend = 0.026 * at(u, v, 2, 3, 300) + 0.008 * at(u, v, 5, 6, 301);
    let slide = 0.05 * at(u, v, 2, 5, 303) + 0.012 * at(u, v, 4, 11, 304);
    let (x, y) = (u + slide, v + bend);
    let (mut streak, mut billow, mut wisp) = (0.0, 0.0, 0.0);
    for (i, k) in [1i64, 2, 4, 8, 16].into_iter().enumerate() {
        let size = 0.62f64.powi(i as i32);
        streak += size * at(x, y, 3 * k, 13 * k, 310 + i as u32);
        // Rounded on top and creased between.
        billow += size * (0.42 - 1.6 * at(x + 0.6 * bend, y + 0.6 * slide, 7 * k, 9 * k, 320 + i as u32).abs());
        wisp += size * at(x + 0.4 * slide, y, 2 * k, 17 * k, 330 + i as u32);
    }
    // Heaps on heaps, pushed about, higher in some places than in others.
    let push = |a: i64, seed: u32| 0.016 * at(u, v, a, a, seed) + 0.006 * at(u, v, 3 * a, 3 * a, seed + 1);
    let (x, y) = (u + push(6, 340), v + push(6, 342));
    let heap = 0.9 * at(u, v, 3, 4, 344) + domes(x, y, 7, 350) + 0.42 * domes(x, y, 17, 351) + 0.19 * domes(x, y, 41, 352) + 0.09 * domes(x, y, 97, 353);
    [streak, billow, wisp, heap]
}

fn byte(x: f64) -> u8 { (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let planet = read(&a[1]);
    let out = |name: &str, texels: Vec<[u8; 4]>| std::fs::write(format!("{}/{name}.raw", a[2]), texels.concat()).unwrap();
    std::fs::create_dir_all(&a[2]).unwrap();
    let only = a.get(3).map(String::as_str);
    let shrink: usize = a.get(4).map_or(1, |s| s.parse().unwrap());
    let start = std::time::Instant::now();
    if only.is_none_or(|o| o == "base") {
        let wind = Wind::new(&planet, 768);
        eprintln!("wind {:.1?}", start.elapsed());
        let side = BASE / shrink;
        out("base", rows(side, 6 * side, |row, o: &mut [[u8; 4]]| {
            for (i, o) in o.iter_mut().enumerate() {
                let mut sum = [0.0; 4];
                for at in [0.25, 0.75] {
                    let (x, y) = (i as f64 + at, (row % side) as f64 + at);
                    let c = base(&planet, &wind, cube(row / side, 2.0 * x / side as f64 - 1.0, 2.0 * y / side as f64 - 1.0));
                    for j in 0..4 { sum[j] += c[j].clamp(0.0, 1.0) * 0.5; }
                }
                *o = sum.map(byte);
            }
        }));
        eprintln!("base {:.1?}", start.elapsed());
    }
    if only.is_none_or(|o| o == "storms") {
        let side = STORMS;
        out("storms", rows(side, 6 * side, |row, o: &mut [[u8; 4]]| {
            for (i, o) in o.iter_mut().enumerate() {
                let c = storms(&planet, cube(row / side, (2 * i + 1) as f64 / side as f64 - 1.0, (2 * (row % side) + 1) as f64 / side as f64 - 1.0));
                *o = c.map(byte);
            }
        }));
        eprintln!("storms {:.1?}", start.elapsed());
    }
    if only.is_none_or(|o| o == "detail") {
        // About a half in the mean, so that from far off it comes to nothing,
        // and each as strong as the others.
        let all = rows(DETAIL, DETAIL, |j, o: &mut [[f64; 4]]| {
            for (i, o) in o.iter_mut().enumerate() { *o = detail((i as f64 + 0.5) / DETAIL as f64, (j as f64 + 0.5) / DETAIL as f64); }
        });
        let count = all.len() as f64;
        let mean: [f64; 4] = std::array::from_fn(|k| all.iter().map(|c| c[k]).sum::<f64>() / count);
        let spread: [f64; 4] = std::array::from_fn(|k| (all.iter().map(|c| (c[k] - mean[k]).powi(2)).sum::<f64>() / count).sqrt());
        out("detail", all.iter().map(|c| {
            let v: [f64; 4] = std::array::from_fn(|k| 0.5 + 0.17 * (c[k] - mean[k]) / spread[k]);
            v.map(byte)
        }).collect());
        eprintln!("detail {:.1?}", start.elapsed());
    }
}
