//! Landforms that stand at a place: craters and volcanoes, scattered over
//! the sphere or set down by hand.

use crate::math::{dot, hash, length, noise, normalize, scale, smoothstep, sub, unit, Detail, V};

/// Things scattered over the sphere, at most one to a cell of `cell_m`,
/// their centres about a cell apart. Calls `f` with each one's direction
/// and hash that may reach `p` (`dir` times the radius); one may reach half
/// a cell from its centre and no farther.
pub fn scattered(seed: u64, dir: V, radius_m: f64, cell_m: f64, mut f: impl FnMut(V, u64)) {
    let p = scale(dir, radius_m / cell_m);
    let base = p.map(|c| c.floor() as i64);
    let shell = radius_m / cell_m;
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=1 {
                let c = [base[0] + x, base[1] + y, base[2] + z];
                // No point of the cell is in the shell: nothing to hash.
                let middle = length(c.map(|v| v as f64 + 0.5));
                if (middle - shell).abs() > 1.37 {
                    continue;
                }
                let h = hash(seed, c[0], c[1], c[2]);
                let at: V = std::array::from_fn(|i| c[i] as f64 + unit(h, i as u64));
                // One shell a cell thick, so one to about each cell's area.
                if (length(at) - shell).abs() < 0.5 {
                    f(normalize(at), h);
                }
            }
        }
    }
}

/// A crater's height at `x` radii from its middle, before its age: a bowl
/// with a raised rim and a blanket thrown out to 2.5 radii.
fn crater_profile(x: f64, depth_m: f64, rim_m: f64, complex: f64) -> f64 {
    if x >= 2.5 {
        return 0.0;
    }
    let outside = |x: f64| rim_m * ((1.0 / (x * x * x) - 0.064) / 0.936) * smoothstep(2.5, 1.6, x);
    if x >= 1.0 {
        return outside(x);
    }
    let bowl = -depth_m + (depth_m + rim_m) * x * x;
    if complex <= 0.0 {
        return bowl;
    }
    // A large crater falls in on itself: a flat floor, a stepped wall and a
    // peak in the middle.
    let wall = smoothstep(0.62, 1.0, x);
    let steps = wall + 0.045 * libm::sin(wall * 18.0) * (1.0 - wall) * wall * 4.0;
    let peak = 0.45 * depth_m * smoothstep(0.22, 0.0, x);
    let flat = -depth_m + (depth_m + rim_m) * steps + peak;
    bowl + (flat - bowl) * complex
}

/// How a planet's craters change with size.
#[derive(Clone, Copy, Debug)]
pub struct CraterLaw {
    /// The diameter craters begin to fall in on themselves at, m.
    pub complex_m: f64,
    /// The most any crater is worn down by, 0 to 1.
    pub wear: f64,
}

impl CraterLaw {
    /// Depth from rim-level ground to floor of a new crater, m.
    pub fn depth(&self, diameter_m: f64) -> f64 {
        let simple = 0.2 * diameter_m;
        if diameter_m <= self.complex_m {
            simple
        } else {
            0.2 * self.complex_m * libm::pow(diameter_m / self.complex_m, 0.3)
        }
    }
    /// The height a crater of radius `radius_m` adds `distance_m` from its
    /// middle; `age` from 0 (new) to 1.
    pub fn height(&self, distance_m: f64, radius_m: f64, age: f64) -> f64 {
        let d = 2.0 * radius_m;
        let complex = smoothstep(self.complex_m, 1.6 * self.complex_m, d);
        let kept = 1.0 - self.wear * age;
        crater_profile(distance_m / radius_m, self.depth(d) * 0.8 * kept, self.depth(d) * 0.2 * kept * kept, complex)
    }
}

/// Craters of every size from `largest_m` across down to `smallest_m`, each
/// size half the last and four times as many. `kept` is the share, 0 to 1,
/// of a crater's place that keeps its craters. Returns the height and how
/// much of the place is new ejecta.
#[allow(clippy::too_many_arguments)]
pub fn craters(seed: u64, dir: V, radius_m: f64, law: CraterLaw, largest_m: f64, smallest_m: f64, detail: &mut Detail, kept: impl Fn(V, f64) -> f64) -> (f64, f64) {
    let p = scale(dir, radius_m);
    let (mut height, mut fresh, mut d, mut class) = (0.0, 0.0f64, largest_m, 0u64);
    while d >= smallest_m {
        let w = detail.shown(d);
        if w < 1.0 {
            detail.omitted_m += (1.0 - w) * 3.0 * law.depth(d);
        }
        if w > 0.0 {
            // Reaches 2.5 radii: within half a cell.
            scattered(seed.wrapping_add(class * 6151), dir, radius_m, 2.6 * d, |c, h| {
                let r = 0.5 * d * (0.5 + 0.5 * unit(h, 5));
                let away = sub(p, scale(c, radius_m));
                let far = length(away);
                if far >= 2.5 * r || unit(h, 6) > kept(c, d) {
                    return;
                }
                let age = unit(h, 7);
                // Not quite round.
                let mut lobes = 1.0 + 0.07 * noise(h, scale(away, 1.6 / far.max(1e-6)));
                if d > 700.0 {
                    // Slumps bite into the wall of a large one.
                    lobes += 0.05 * noise(h + 1, scale(away, 4.0 / r)) + 0.03 * noise(h + 2, scale(away, 10.0 / r));
                }
                height += w * law.height(far * lobes, r, age);
                if age < 0.12 {
                    fresh = fresh.max((1.0 - age / 0.12) * smoothstep(2.4, 0.8, far / r) * w);
                }
            });
        }
        d *= 0.5;
        class += 1;
    }
    (height, fresh)
}

/// A volcano set down at a place.
#[derive(Clone, Copy, Debug)]
pub struct Volcano {
    pub centre: V,
    pub radius_m: f64,
    pub height_m: f64,
    pub caldera_m: f64,
    pub caldera_depth_m: f64,
    /// How hollow its flanks are: 1 is a cone, 2 steepens to the top; below
    /// 1 is a shield.
    pub hollow: f64,
    pub seed: u64,
}

impl Volcano {
    /// Its height above the ground it stands on, and how much of the place
    /// is its rock, 0 to 1.
    pub fn at(&self, dir: V, radius_m: f64) -> (f64, f64) {
        let away = scale(sub(dir, self.centre), radius_m);
        let d = length(away);
        if d >= self.radius_m || dot(dir, self.centre) <= 0.0 {
            return (0.0, 0.0);
        }
        let x = d / self.radius_m;
        let flank = |x: f64| self.height_m * libm::pow(1.0 - x, self.hollow) * smoothstep(1.0, 0.9, x);
        let rim = self.caldera_m / self.radius_m;
        let mut h = flank(x.max(rim));
        // Gullies run down the flanks.
        let round = scale(away, 1.0 / d.max(1e-6));
        // They wander, and join on the way down.
        let bend = scale(away, 3.5 / self.radius_m);
        let round = std::array::from_fn(|i| round[i] + 0.22 * noise(self.seed + 2 + i as u64, bend) + 0.05 * noise(self.seed + 5 + i as u64, scale(bend, 5.0)));
        let cut = |k: f64, seed: u64| 1.0 - (2.2 * noise(seed, scale(round, k)).abs()).min(1.0);
        let gully = 0.55 * cut(6.0, self.seed) + 0.3 * cut(15.0, self.seed + 1) + 0.15 * cut(37.0, self.seed + 9);
        h -= 0.30 * self.height_m * gully * (x - rim).max(0.0) * (1.0 - x) * (1.0 - x) * 2.0;
        h -= self.caldera_depth_m * smoothstep(1.0, 0.82, d / self.caldera_m);
        (h, smoothstep(1.0, 0.75, x))
    }
}
