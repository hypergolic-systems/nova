//! Lines across a planet: those of straight legs with a width, for canyons,
//! troughs and grooves, and the rays a blow threw out. For recipes that put `path.rs` in their `source` too, so that
//! their globes are made again when this changes.

use crate::landform::away_from;
use crate::math::{add, direction, dot, length, noise, normalize, scale, smoothstep, sub, Field, V};

struct Leg {
    from: V,
    along: V,
    per: f64,
    /// Half its width where it begins, and how much more where it ends, m.
    wide_m: f64,
    wider_m: f64,
}
pub(crate) struct Path {
    legs: Vec<Leg>,
    middle: V,
    /// Nothing of it is farther from its middle than this, as a share of the
    /// radius, but for its width.
    long: f64,
    widest_m: f64,
}
impl Path {
    /// Through these places: latitude, longitude, half its width there in km.
    pub fn new(places: &[(f64, f64, f64)]) -> Path {
        let at: Vec<V> = places.iter().map(|p| direction(p.0, p.1)).collect();
        let middle = normalize(at.iter().fold([0.0; 3], |sum, d| add(sum, *d)));
        let legs = (1..at.len())
            .map(|i| {
                let along = sub(at[i], at[i - 1]);
                Leg { from: at[i - 1], along, per: 1.0 / dot(along, along), wide_m: 1e3 * places[i - 1].2, wider_m: 1e3 * (places[i].2 - places[i - 1].2) }
            })
            .collect();
        Path { legs, middle, long: at.iter().map(|d| length(sub(*d, middle))).fold(0.0, f64::max), widest_m: 1e3 * places.iter().map(|p| p.2).fold(0.0, f64::max) }
    }
    /// Metres inside its outline at `p`, below 0 outside; its slope has no
    /// crease, also where legs meet, which are joined over `join_m`. None
    /// where it is farther off than `reach_m`.
    pub fn inside(&self, p: V, r: f64, join_m: f64, reach_m: f64) -> Option<Field> {
        // The joins fill a crease by a quarter of their width at most.
        if away_from(p, self.middle, r).v > self.long * r + self.widest_m + join_m + reach_m {
            return None;
        }
        let q = scale(p, 1.0 / r);
        let mut inside = Field::flat(-1e6);
        for leg in &self.legs {
            let t = dot(sub(q, leg.from), leg.along) * leg.per;
            let off = sub(q, add(leg.from, scale(leg.along, t.clamp(0.0, 1.0))));
            // Rounded over its middle line.
            let round_m = 0.35 * join_m;
            let d = (dot(off, off) * r * r + round_m * round_m).sqrt();
            let away = Field { v: d - round_m, g: scale(off, r / d) };
            let wide = Field { v: t, g: scale(leg.along, leg.per / r) }.step(0.0, 1.0) * leg.wider_m + leg.wide_m;
            inside = inside.over(wide - away, join_m);
        }
        Some(inside)
    }
}

/// Long thin rays from a blow at `centre`, out to `reach_m` at most: how much
/// of what it threw out lies at `dir`, 0 to 1. A colour only.
pub(crate) fn far_rays(seed: u64, dir: V, r: f64, centre: V, reach_m: f64) -> f64 {
    let away = scale(sub(dir, centre), r);
    let d = length(away);
    if d > reach_m || d < 1.0 {
        return 0.0;
    }
    let round = scale(away, 1.0 / d);
    let long = 0.70 + 0.45 * noise(seed, scale(round, 4.1));
    let x = d / (reach_m * long.min(1.0));
    if x >= 1.0 {
        return 0.0;
    }
    // They widen less than a wedge would, and are broken along their way.
    let thin = 0.12 + 0.22 * x;
    let ray = |k: u64, fine: f64| smoothstep(thin, thin + 0.30, noise(seed + k, scale(round, fine)));
    let broken = 0.55 + 0.75 * noise(seed + 3, scale(away, 1.0 / 14_000.0));
    (ray(1, 7.0).max(0.7 * ray(2, 13.0)) * broken * smoothstep(1.0, 0.35, x)).clamp(0.0, 1.0)
}
