//! A planet as a globe: maps of its colour, slope and height, for where it is
//! seen from too far off to draw its ground.
//!
//! A map has `width` pixels round the planet and half as many from pole to
//! pole: columns run east from 180° west, rows north from the south pole, and
//! a pixel is the ground under its middle, as fine as the pixels are.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::math::{dot, lerp, smoothstep, V};
use crate::sample::{Planet, Terrain, DARK_ROCK, MATERIALS, ROCK};

/// Changes with any change to the code that every planet's ground and globe are
/// made by: [`Planet::fingerprint`] has the planet's own too.
const FINGERPRINT: u64 = {
    const SOURCES: [&[u8]; 9] = [
        include_bytes!("bake.rs"),
        include_bytes!("landform.rs"),
        include_bytes!("lava/drawn.rs"),
        include_bytes!("lava/mod.rs"),
        include_bytes!("lava/route.rs"),
        include_bytes!("math.rs"),
        include_bytes!("recipe.rs"),
        include_bytes!("sample.rs"),
        include_bytes!("volume.rs"),
    ];
    let (mut h, mut i) = (0xcbf2_9ce4_8422_2325u64, 0);
    while i < SOURCES.len() {
        h = fingerprint(h, SOURCES[i]);
        i += 1;
    }
    h
};

/// `h` with a source file taken in: FNV-1a.
pub const fn fingerprint(mut h: u64, source: &[u8]) -> u64 {
    let mut k = 0;
    while k < source.len() {
        h = (h ^ source[k] as u64).wrapping_mul(0x0100_0000_01b3);
        k += 1;
    }
    h
}

/// The cosines of the slopes where bare rock begins to show and where it is
/// all there is.
pub const ROCK_SLOPE: [f64; 2] = [0.86, 0.68];

/// The steeper rock is, the darker: the cosines of the slopes where it begins
/// to darken and where it is darkest, and the share of its colour left there.
pub const ROCK_SHADE: [f64; 3] = [0.84, 0.36, 0.42];

/// How deep the sea's own colour hides its bed, m.
const CLEAR_M: f64 = 120.0;
/// Ground this near the sea's level has some of both in its pixel, m.
const SHORE_M: f64 = 6.0;

impl Planet {
    /// What a kept bake of the planet has to have been made by. A change to
    /// one planet's recipe leaves the others' as they were.
    pub fn fingerprint(&self) -> u64 {
        fingerprint(FINGERPRINT, self.source)
    }
    /// The ground's own colour, linear, from its materials' shares and the
    /// cosine of its slope. The ground's shader mixes the same.
    pub fn colour(&self, material: &[f32; MATERIALS], upright: f64) -> [f32; 3] {
        self.colour_by(material, upright, smoothstep(ROCK_SLOPE[0], ROCK_SLOPE[1], upright))
    }
    /// The same where `steep` of it is bare rock for its slope alone.
    pub(crate) fn colour_by(&self, material: &[f32; MATERIALS], upright: f64, steep: f64) -> [f32; 3] {
        let rock = steep as f32;
        let rock = if self.dark_rock { rock * (1.0 - material[DARK_ROCK]) } else { rock };
        let shade = lerp(1.0, ROCK_SHADE[2], smoothstep(ROCK_SHADE[0], ROCK_SHADE[1], upright)) as f32;
        std::array::from_fn(|c| {
            let ground: f32 = (0..MATERIALS).map(|m| material[m] * self.palette[m][c] * if m == ROCK { shade } else { 1.0 }).sum();
            ground * (1.0 - rock) + self.palette[ROCK][c] * shade * rock
        })
    }
}

/// A linear colour as it is stored and shown.
pub fn srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let c = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * libm::powf(c, 1.0 / 2.4) - 0.055 };
    (c * 255.0 + 0.5) as u8
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlobeMaps {
    pub width: usize,
    /// sRGB; alpha is the share of open sea.
    pub colour: Vec<[u8; 4]>,
    /// How far the ground's normal (the sea's, over the sea) leans east and
    /// north, −1 to 1 as 0 to 255. What is left of it is up.
    pub normal: Vec<[u8; 2]>,
    /// The ground above the radius, m, beneath the sea too.
    pub height: Vec<f32>,
}

/// How many pixels side by side are as wide as one at the equator: near a
/// pole, where they crowd together, only one of them is sampled. A power of
/// two.
fn crowd(latitude_cos: f64, most: usize) -> usize {
    let mut k = 1;
    while k < most && latitude_cos * ((2 * k) as f64) <= 1.0 {
        k *= 2;
    }
    k
}

fn latitude(width: usize, row: usize) -> f64 {
    ((row as f64 + 0.5) / (width / 2) as f64 - 0.5) * std::f64::consts::PI
}

impl GlobeMaps {
    /// The place under a pixel's middle.
    pub fn direction(&self, column: usize, row: usize) -> V {
        place(self.width, column, row)
    }
    /// A pixel's height, and its width at the equator, m.
    pub fn pixel_m(&self, radius_m: f64) -> f64 {
        std::f64::consts::TAU * radius_m / self.width as f64
    }
    /// The ground at a place between pixels, m: `x` from 0 to 1 eastward from
    /// 180° west, `y` from 0 to 1 northward from the south pole.
    pub fn height_at(&self, x: f64, y: f64) -> f64 {
        let (u, v) = (x * self.width as f64 - 0.5, y * (self.width / 2) as f64 - 0.5);
        let (i, j) = (u.floor(), v.floor());
        let at = |a: i64, b: i64| self.height[over_pole(self.width, i as i64 + a, j as i64 + b)] as f64;
        lerp(lerp(at(0, 0), at(1, 0), u - i), lerp(at(0, 1), at(1, 1), u - i), v - j)
    }
}

fn place(width: usize, column: usize, row: usize) -> V {
    let (lat, lon) = (latitude(width, row), ((column as f64 + 0.5) / width as f64 - 0.5) * std::f64::consts::TAU);
    let (s, c) = (libm::sin(lat), libm::cos(lat));
    [c * libm::cos(lon), c * libm::sin(lon), s]
}

/// The index of a pixel that may be past the map's sides, or over a pole.
fn over_pole(width: usize, column: i64, row: i64) -> usize {
    let (w, h) = (width as i64, width as i64 / 2);
    let (column, row) = if row < 0 {
        (column + h, -1 - row)
    } else if row >= h {
        (column + h, 2 * h - 1 - row)
    } else {
        (column, row)
    };
    (row * w + column.rem_euclid(w)) as usize
}

/// `row(j, its pixels)` for every row of a map, on `threads` threads; false,
/// with rows left out, once `stop` says so.
fn rows<T: Send>(out: &mut [T], width: usize, threads: usize, stop: &(dyn Fn() -> bool + Sync), row: impl Fn(usize, &mut [T]) + Sync) -> bool {
    let rows: Vec<Mutex<&mut [T]>> = out.chunks_mut(width).map(Mutex::new).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                if stop() {
                    break;
                }
                let j = next.fetch_add(1, Ordering::Relaxed);
                let Some(r) = rows.get(j) else { break };
                // Never waited for: each number is taken once.
                row(j, &mut r.lock().unwrap_or_else(PoisonError::into_inner));
            });
        }
    });
    !stop()
}

impl Terrain {
    /// The planet's globe, `width` pixels round (even, and at least 8), made
    /// on `threads` threads: the same bits on any number of them.
    pub fn bake(&self, width: usize, threads: usize) -> GlobeMaps {
        // Never stopped, so always made.
        self.bake_unless(width, threads, &|| false).unwrap()
    }

    /// The same, given up (`None`) soon after `stop` first says so, which it
    /// then has to go on saying. Asked often, from every thread.
    pub fn bake_unless(&self, width: usize, threads: usize, stop: &(dyn Fn() -> bool + Sync)) -> Option<GlobeMaps> {
        let width = (width.max(8) / 8) * 8;
        let planet = self.planet();
        let pixel = std::f64::consts::TAU * planet.radius_m / width as f64;

        // The ground: its height, and its materials' shares.
        #[derive(Clone, Copy, Default)]
        struct Ground {
            height: f32,
            material: [u8; MATERIALS],
        }
        let mut ground = vec![Ground::default(); width * (width / 2)];
        let whole = rows(&mut ground, width, threads, stop, |j, row| {
            let step = crowd(libm::cos(latitude(width, j)), width / 8);
            for i in (0..width).step_by(step) {
                let s = self.sample(place(width, i, j), pixel);
                row[i] = Ground { height: s.height_m as f32, material: s.material.map(|w| (w * 255.0 + 0.5) as u8) };
            }
            for i in (0..width).filter(|i| i % step != 0) {
                let (a, t) = (i / step * step, (i % step) as f32 / step as f32);
                let (a, b) = (row[a], row[(a + step) % width]);
                row[i] = Ground { height: a.height + (b.height - a.height) * t, material: std::array::from_fn(|k| (a.material[k] as f32 * (1.0 - t) + b.material[k] as f32 * t + 0.5) as u8) };
            }
        });
        if !whole {
            return None;
        }

        let level = |g: &Ground| if planet.sea.is_some() { (g.height as f64).max(0.0) } else { g.height as f64 };
        let mut maps = vec![([0u8; 4], [0u8; 2]); ground.len()];
        let whole = rows(&mut maps, width, threads, stop, |j, row| {
            let across = libm::cos(latitude(width, j)) * pixel;
            // As far either way as north and south, as near as may be.
            let reach = ((pixel / across).round() as i64).clamp(1, width as i64 / 8);
            for (i, out) in row.iter_mut().enumerate() {
                let at = |a: i64, b: i64| &ground[over_pole(width, i as i64 + a, j as i64 + b)];
                let here = at(0, 0);
                // On a small rough body high ground is wider than the same angle
                // at the radius, and slopes less.
                let wider = if planet.max_relief_m > 0.1 * planet.radius_m { 1.0 + here.height as f64 / planet.radius_m } else { 1.0 };
                let lean = |of: &dyn Fn(&Ground) -> f64| {
                    let east = (of(at(reach, 0)) - of(at(-reach, 0))) / (2.0 * reach as f64 * across * wider);
                    let north = (of(at(0, 1)) - of(at(0, -1))) / (2.0 * pixel * wider);
                    let up = 1.0 / (1.0 + east * east + north * north).sqrt();
                    [-east * up, -north * up, up]
                };
                let bare = lean(&|g| g.height as f64);
                let sum: f32 = here.material.iter().map(|w| *w as f32).sum::<f32>().max(1.0);
                let mut colour = planet.colour(&here.material.map(|w| w as f32 / sum), dot(bare, [0.0, 0.0, 1.0]));
                let mut shown = bare;
                let mut open = 0.0;
                if let Some(sea) = planet.sea {
                    shown = lean(&level);
                    // The shore lies somewhere within the pixel.
                    let deep = -here.height as f64;
                    open = smoothstep(-SHORE_M, SHORE_M, deep) as f32;
                    let clear = libm::exp(-(deep.max(0.0)) / CLEAR_M) as f32;
                    colour = std::array::from_fn(|c| colour[c] * (1.0 - open) + (sea.deep[c] + (sea.shallows[c] - sea.deep[c]) * clear) * open);
                }
                let part = |v: f64| (v * 127.5 + 127.5 + 0.5) as u8;
                *out = ([srgb(colour[0]), srgb(colour[1]), srgb(colour[2]), (open * 255.0 + 0.5) as u8], [part(shown[0]), part(shown[1])]);
            }
        });
        if !whole {
            return None;
        }
        let height = ground.iter().map(|g| g.height).collect();
        drop(ground);
        Some(GlobeMaps { width, colour: maps.iter().map(|m| m.0).collect(), normal: maps.iter().map(|m| m.1).collect(), height })
    }
}
