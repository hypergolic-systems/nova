//! Seas, highlands and islands laid out by hand: outlines drawn on the globe
//! as with a broad brush, for a planet whose landmarks must lie where a player
//! knows them. For the recipes of Eve and Laythe, whose `source` has this file
//! in it: a change here is a change to both.

use crate::math::{add, direction, dot, noise_field, normalize, scale, sub, Field, Warped, V};

/// One stroke: from a place to another, so wide at either end.
#[derive(Clone, Copy, Debug)]
struct Stroke {
    from: V,
    along: V,
    /// 1 / its length squared.
    per: f64,
    middle: V,
    wide_m: (f64, f64),
}
impl Stroke {
    /// Metres inside its outline, below 0 outside, and how far along it.
    fn inside(&self, dir: V, r: f64) -> (Field, Field) {
        let along = Field { v: dot(sub(dir, self.from), self.along) * self.per, g: scale(self.along, self.per / r) };
        // A stroke is straight, and the planet bulges over it.
        let off = scale(sub(dir, normalize(add(self.from, scale(self.along, along.v.clamp(0.0, 1.0))))), r);
        // Rounded over its middle line.
        let d = (dot(off, off) + ROUND_M * ROUND_M).sqrt();
        let wide = along.step(0.0, 1.0) * (self.wide_m.1 - self.wide_m.0) + self.wide_m.0;
        (wide - Field { v: d - ROUND_M, g: scale(off, 1.0 / d) }, along)
    }
}

/// How round a stroke is over its middle line, m.
const ROUND_M: f64 = 800.0;

/// Any number of lines, each through places (latitude, longitude, half its
/// width there in km).
#[derive(Clone, Debug)]
pub struct Strokes(Vec<Stroke>);
impl Strokes {
    pub fn new(lines: &[&[(f64, f64, f64)]]) -> Strokes {
        // One place alone is a round spot.
        let ends = lines.iter().flat_map(|l| if l.len() == 1 { vec![(l[0], (l[0].0, l[0].1 + 0.01, l[0].2))] } else { l.windows(2).map(|w| (w[0], w[1])).collect() });
        Strokes(
            ends.map(|(a, b)| {
                let (from, to) = (direction(a.0, a.1), direction(b.0, b.1));
                let along = sub(to, from);
                Stroke { from, along, per: 1.0 / dot(along, along), middle: normalize(add(from, to)), wide_m: (a.2 * 1_000.0, b.2 * 1_000.0) }
            })
            .collect(),
        )
    }
    /// Metres inside the outline of them all, below 0 outside, and from
    /// `far_m` outside no less; they run into each other over `join_m`.
    /// Continuous, and its slope too. The nearer `far_m`, the fewer strokes
    /// need a look.
    pub fn inside(&self, dir: V, r: f64, join_m: f64, far_m: f64) -> Field {
        self.0.iter().fold(Field::flat(-far_m), |sum, s| {
            // Farther than this it cannot tell.
            let near = s.wide_m.0.max(s.wide_m.1) + ROUND_M - sum.v + join_m;
            // (Half as long, and a little for its bend.)
            let (middle, reach) = (sub(dir, s.middle), near / r + 0.55 / s.per.sqrt());
            if reach > 0.0 && dot(middle, middle) < reach * reach { sum.over(s.inside(dir, r).0, join_m) } else { sum }
        })
    }
}

/// A belt of folded ground: ridges side by side along it.
#[derive(Clone, Copy, Debug)]
pub struct Belt {
    stroke: Stroke,
    way: V,
    pub height_m: f64,
    seed: u64,
}
impl Belt {
    /// From one place to another (latitude, longitude, half its width in km).
    pub fn new(from: (f64, f64, f64), to: (f64, f64, f64), height_m: f64, seed: u64) -> Belt {
        let stroke = Strokes::new(&[&[from, to]]).0[0];
        Belt { stroke, way: scale(stroke.along, stroke.per.sqrt()), height_m, seed }
    }
    /// How far it lifts the ground, how fast that slope turns
    /// ([`crate::math::Detail::erode`]), and how much of a place is its own.
    /// `at` is `p` as a warp has moved it, which bends the belt; `bent`
    /// wanders by up to about 1.
    pub fn up(&self, at: &Warped, r: f64, bent: Field) -> Option<(Field, f64, f64)> {
        let p = at.at;
        let wide = self.stroke.wide_m.0.max(self.stroke.wide_m.1);
        // (Half as long, and a little for its bend.)
        let (middle, reach) = (sub(scale(p, 1.0 / r), self.stroke.middle), 2.2 * wide / r + 0.6 / self.stroke.per.sqrt());
        if dot(middle, middle) > reach * reach {
            return None;
        }
        let (inside, along) = self.stroke.inside(normalize(p), r);
        if inside.v < -1.0 * wide {
            return None;
        }
        let (inside, along) = (at.back(inside), at.back(along));
        // It rises out of the ground toward its middle, and dies out at both
        // ends.
        let ends = along.step(-0.05, 0.22) * along.step(1.05, 0.78);
        let share = (inside + bent * (0.95 * wide)).step(-0.05 * wide, 1.0 * wide) * ends;
        if share.v <= 0.0 {
            return None;
        }
        let ((a, bend_a), (b, bend_b)) = (folds(self.seed, p, self.way, 0.80, 0.40 * wide), folds(self.seed + 1, p, self.way, 0.72, 0.17 * wide));
        let (a, b) = (at.back(a), at.back(b));
        let up = share * (a * 0.70 + b * a * 0.38 + 0.16) * self.height_m;
        Some((up, self.height_m * share.v * (0.70 * bend_a + 0.38 * bend_b) + 6.0 * self.height_m * share.v / (wide * wide), share.v))
    }
}

/// Ridges along `way` (unit), `wavelength_m` apart and longer the nearer
/// `drawn` is to 1: from 0 to about 1, and about how fast their slope turns,
/// per metre.
pub fn folds(seed: u64, p: V, way: V, drawn: f64, wavelength_m: f64) -> (Field, f64) {
    let k = 1.0 / wavelength_m;
    let squeezed = |v: V| sub(v, scale(way, drawn * dot(v, way)));
    let n = noise_field(seed, scale(squeezed(p), k));
    let round = (n.v * n.v + 0.05 * 0.05).sqrt();
    let rise2 = dot(n.g, n.g);
    let bend = 2.0 * k * k * (rise2 * 0.3 / (n.v * n.v + 0.09) + 3.0 * round);
    let ridge = Field { v: 1.05 - round, g: scale(squeezed(n.g), -k * n.v / round) };
    (ridge * ridge, bend)
}
