//! What a planet's recipe is made with, whichever planet: the wide part and
//! the fine ([`land!`], [`surfaces`]), what the ground is made of ([`Cover`],
//! [`Frayed`]), and landforms more than one planet may have. Those that stand
//! at a place are in [`crate::landform`], noise and gullies in [`crate::math`].
//!
//! A planet's own recipe is a file of its own in `planets/`. All of them share
//! this file: a change here that moves anybody's ground is a change to every
//! planet.

use crate::landform::CraterLaw;
use crate::math::{dot, length, lerp, mask, noise, scale, smoothstep, sub, warp, Detail, Field, V};
use crate::relief::Grid;
use crate::sample::{Planet, Surface};

pub use crate::planets::duna::{duna, duna_craters};
pub use crate::planets::kerbin::{kerbin, KSC_HEIGHT_M, KSC_LATITUDE, KSC_LONGITUDE};
pub use crate::planets::mun::{mun, mun_before, mun_craters_round, mun_since};
pub use crate::planets::{all, by_name};

/// The part of a recipe that is wide: a shape with its slope, and numbers that
/// change about as slowly. It is most of the work, and what a relief makes
/// only here and there and fills in between ([`surfaces`]).
macro_rules! land {
    ($(#[$doc:meta])* $name:ident { $($field:ident),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy)]
        struct $name { shape: $crate::math::Field, $($field: f64),* }
        impl $crate::recipe::Land for $name {
            fn between(of: [&Self; 4], w: [f64; 4], height_m: f64) -> Self {
                let mix = |f: &dyn Fn(&Self) -> f64| w[0] * f(of[0]) + w[1] * f(of[1]) + w[2] * f(of[2]) + w[3] * f(of[3]);
                $name { shape: $crate::math::Field { v: height_m, g: [0, 1, 2].map(|k| mix(&|l| l.shape.g[k])) }, $($field: mix(&|l| l.$field)),* }
            }
            fn height_m(&self) -> f64 {
                self.shape.v
            }
        }
    };
}
pub(crate) use land;
pub(crate) trait Land: Copy {
    /// Between four, by their weights, `height_m` high.
    fn between(of: [&Self; 4], w: [f64; 4], height_m: f64) -> Self;
    fn height_m(&self) -> f64;
}

/// The ground at every place of a grid, and what each leaves out, m: what a
/// planet's `surface` gives there but for the wide part, which is worked out
/// at every `every`th place and is a smooth curve between those.
pub(crate) fn surfaces<L: Land>(planet: &Planet, grid: &Grid, land: fn(&Planet, V, &mut Detail) -> L, ground: fn(&Planet, V, &L, &mut Detail) -> Surface) -> Vec<(Surface, f64)> {
    let every = grid.every.max(1);
    // One before the grid, and two after its last.
    let n = (grid.side - 1) / every + 4;
    let wide: Vec<(L, f64)> = (0..n * n)
        .map(|k| {
            let at = |i: usize| (i as f64 - 1.0) * every as f64;
            let mut detail = Detail::new(grid.spacing_m);
            let l = land(planet, grid.direction(at(k % n), at(k / n)), &mut detail);
            (l, detail.omitted_m)
        })
        .collect();
    // The curve through four points a step apart, from the second to the third.
    let curve = |t: f64| [((2.0 - t) * t - 1.0) * t, (3.0 * t - 5.0) * t * t + 2.0, ((4.0 - 3.0 * t) * t + 1.0) * t, (t - 1.0) * t * t].map(|w| 0.5 * w);
    let curves: Vec<[f64; 4]> = (0..every).map(|i| curve(i as f64 / every as f64)).collect();
    let mut out = Vec::with_capacity(grid.side * grid.side);
    for j in 0..grid.side {
        for i in 0..grid.side {
            let (x, y) = (i / every, j / every);
            let (u, v) = (i % every, j % every);
            let at = |a: usize, b: usize| &wide[(y + b) * n + x + a];
            let four = [at(1, 1), at(2, 1), at(1, 2), at(2, 2)];
            let (fx, fy) = (u as f64 / every as f64, v as f64 / every as f64);
            let w = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
            let height_m = (0..4).map(|b| curves[v][b] * (0..4).map(|a| curves[u][a] * at(a, b).0.height_m()).sum::<f64>()).sum();
            let l = L::between(four.map(|l| &l.0), w, height_m);
            let mut detail = Detail::new(grid.spacing_m);
            detail.omitted_m = (0..4).map(|k| w[k] * four[k].1).sum();
            let s = ground(planet, grid.direction(i as f64, j as f64), &l, &mut detail);
            out.push((s, detail.omitted_m));
        }
    }
    out
}

/// What the ground is made of, laid down from the bottom up. The shares
/// always come to 1.
pub(crate) struct Cover([f64; 8]);
impl Cover {
    pub fn of(material: usize) -> Cover {
        let mut m = [0.0; 8];
        m[material] = 1.0;
        Cover(m)
    }
    /// Lays `material` over `share` of what is there.
    pub fn lay(mut self, material: usize, share: f64) -> Cover {
        let share = share.clamp(0.0, 1.0);
        self.0 = self.0.map(|m| m * (1.0 - share));
        self.0[material] += share;
        self
    }
    pub fn weights(self) -> [f32; 8] {
        self.0.map(|m| m as f32)
    }
}

/// How the edges run between one ground and the next.
///
/// A share that goes slowly from none to all is a wash of one colour into
/// another. From afar that is what it comes to; seen near enough, there is one
/// or the other, in patches with ragged edges, more of them the greater the
/// share.
#[derive(Clone, Copy)]
pub(crate) struct Frayed {
    /// From about −1 to 1.
    pub by: f64,
    /// How much of it can be seen at this spacing, 0 to 1.
    pub shown: f64,
}
impl Frayed {
    pub fn at(seed: u64, p: V, wavelength_m: f64, detail: &Detail) -> Frayed {
        let (mut by, mut l, mut a) = (0.0, wavelength_m, 0.85);
        for i in 0..6 {
            let w = detail.shown(l);
            if w <= 0.0 {
                break;
            }
            by += a * w * noise(seed + 7919 * i, scale(p, 1.0 / l));
            l *= 0.42;
            a *= 0.80;
        }
        // Slowly, or the first patches to show it stand out from the rest.
        Frayed { by, shown: smoothstep(2.0, 8.0, wavelength_m / detail.spacing_m) }
    }
    /// `share` (0 to 1) with an edge, frayed as `much` of its width. None
    /// stays none and all stays all.
    pub fn edge(&self, share: f64, much: f64) -> f64 {
        if self.shown <= 0.0 || share <= 0.0 || share >= 1.0 {
            return share;
        }
        let ragged = share + much * 3.4 * share * (1.0 - share) * self.by;
        lerp(share, smoothstep(0.42, 0.58, ragged), self.shown)
    }
}

/// Broken rock on steep ground, up to `amplitude_m` in its widest blocks.
/// `finest` is how steep the finest ground may be here
/// ([`Detail::steepest`]).
pub(crate) fn broken_where_steep(seed: u64, p: V, amplitude_m: f64, steep: f64, finest: f64, detail: &mut Detail) -> f64 {
    let bare = |steep: f64| smoothstep(0.35, 0.8, steep);
    if finest > steep {
        detail.omitted_m += bare(finest) * amplitude_m / (1.0 - 0.56);
    }
    if bare(steep) > 0.0 { bare(steep) * detail.broken(seed, p, 78.0, amplitude_m, 5, 0.56) } else { 0.0 }
}

/// Which way the wind that makes dunes blows, on every planet: as long as 1.
pub(crate) const DUNE_WIND: V = [0.83, 0.31, 0.46];
/// Dunes: crests across the wind, long and gentle upwind, at the angle sand
/// lies at down it. From 0 to `tall_m`.
pub(crate) fn dunes(seed: u64, p: V, length_m: f64, tall_m: f64, detail: &mut Detail) -> f64 {
    let w = detail.shown(length_m * 0.5);
    detail.omitted_m += tall_m * (1.0 - w);
    if w <= 0.0 {
        return 0.0;
    }
    // Crests bend, end, and start again beside where the last one ended.
    let bent = warp(seed, p, length_m * 5.0, length_m * 0.9, 2);
    let phase = dot(bent, DUNE_WIND) / length_m;
    let row = phase.floor();
    let t = phase - row;
    const BRINK: f64 = 0.80;
    let crest = if t < BRINK { let u = t / BRINK; u * u * (1.6 - 0.6 * u) } else { 1.0 - smoothstep(BRINK, 1.0, t) };
    // The crest line sinks and rises along its length, so rows break up into
    // crescents, their horns downwind.
    let along = noise(seed + 9, scale(p, 1.0 / (length_m * 2.6)));
    w * tall_m * crest.min(1.0) * (0.35 + 0.65 * smoothstep(-0.35, 0.3, along))
}

/// A young crater whose rays still show.
pub(crate) struct Rayed {
    /// How high it stands. None where the crater itself does not reach.
    pub up: Option<Field>,
    /// How much of a place is what it threw out: all of it round the rim, and
    /// along the rays.
    pub bright: f64,
    /// How much of a place is the crater, 0 to 1.
    pub near: f64,
}
/// A crater of `radius_m` in direction `centre` as it is in direction `dir`,
/// with rays. None where nothing of it reaches, 14 radii out.
pub(crate) fn rayed(seed: u64, dir: V, planet_m: f64, centre: V, radius_m: f64, law: CraterLaw) -> Option<Rayed> {
    let (p, r, radius) = (scale(dir, planet_m), planet_m, radius_m);
    if dot(dir, centre) < 1.0 - 98.0 * (radius / r) * (radius / r) {
        return None;
    }
    let away = scale(sub(dir, centre), r);
    let d = length(away);
    if d > radius * 14.0 {
        return None;
    }
    let up = (d < radius * 2.7).then(|| law.at(p, centre, r, radius, 0.0, seed * 7919).0);
    // Rays: narrow, of all lengths, and patchy along them.
    let round = scale(away, 1.0 / d.max(1e-6));
    let ray = |k: u64, fine: f64, least: f64| smoothstep(least, least + 0.45, noise(seed + k, scale(round, fine)));
    let x = d / radius;
    let reach = 8.0 + 6.0 * noise(seed + 52, scale(round, 3.7));
    let patchy = 0.75 + 0.5 * mask(seed + 53, p, 1.3 * radius, 3);
    let spoke = (ray(50, 9.0, 0.10) + 0.7 * ray(51, 15.0, 0.12)).min(1.0) * patchy * smoothstep(reach, 0.25 * reach, x);
    Some(Rayed { up, bright: smoothstep(3.2, 0.9, x).max(0.8 * spoke), near: smoothstep(2.5, 2.0, x) })
}

/// Troughs that spiral in to the poles, as wind cuts them in an ice cap: 1 in
/// the middle of one, 0 between them. Two arms, `rows` of them from a pole to
/// the equator, wandering. They die out at the pole, where a spiral has no
/// place.
pub(crate) fn spiral_troughs(seed: u64, dir: V, p: V, rows: f64) -> f64 {
    let out = libm::sqrt(dir[0] * dir[0] + dir[1] * dir[1]);
    let turn = libm::atan2(dir[1], dir[0]) / std::f64::consts::TAU;
    let phase = turn * 2.0 + out * rows + 1.3 * mask(seed, p, 60_000.0, 4);
    smoothstep(0.30, 0.0, (phase - phase.floor() - 0.5).abs()) * smoothstep(0.02, 0.07, out)
}
