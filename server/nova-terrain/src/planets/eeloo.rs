//! Eeloo: a small white world far out, cracked to its brown inside.
//!
//! Its shell of old grey ice froze through long ago, swelled and split in
//! straight lines from corner to corner, and canyons opened along them, down
//! to brown ground. Only one place still moves: a deep
//! basin full of soft bright ice that turns over in slow cells, as Pluto's
//! Sputnik Planitia, with broken mountains adrift along its western shore.
//! The highlands are its oldest ground, tarred dark red by the Sun, their
//! summits white with frost. Near the poles the ice has wasted away into rows
//! of blades. One wide mound with a pit in it, in the south, is a volcano
//! that ran with ice.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, piece, CraterLaw, Craters, Volcano};
use crate::math::{add, bent_ranges, direction, dot, length, lerp, mask, mask_field, scale, sin_turns, smoothstep, sub, unit, warp, warp_field, Detail, Field, V};
use crate::recipe::{broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn eeloo() -> Planet {
    Planet {
        name: "Eeloo",
        radius_m: 210_000.0,
        max_level: 13,
        sea: None,
        air: None,
        seed: 0x4545_4c4f,
        max_relief_m: 9_000.0,
        dark_rock: false,
        zones: &["Old Ice", "Canyons", "Soft Ice", "Drifted Mountains", "Tarred Hills", "Brown Hollows", "Bladed Ice", "Polar Frost", "Ice Volcano"],
        palette: [
            // Old ice, brown floors, bright soft ice, tan, bare ice on steep
            // ground, tar, blue ice, dirty ice.
            [0.300, 0.305, 0.295],
            [0.130, 0.088, 0.055],
            [0.680, 0.640, 0.560],
            [0.250, 0.200, 0.145],
            [0.215, 0.205, 0.190],
            [0.085, 0.046, 0.030],
            [0.270, 0.315, 0.335],
            [0.330, 0.285, 0.225],
        ],
        surface: eeloo_surface,
        surfaces: |planet, grid| surfaces(planet, grid, eeloo_land, eeloo_ground),
        source: include_bytes!("eeloo.rs"),
    }
}

/// The great cracks, about where stock has them: from and to (latitude,
/// longitude), and half their width, km.
const CRACKS: [(f64, f64, f64, f64, f64); 59] = [
    // Round the northern highlands.
    (68.0, 15.0, 46.0, -15.5, 4.6),
    (46.0, -15.5, 29.5, -7.0, 5.0),
    (29.5, -7.0, 28.0, -19.0, 4.0),
    (29.5, -7.0, 17.0, 3.0, 2.2),
    (17.0, 3.0, -12.0, 11.6, 2.4),
    (-12.0, 11.6, -17.5, 37.0, 5.0),
    (-17.5, 37.0, -19.7, 56.6, 4.6),
    (-19.7, 56.6, 11.0, 56.0, 3.4),
    (11.0, 56.0, 31.0, 61.5, 3.0),
    (-17.5, 37.0, 7.0, 52.0, 4.4),
    (7.0, 52.0, 31.0, 61.5, 4.6),
    (31.0, 61.5, 32.7, 69.6, 3.0),
    (31.0, 61.5, 47.0, 54.5, 6.0),
    (47.0, 54.5, 54.0, 33.5, 4.8),
    (54.0, 33.5, 60.0, 31.0, 2.4),
    (54.0, 33.5, 31.0, 45.0, 3.6),
    (31.0, 45.0, 47.0, 54.5, 2.6),
    (31.0, 45.0, 11.0, 56.0, 2.0),
    (-12.0, 11.6, -27.0, 15.5, 3.4),
    (-21.0, 45.0, -31.0, 48.5, 4.8),
    // The western net, and the longest of all through the south of it.
    (58.0, -180.0, 44.0, -162.0, 4.8),
    (44.0, -162.0, 25.0, -145.5, 5.2),
    (25.0, -145.5, 14.4, -138.0, 5.6),
    (14.4, -138.0, -5.0, -142.0, 4.0),
    (25.0, -145.5, -5.0, -142.0, 2.6),
    (-5.0, -142.0, -28.0, -142.0, 2.4),
    (-28.0, -142.0, -30.6, -118.5, 3.4),
    (-28.0, -142.0, -36.6, -146.6, 1.8),
    (-36.6, -146.6, -56.6, -141.0, 2.6),
    (-36.6, -146.6, -31.0, -180.0, 1.8),
    (-56.6, 180.0, -56.6, -141.0, 3.8),
    (-56.6, -141.0, -30.6, -118.5, 5.2),
    (-30.6, -118.5, -33.7, -92.0, 5.0),
    (-33.7, -92.0, -12.0, -60.5, 7.0),
    (-12.0, -60.5, 11.0, -55.0, 5.6),
    (11.0, -55.0, 7.0, -44.0, 3.8),
    (-12.0, -60.5, -17.0, -39.0, 5.0),
    (-17.0, -39.0, -22.0, -23.5, 2.2),
    (44.0, -162.0, 49.6, -166.0, 3.0),
    (49.6, -166.0, 54.0, -129.0, 3.6),
    (54.0, -129.0, 47.0, -124.0, 2.6),
    (47.0, -124.0, 25.0, -145.5, 2.0),
    (44.0, -162.0, 27.0, -180.0, 2.2),
    (14.4, -138.0, 28.5, -108.0, 2.4),
    (28.5, -108.0, 35.5, -90.0, 4.0),
    (35.5, -90.0, 51.0, -78.0, 2.0),
    (35.5, -90.0, 29.0, -85.0, 3.0),
    (29.0, -85.0, 18.0, -66.0, 2.4),
    (18.0, -66.0, 2.0, -88.6, 2.6),
    (28.0, -103.0, 7.4, -99.0, 2.0),
    (7.4, -99.0, 2.0, -88.6, 3.8),
    (2.0, -88.6, -13.7, -134.0, 2.2),
    (18.0, -66.0, -12.0, -60.5, 1.8),
    (-5.0, 180.0, -27.0, -146.0, 3.8),
    // The far side's.
    (-15.5, 123.0, -2.0, 142.7, 3.4),
    (-2.0, 142.7, -22.5, 155.7, 3.8),
    (-22.5, 155.7, -42.0, 152.0, 3.4),
    (-22.5, 155.7, -54.0, 180.0, 4.2),
    (-2.0, 142.7, 19.7, 170.0, 3.0),
];
/// One of them made ready: from, along, and one over its length squared, on
/// the unit sphere; half its width, m.
static LEGS: LazyLock<Vec<(V, V, f64, f64)>> = LazyLock::new(|| {
    CRACKS
        .iter()
        .flat_map(|&(a, b, c, d, wide_km)| {
            // A chord of a long one would run under the ground.
            let (from, to) = (direction(a, b), direction(c, d));
            let mid = crate::math::normalize(add(from, to));
            [(from, mid), (mid, to)].map(|(from, to)| {
                let along = sub(to, from);
                (from, along, 1.0 / dot(along, along), wide_km * 1_000.0)
            })
        })
        .collect()
});
/// Farther from every crack than this is all one.
const NEAR_M: f64 = 24_000.0;

/// Metres inside the nearest crack's edge, below 0 outside, `-NEAR_M` at the
/// least.
fn cracks(p: V, r: f64) -> Field {
    let q = scale(p, 1.0 / r);
    let mut inside = Field::flat(-NEAR_M);
    for &(from, along, per, wide_m) in LEGS.iter() {
        let off = sub(q, from);
        let t = (dot(off, along) * per).clamp(0.0, 1.0);
        let off = sub(off, scale(along, t));
        let d2 = dot(off, off) * r * r;
        let far = wide_m + NEAR_M + 3_000.0;
        if d2 < far * far {
            // Rounded over its middle line.
            const ROUND_M: f64 = 700.0;
            let d = (d2 + ROUND_M * ROUND_M).sqrt();
            let away = Field { v: d - ROUND_M, g: scale(off, r / d) };
            inside = inside.over(away * -1.0 + wide_m, 2_500.0);
        }
    }
    inside
}

/// A few places that make up one, each a latitude, a longitude and a radius.
type Places = LazyLock<Vec<(V, f64)>>;
fn places(at: &[(f64, f64, f64)]) -> Vec<(V, f64)> {
    at.iter().map(|&(lat, lon, m)| (direction(lat, lon), m)).collect()
}
static PATCH: Places = LazyLock::new(|| places(&[(28.0, 90.0, 74_000.0), (4.0, 86.0, 76_000.0), (-20.0, 95.0, 72_000.0), (33.0, 106.0, 40_000.0)]));
static HIGH: Places = LazyLock::new(|| {
    places(&[(44.0, 14.0, 44_000.0), (22.0, 25.0, 56_000.0), (4.0, 26.0, 40_000.0), (7.0, -34.0, 28_000.0), (20.0, -31.0, 20_000.0), (36.0, -42.0, 24_000.0), (-18.5, -85.0, 38_000.0), (-29.0, -63.0, 30_000.0)])
});
/// The way the highlands' ranges run.
static RUN: LazyLock<V> = LazyLock::new(|| crate::math::normalize(sub(direction(42.0, 38.0), direction(2.0, 12.0))));
/// How much longer than wide they are.
const LONG: f64 = 2.6;
static LOW: Places = LazyLock::new(|| {
    places(&[(-52.0, 54.0, 58_000.0), (-62.0, 40.0, 40_000.0), (-38.0, 64.0, 30_000.0), (55.0, 111.0, 26_000.0), (68.0, 118.0, 28_000.0), (57.0, -41.0, 32_000.0), (-58.0, -88.0, 40_000.0), (17.0, -20.0, 17_000.0), (12.0, 163.0, 24_000.0), (-55.0, 160.0, 28_000.0), (71.0, -132.0, 24_000.0), (-4.0, -16.0, 14_000.0)])
});
/// Metres inside the nearest of them, `-most` at the least.
fn within(all: &[(V, f64)], p: V, r: f64, most: f64) -> Field {
    let mut inside = Field::flat(-most);
    for &(centre, radius_m) in all {
        let off = sub(p, scale(centre, r));
        let far = radius_m + most + 20_000.0;
        if dot(off, off) < far * far {
            inside = inside.over(away_from(p, centre, r) * -1.0 + radius_m, 16_000.0);
        }
    }
    inside
}

/// Stock's three craters.
static CRATERS: Places = LazyLock::new(|| places(&[(-7.5, 1.3, 18_500.0), (-1.8, -124.6, 12_000.0), (23.8, -52.3, 7_000.0)]));
const EELOO_LAW: CraterLaw = CraterLaw { complex_m: 14_000.0, wear: 0.85 };
fn eeloo_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 10, law: EELOO_LAW, largest_m: 24_000.0, smallest_m: 900.0, kept: (0.02, 0.34) }
}
/// Two mounds that ran with ice, the second small.
static VOLCANOES: LazyLock<[Volcano; 2]> = LazyLock::new(|| {
    [
        Volcano { centre: direction(-42.0, -15.0), radius_m: 46_000.0, height_m: 4_300.0, caldera_m: 9_500.0, caldera_depth_m: 2_500.0, hollow: 0.85, seed: 61 },
        Volcano { centre: direction(-33.0, 6.0), radius_m: 25_000.0, height_m: 2_100.0, caldera_m: 5_200.0, caldera_depth_m: 1_500.0, hollow: 0.9, seed: 62 },
    ]
});
/// How high the soft ice stands.
const PATCH_M: f64 = 250.0;

fn eeloo_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = eeloo_land(planet, dir, detail);
    eeloo_ground(planet, dir, &land, detail)
}

land! {
    /// Eeloo but for its cells, blades, gullies and all that is smaller.
    EelooLand { bend, patch_m, soft, drifted, west, high, tar, frost_m, low, canyon, floor, crack_m, volcano, blades, cap, rows, fresh, floors, broad, fine }
}

fn eeloo_land(planet: &Planet, dir: V, detail: &mut Detail) -> EelooLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let mut bend = 2e-5;
    let ragged = mask_field(s + 1, p, 60_000.0, 6, 0.55);
    let swell = mask_field(s + 2, p, 74_000.0, 5, 0.52);
    let mut shape = Field::flat(1_750.0) + swell * 1_250.0;

    // The highlands: old, rugged.
    let inside = within(&HIGH, p, r, 40_000.0) + ragged * 26_000.0;
    let high = inside.step(-9_000.0, 13_000.0);
    // The tar is blown about: it thins out past the hills, and in them.
    let tar = smoothstep(-24_000.0, 22_000.0, inside.v + 16_000.0 * mask(s + 18, p, 38_000.0, 4));
    let mut frost_m = -4_000.0;
    if high.v > 0.0 {
        // Long ranges side by side, some high and some low.
        let bent = warp_field(s + 19, p, 60_000.0, 11_000.0, 2);
        let squeeze = |v: V| add(v, scale(*RUN, (1.0 / LONG - 1.0) * dot(v, *RUN)));
        let (ridge, ridge_bend) = bent_ranges(s + 3, squeeze(bent.at), 17_000.0, 5);
        let ridge = bent.back(Field { v: ridge.v, g: squeeze(ridge.g) });
        let tall = mask_field(s + 17, p, 58_000.0, 3, 0.5).step(-0.32, 0.36) * 0.75 + 0.25;
        // And across them their spurs.
        let (spurs, spurs_bend) = bent_ranges(s + 29, p, 9_500.0, 4);
        let up = high * tall * (ridge * 2_200.0 + spurs * (ridge * 0.8 + 0.2) * 1_250.0 + 650.0);
        shape = shape + up;
        bend += high.v * tall.v * (ridge_bend * 2_200.0 + spurs_bend * 1_250.0);
        // Frost lies lower toward the pole, and on the side away from the Sun.
        let away = dot(ridge.g, [0.0, 0.0, -dir[2].signum()]) * 2_500.0 * tall.v;
        frost_m = up.v - 2_700.0 + 2_700.0 * dir[2] * dir[2] + 1_500.0 * away.clamp(-0.5, 0.5);
    }
    // The lowlands: hollows filled with what came off the rest.
    let low = (within(&LOW, p, r, 40_000.0) + ragged * 34_000.0).step(-4_000.0, 9_000.0);
    shape = shape.towards(Field::flat(560.0) + swell * 330.0, low * 0.93);

    let kept = |c: V, _: f64| if mask(s + 5, scale(c, r), 90_000.0, 2) > 0.0 { 0.34 } else { 0.10 };
    let (young, fresh, floors) = eeloo_craters(planet).at(dir, r, detail, kept);
    shape = shape + young * (1.0 - 0.6 * low.v);
    for (k, &(centre, radius_m)) in CRATERS.iter().enumerate() {
        shape = shape + EELOO_LAW.at(p, centre, r, radius_m, 0.2, 70 + k as u64).0;
    }
    let mut volcano = 0.0f64;
    for v in VOLCANOES.iter() {
        let (up, there) = v.field(dir, r);
        shape = shape + up;
        volcano = volcano.max(there);
    }

    // The canyons: steep where the ice broke, with what fell at the foot, and
    // a level floor.
    let bent = warp_field(s + 7, p, 34_000.0, 5_000.0, 3);
    let inside = bent.back(cracks(bent.at, r));
    let crack_m = -inside.v;
    let (mut canyon, mut floor) = (0.0, 0.0);
    if inside.v > -2_600.0 {
        let inside = inside + mask_field(s + 8, p, 11_000.0, 5, 0.55) * 1_700.0;
        let drop = inside.step(0.0, 1_100.0) * 0.56 + inside.step(850.0, 2_900.0) * 0.44;
        // Down to the brown ground, most of the way, whatever lies above.
        let deep = (shape * 0.62 + 330.0).over(Field::flat(350.0), 200.0);
        shape = shape + deep * drop * -1.0;
        canyon = drop.v;
        floor = smoothstep(1_500.0, 2_900.0, inside.v);
        bend += 2e-4 * smoothstep(0.0, 0.1, drop.v);
    }

    // The basin of soft ice, and its shore.
    let patch = within(&PATCH, p, r, 70_000.0) + ragged * 30_000.0;
    let bowl = patch.step(-26_000.0, 6_000.0);
    shape = shape + bowl * -2_900.0;
    let soft = smoothstep(-90.0, 90.0, PATCH_M - shape.v) * smoothstep(-14_000.0, -4_000.0, patch.v);
    // (The join raises what is a little higher than any that is soft.)
    if patch.v > -14_000.0 {
        let sea = Field::flat(PATCH_M - 6_000.0 * smoothstep(-6_000.0, -14_000.0, patch.v));
        shape = shape.over(sea, 160.0);
    }
    bend += 1e-3 * soft;
    // Mountains float along its western shore.
    let west = smoothstep(-0.02, 0.22, dir[0] + 0.25 * ragged.v);
    let drifted = west * smoothstep(-15_000.0, -5_000.0, patch.v) * smoothstep(17_000.0, 5_000.0, patch.v + 9_000.0 * mask(s + 13, p, 22_000.0, 3));

    let lat = dir[2].abs() + 0.030 * ragged.v;
    let blades = smoothstep(0.855, 0.885, lat) * smoothstep(0.965, 0.945, lat) * (1.0 - low.v) * (1.0 - canyon);
    let cap = smoothstep(0.945, 0.965, lat);
    // Across the rows of blades, m: they lie east and west, and wander.
    // Ground at 64 degrees climbs along the axis by 1 m in 2.3.
    let rows = 2.3 * p[2] + 7_000.0 * mask(s + 14, p, 30_000.0, 4);
    let broad = mask(s + 9, p, 70_000.0, 5);
    let fine = mask(s + 15, p, 12_000.0, 5);
    EelooLand { shape, bend, patch_m: patch.v, soft, drifted, west, high: high.v, tar, frost_m, low: low.v, canyon, floor, crack_m, volcano, blades, cap, rows, fresh, floors, broad, fine }
}

/// Where in its cell a piece's middle is ([`piece`]): not too near another's.
fn off_corner(cell: f64, lot: f64) -> f64 {
    cell + 0.15 + 0.7 * lot
}

fn eeloo_ground(planet: &Planet, dir: V, land: &EelooLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let EelooLand { shape, bend, soft, drifted, high, tar, frost_m, low, canyon, floor, crack_m, volcano, blades, cap, rows, fresh, floors, broad, fine, .. } = *land;
    let mut h = shape.v;
    let calm = 1.0 - soft;

    let wear = lerp(0.07, 0.13, high.max(canyon)) * calm;
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, bend, 2_600.0, 5, wear);
    h += cut + broken_where_steep(s + 41, p, 9.0 + 5.0 * canyon, length(slope), detail.steepest(length(slope), 2_600.0, 5, wear), detail);

    // The soft ice: cells that well up in the middle and sink at their edges,
    // each edge a trough with a ridge in it, and pits where it wastes away.
    let (mut trough, mut heart, mut pitted) = (0.0, 0.0, 0.0);
    if soft > 0.0 {
        let one = piece(s + 20, warp(s + 21, p, 26_000.0, 4_500.0, 3), 21_000.0, off_corner);
        let up = smoothstep(0.0, 5_500.0, one.edge_m);
        trough = soft * smoothstep(900.0, 150.0, one.edge_m);
        heart = soft * smoothstep(1_500.0, 8_000.0, one.edge_m);
        let w = detail.shown(1_400.0);
        detail.omitted_m += (1.0 - w) * 60.0 * soft;
        h += soft * (85.0 * up - w * (60.0 * smoothstep(900.0, 250.0, one.edge_m) - 34.0 * smoothstep(230.0, 0.0, one.edge_m)));
        // Not in the young middle of a cell.
        pitted = soft * smoothstep(-0.10, 0.20, fine + 0.5 * broad) * smoothstep(7_500.0, 3_500.0, one.edge_m) * smoothstep(500.0, 1_100.0, one.edge_m);
        h += pitted * detail.octaves(s + 22, p, 640.0, 48.0, 4, 0.45, |n| -smoothstep(0.05, 0.45, n));
        h += soft * detail.fbm(s + 23, p, 2_600.0, 9.0, 3, 0.45);
    }
    // Blocks of the old hard ice, tipped every way and jammed together.
    let mut block = 0.0;
    if drifted > 0.0 {
        let bent = warp(s + 24, p, 6_000.0, 900.0, 3);
        for (k, size, tall) in [(0, 9_000.0, 1_500.0), (1, 3_900.0, 700.0)] {
            let one = piece(s + 25 + k, bent, size, off_corner);
            // Fewer of them the farther out.
            let here = smoothstep(0.0, 0.16, drifted * 1.05 - unit(one.hash, 1));
            if here > 0.0 {
                let tip = [0, 1, 2].map(|i| 0.62 * (unit(one.hash, 3 + i) - 0.5));
                let top = tall * (0.45 + 0.75 * unit(one.hash, 6)) + dot(one.from, tip);
                let w = detail.shown(0.35 * size);
                detail.omitted_m += (1.0 - w) * 0.5 * tall * here;
                let on = smoothstep(0.03 * size, 0.17 * size, one.edge_m) * here;
                block = lerp(block, 1.0, on);
                h += on * top.max(0.0);
            }
        }
        h += block * detail.broken(s + 28, p, 900.0, 60.0, 7, 0.5);
    }

    // Blades: rows of sharp crests, broken along their length.
    if blades > 0.0 {
        for (k, apart, tall) in [(0, 2_900.0, 330.0), (1, 1_150.0, 90.0)] {
            let w = detail.shown(0.5 * apart);
            detail.omitted_m += (1.0 - w) * tall * blades;
            if w > 0.0 {
                let turn = rows / apart + 0.45 * mask(s + 30 + k, p, 2.6 * apart, 2);
                let across = sin_turns(0.5 * turn);
                let crest = 1.0 - (0.0025 + across * across).sqrt();
                let there = smoothstep(-0.30, 0.25, mask(s + 32 + k, p, 5.0 * apart, 2));
                h += w * blades * tall * crest * (0.35 + 0.65 * there);
            }
        }
    }

    // The old shell is crazed all over: straight cracks from corner to
    // corner, stained by what seeped up.
    let old = calm * (1.0 - high) * (1.0 - low) * (1.0 - blades) * (1.0 - cap) * (1.0 - volcano) * (1.0 - smoothstep(0.0, 0.2, canyon));
    let (mut seam, mut stain) = (0.0f64, 0.0f64);
    let crazed = old * smoothstep(-0.02, 0.24, broad + 0.27 * smoothstep(22_000.0, 4_000.0, crack_m));
    if crazed > 0.0 {
        for (k, size, wide, deep) in [(0, 17_000.0, 620.0, 210.0), (1, 5_200.0, 190.0, 45.0)] {
            let one = piece(s + 34 + k, p, size, off_corner);
            // Its sides lean back; the outermost of them stand up a little.
            let w = detail.shown(1.8 * wide);
            detail.omitted_m += (1.0 - w) * deep * crazed;
            let open = smoothstep(wide, 0.25 * wide, one.edge_m);
            h -= w * crazed * deep * (open - 0.22 * smoothstep(2.6 * wide, 1.2 * wide, one.edge_m) * (1.0 - open));
            seam = seam.max(crazed * open);
            stain = stain.max(crazed * smoothstep(3.6 * wide, 0.8 * wide, one.edge_m) * (0.55 + 1.1 * fine));
        }
    }

    // The volcano's flanks are heaped in hummocks.
    let hummocks = volcano * (1.0 - soft);
    h += hummocks * detail.octaves(s + 36, p, 5_200.0, 380.0, 4, 0.5, |n| 0.35 - n.abs());

    let (small, small_fresh) = craters(s + 11, dir, r, EELOO_LAW, 850.0, 9.0, detail, |_, _| 0.18);
    h += small * calm * (1.0 - 0.7 * blades);
    h += calm * detail.fbm(s + 12, p, 1_100.0, 12.0, 10, 0.50) + 0.25 * detail.fbm(s + 16, p, 50.0, 1.4, 6, 0.55);

    let edge = Frayed::at(s + 50, p, 4_500.0, detail);
    let steep = length(slope);
    let pale = edge.edge(smoothstep(-0.12, 0.30, broad), 0.9);
    let brown = edge.edge(smoothstep(1_500.0, 700.0, shape.v + 1_500.0 * broad + 600.0 * fine) * calm, 0.7);
    // Frost lies along the ranges of the dark country: whole on their crests,
    // a dusting far down their sides.
    let frost = frost_m + 700.0 * fine;
    let frost = (0.72 * smoothstep(-100.0, 900.0, frost) + 0.20 * smoothstep(-1_300.0, 200.0, frost)) * smoothstep(1.0, 0.5, steep);
    // Tar and brown dust thin out at their edges, with only some of it in
    // patches: they were blown there.
    let thinning = |share: f64| lerp(share, edge.edge(share, 1.0), 0.35);
    let m = Cover::of(0)
        .lay(2, 0.34 * pale)
        .lay(6, 0.45 * edge.edge(smoothstep(0.02, 0.35, -broad), 0.9))
        .lay(3, 0.55 * brown)
        .lay(3, 0.45 * stain.clamp(0.0, 1.0))
        .lay(1, 0.60 * seam)
        .lay(3, 0.60 * smoothstep(9_000.0, 600.0, crack_m + 9_000.0 * fine) * calm)
        .lay(3, 0.70 * smoothstep(0.0, 0.45, tar))
        .lay(5, 0.84 * thinning(smoothstep(0.15, 1.0, tar)))
        .lay(2, high * frost)
        .lay(1, 0.86 * thinning(low))
        .lay(3, 0.45 * low * smoothstep(0.0, 0.3, fine))
        .lay(2, 0.45 * cap)
        .lay(3, 0.55 * blades * smoothstep(0.1, -0.2, fine))
        .lay(6, 0.55 * volcano)
        .lay(4, 0.80 * smoothstep(0.0, 0.25, canyon) * smoothstep(0.35, 0.8, steep))
        .lay(1, 0.95 * floor)
        .lay(2, 0.96 * soft)
        .lay(7, 0.55 * soft * (1.0 - heart))
        .lay(3, 0.62 * trough)
        .lay(7, 0.40 * pitted)
        .lay(6, 0.85 * block)
        .lay(1, 0.35 * floors * calm)
        .lay(2, (0.75 * fresh).max(0.4 * small_fresh) * calm)
        .weights();
    let zone = if canyon > 0.3 {
        1
    } else if block > 0.5 {
        3
    } else if soft > 0.5 {
        2
    } else if volcano > 0.3 {
        8
    } else if high > 0.5 {
        4
    } else if low > 0.5 {
        5
    } else if blades > 0.5 {
        6
    } else if cap > 0.5 {
        7
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
