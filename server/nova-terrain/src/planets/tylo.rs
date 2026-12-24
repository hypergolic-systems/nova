//! Tylo: the largest moon, and the ground of one blow.
//!
//! Something struck its near side once and left a basin a third of the globe
//! wide, as Callisto's Valhalla: a plain, ring after ring of scarps about it
//! that each climb a step, and beyond them the Long Arc, mountains that bend
//! round it for 3000 km. The shock ran round the moon and met itself on the
//! far side, where the crust lies broken into blocks: the highlands. All else
//! is old, wide and worn: strong gravity has let the rims of the great
//! craters sink and their floors swell. On the plains past the mountains the
//! shock left only furrows, and old rims worn down to fields of pale knobs in
//! their own dark dust. A few dark spots are vents that blew soot long after.
//!
//! Its landforms are few and very large on purpose: from the ground a scarp
//! goes from one horizon to the other.

use std::sync::LazyLock;

use crate::landform::{away_from, cliff, craters, scattered, CraterLaw, Craters};
use crate::math::{bent_ranges, direction, dot, length, lerp, mask, mask_field, noise_field, normalize, scale, smoothstep, sub, unit, warp, Detail, Field, V};
use crate::recipe::{self, broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn tylo() -> Planet {
    Planet {
        name: "Tylo",
        radius_m: 600_000.0,
        max_level: 14,
        sea: None,
        air: None,
        seed: 0x5459_4c4f,
        max_relief_m: 24_000.0,
        dark_rock: false,
        zones: &["Cratered Plains", "Great Plain", "Rings", "Long Arc", "Broken Highlands", "Great Craters", "Soot", "Knobs"],
        palette: [
            // Old dust, the plains, new ejecta, pale highlands, rock, brown
            // dust of low places, soot, the floors of craters.
            [0.318, 0.270, 0.208],
            [0.240, 0.196, 0.143],
            [0.530, 0.505, 0.460],
            [0.440, 0.396, 0.328],
            [0.235, 0.210, 0.176],
            [0.272, 0.202, 0.135],
            [0.030, 0.026, 0.023],
            [0.190, 0.166, 0.139],
        ],
        surface: tylo_surface,
        surfaces: |planet, grid| surfaces(planet, grid, tylo_land, tylo_ground),
        source: include_bytes!("tylo.rs"),
    }
}

/// The middle of the great basin, and of the ground its shock broke.
static GREAT: LazyLock<V> = LazyLock::new(|| direction(-20.0, -28.0));
static BROKEN: LazyLock<V> = LazyLock::new(|| direction(-36.0, 166.0));
/// How far out its plain, its rings and the crest of the Long Arc are, m.
const PLAIN_M: f64 = 215_000.0;
const RINGS_M: f64 = 500_000.0;
const ARC_M: f64 = 575_000.0;
/// From one ring to the next.
const RING_M: f64 = 47_000.0;
/// Past the mountains the shock only pulled the ground apart: furrows, from
/// here to here, and from one to the next.
const FURROWS_M: [f64; 2] = [700_000.0, 1_480_000.0];
const FURROW_M: f64 = 66_000.0;

/// A crater so large that it sank under its own weight.
struct Great {
    centre: V,
    radius_m: f64,
    floor_m: f64,
    rim_m: f64,
    /// How much of a ring of peaks stands in it.
    ring: f64,
    /// How dark its floor is.
    dark: f64,
}
/// Stock's four named craters and the one without a name; its two deep
/// hollows in the south; and the level floor by the north pole.
static CRATERS: LazyLock<Vec<Great>> = LazyLock::new(|| {
    [
        // Tycho, Gagarin, Galileio, Grissom.
        (-17.4, -116.9, 95_000.0, 1_400.0, 2_600.0, 1.0, 0.55),
        (-20.6, -90.6, 105_000.0, 800.0, 1_700.0, 0.4, 0.8),
        (27.0, 0.0, 78_000.0, 2_900.0, 2_700.0, 0.9, 0.4),
        (7.4, 34.5, 65_000.0, 1_300.0, 2_600.0, 1.0, 0.5),
        (1.0, -2.5, 82_000.0, 800.0, 2_300.0, 0.3, 0.75),
        (-48.0, 104.0, 98_000.0, 900.0, 1_500.0, 0.6, 1.0),
        (-47.0, 65.0, 92_000.0, 1_300.0, 1_300.0, 0.0, 0.7),
        (77.0, 150.0, 150_000.0, 250.0, 900.0, 0.0, 1.0),
        (36.0, 118.0, 88_000.0, 2_100.0, 900.0, 0.2, 0.6),
        (36.0, -62.0, 100_000.0, 2_000.0, 1_100.0, 0.5, 0.7),
        (3.0, 88.0, 125_000.0, 1_500.0, 800.0, 0.0, 0.6),
    ]
    .iter()
    .map(|&(lat, lon, radius_m, floor_m, rim_m, ring, dark)| Great { centre: direction(lat, lon), radius_m, floor_m, rim_m, ring, dark })
    .collect()
});
/// The vents: where, and how wide.
static VENTS: LazyLock<Vec<(V, f64)>> = LazyLock::new(|| {
    [
        (-43.2, -24.5, 38_000.0),
        (-12.0, -155.4, 24_000.0),
        (-2.8, 147.8, 27_000.0),
        (17.6, 19.5, 26_000.0),
        (40.5, 175.0, 26_000.0),
        (62.0, -96.0, 40_000.0),
        (57.0, -137.0, 27_000.0),
        (54.0, -38.0, 30_000.0),
        (-14.0, -103.0, 17_000.0),
        (4.0, -178.0, 18_000.0),
    ]
    .iter()
    .map(|&(lat, lon, m)| (direction(lat, lon), m))
    .collect()
});
/// Young craters whose rays still show.
static RAYED: LazyLock<Vec<(V, f64, u64)>> = LazyLock::new(|| {
    [(3.0, -20.0, 11_000.0), (33.0, 142.0, 16_000.0), (-33.0, 47.0, 9_000.0), (56.0, 22.0, 13_000.0), (-61.0, -95.0, 15_000.0), (12.0, -141.0, 10_000.0), (-9.0, 118.0, 7_000.0)]
        .iter()
        .enumerate()
        .map(|(i, &(lat, lon, radius))| (direction(lat, lon), radius, 900 + i as u64))
        .collect()
});
/// Craters in a row, where something came apart before it fell: from, to, how
/// many, and the radius of those in the middle.
static CHAINS: LazyLock<Vec<(V, V, usize, f64)>> = LazyLock::new(|| {
    [(-3.0, -70.0, 9.0, -53.0, 21, 6_400.0), (-6.0, 62.0, -14.0, 76.0, 15, 5_400.0), (52.0, 80.0, 47.0, 104.0, 17, 5_600.0), (-52.0, -130.0, -66.0, -121.0, 13, 5_800.0)]
        .iter()
        .map(|&(a, b, c, d, n, m)| (direction(a, b), direction(c, d), n, m))
        .collect()
});
/// Stock's arch of rock stands here.
static ARCH: LazyLock<V> = LazyLock::new(|| direction(40.204, 173.998));
const ARCH_M: f64 = 3_665.0;
const TYLO_LAW: CraterLaw = CraterLaw { complex_m: 9_000.0, wear: 0.88 };
const KEPT: (f64, f64) = (0.14, 0.72);
/// Its craters but for the smallest: some made before the plains, some since.
fn tylo_craters(planet: &Planet) -> [Craters; 2] {
    let all = Craters { seed: planet.seed + 10, law: TYLO_LAW, largest_m: 78_000.0, smallest_m: 1_300.0, kept: KEPT };
    [all, Craters { seed: planet.seed + 60, largest_m: 9_000.0, smallest_m: 2_200.0, ..all }]
}
/// How much of its craters the ground round a place has kept: the plains are
/// younger. Roughly, for speed.
fn kept(c: V, r: f64) -> f64 {
    if length(sub(c, *GREAT)) * r < 0.95 * PLAIN_M || CRATERS.iter().any(|g| length(sub(c, g.centre)) * r < 0.85 * g.radius_m) { KEPT.0 } else { KEPT.1 }
}

fn tylo_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = tylo_land(planet, dir, detail);
    tylo_ground(planet, dir, &land, detail)
}

land! {
    /// Tylo but for its gullies and its smaller craters.
    TyloLand { bend, arc, rings, plain, blocks, great, floor, dark, soot, fresh, floors, rayed, broad, mottled, arch, knobs }
}

fn tylo_land(planet: &Planet, dir: V, detail: &mut Detail) -> TyloLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let mut bend = 1e-5;
    let swell = mask_field(s + 1, p, 210_000.0, 5, 0.56);
    let ragged = mask_field(s + 2, p, 120_000.0, 5, 0.52);

    // The great basin. Its rings are nearly round; what is far out strays more.
    let out = away_from(p, *GREAT, r);
    let out = out + ragged * (out.step(60_000.0, 560_000.0) * 60_000.0 + 14_000.0);
    let bowl = out.step(470_000.0, 170_000.0);
    let mut shape = Field::flat(3_900.0) + swell * 3_300.0 + bowl * -2_700.0;

    // The far side: a high country, broken.
    let far = away_from(p, *BROKEN, r) + ragged * 260_000.0;
    let high = far.step(560_000.0, 300_000.0);
    shape = shape + high * 3_300.0;
    let blocks = high.step(0.25, 0.85);
    if blocks.v > 0.0 {
        // Blocks with their tops at unlike heights, and the troughs between.
        let table = mask_field(s + 3, p, 43_000.0, 4, 0.5);
        let up = cliff((table + 0.06).distance(6e-6), 1_300.0, 8_000.0) * 1_700.0 + cliff((table + -0.13).distance(6e-6), 1_100.0, 7_000.0) * 1_500.0;
        let (ridge, ridge_bend) = bent_ranges(s + 4, p, 31_000.0, 4);
        shape = shape + blocks * (up + ridge * 1_900.0);
        bend += blocks.v * ridge_bend * 1_900.0;
    }

    // Ring after ring about the plain, each a scarp that faces inward and a
    // long slope down behind it.
    let within = out.step(PLAIN_M, PLAIN_M + 50_000.0) * out.step(RINGS_M + 200_000.0, RINGS_M + 20_000.0);
    let mut rings = 0.0;
    if within.v > 0.0 {
        let x = (out + mask_field(s + 5, p, 90_000.0, 3, 0.5) * 17_000.0) * (1.0 / RING_M);
        let row = x.v.floor();
        let t = x + -row;
        let up = t.step(0.0, 0.11) * t.step(1.0, 0.10);
        // Each stands along a part of its round only.
        let there = noise_field(s + 70 + row as u64, scale(p, 1.0 / 190_000.0));
        let there = there.map(there.v, 1.0 / 190_000.0).step(-0.42, 0.12);
        rings = within.v * up.v * there.v;
        shape = shape + within * up * there * 1_750.0;
    }

    // Furrows: long, shallow and flat, their sides a little raised.
    let open = out.step(FURROWS_M[0], FURROWS_M[0] + 60_000.0) * out.step(FURROWS_M[1], FURROWS_M[1] - 90_000.0) * (blocks * -1.0 + 1.0);
    if open.v > 0.0 {
        let x = (out + mask_field(s + 22, p, 80_000.0, 3, 0.5) * 15_000.0) * (1.0 / FURROW_M);
        let row = x.v.floor();
        let off = ((x + (-row - 0.5)) * FURROW_M).rounded(300.0);
        let there = noise_field(s + 170 + row as u64, scale(p, 1.0 / 170_000.0));
        let there = open * there.map(there.v, 1.0 / 170_000.0).step(-0.15, 0.15);
        shape = shape + there * (off.step(6_400.0, 3_000.0) * -900.0 + off.step(17_000.0, 6_400.0) * 220.0);
    }

    // The Long Arc: highest in the north, worn low and broken in the south.
    let crest = (out + -ARC_M).rounded(9_000.0);
    let north = Field { v: dir[2] - GREAT[2], g: [0.0, 0.0, 1.0 / r] }.step(-0.45, 0.45);
    let pass = mask_field(s + 6, p, 260_000.0, 2, 0.5).step(-0.42, 0.06);
    let arc = crest.step(105_000.0, 12_000.0) * pass * (north * 0.72 + 0.28);
    if arc.v > 0.0 {
        let (ridge, ridge_bend) = bent_ranges(s + 7, p, 33_000.0, 5);
        shape = shape + arc * (ridge * 6_600.0 + 1_300.0);
        bend += arc.v * ridge_bend * 6_600.0;
    }

    // Long scarps, where the moon shrank as it cooled.
    let shrunk = mask_field(s + 8, p, 420_000.0, 3, 0.45).distance(5e-7);
    if shrunk.v.abs() < 110_000.0 {
        let there = mask_field(s + 9, p, 330_000.0, 2, 0.5).step(0.0, 0.20) * (1.0 - bowl.v);
        shape = shape + cliff(shrunk, 2_200.0, 13_000.0) * shrunk.step(110_000.0, 12_000.0) * there * 2_300.0;
    }

    // Craters of every size that a plain can bury.
    let (mut fresh, mut floors) = (0.0f64, 0.0f64);
    let mut hits = Field::flat(0.0);
    for craters in tylo_craters(planet) {
        let (h, new, floor) = craters.at(dir, r, detail, |c, _| kept(c, r));
        hits = hits + h;
        (fresh, floors) = (fresh.max(new), floors.max(floor));
    }

    // The great craters: a rim that sank, a floor that swelled.
    let (mut great, mut floor, mut dark) = (0.0f64, 0.0f64, 0.0f64);
    for g in CRATERS.iter() {
        let away = away_from(p, g.centre, r);
        if away.v > 2.1 * g.radius_m {
            continue;
        }
        let x = away * (1.0 / g.radius_m);
        let y = x + (ragged * 0.20 + mask_field(s + 21, p, 0.55 * g.radius_m, 4, 0.5) * 0.13) * x.step(0.05, 0.6);
        // Down to its own floor, whatever the ground was.
        let inside = y.step(1.0, 0.80);
        let bench = y.step(1.0, 0.94) * 0.42 + y.step(0.93, 0.74) * 0.58;
        let swelled = x.step(0.62, 0.0) * 520.0;
        let low = Field::flat(g.floor_m) + swelled + swell * 260.0;
        // Its rim stands above what is round it, worn through in places.
        let gaps = mask_field(s + 90, p, 0.7 * g.radius_m, 3, 0.5).step(-0.5, 0.1) * 0.55 + 0.45;
        let rim = y.step(0.93, 1.02) * y.step(1.75, 1.03) * gaps * g.rim_m;
        shape = (shape + rim).towards(low, bench);
        if g.ring > 0.0 {
            // Peaks in a ring, half drowned.
            let round = (y + -0.40).rounded(0.02).step(0.15, 0.02) * gaps;
            if round.v > 0.0 {
                let (ridge, ridge_bend) = bent_ranges(s + 11, p, 17_000.0, 3);
                shape = shape + round * ridge * (2_100.0 * g.ring);
                bend += round.v * ridge_bend * 2_100.0 * g.ring;
            }
        }
        great = great.max(smoothstep(1.45, 1.10, y.v));
        floor = floor.max(inside.v);
        dark = dark.max(inside.v * g.dark);
    }
    shape = shape + hits;
    // The widest chutes are as wide as a crater's wall.
    bend += 6e-4 * smoothstep(0.08, 0.30, length(hits.g));

    // The great plain, filled to a level, its shore on the innermost ring.
    // It ran out through gaps in that ring, and round islands.
    let bays = if out.v < PLAIN_M + 150_000.0 { mask_field(s + 19, p, 64_000.0, 5, 0.55) } else { Field::flat(0.0) };
    let fill = (out + bays * 105_000.0).step(PLAIN_M + 30_000.0, PLAIN_M + 4_000.0);
    let mut plain = 0.0;
    if fill.v > 0.0 {
        let wrinkle = mask(s + 12, warp(s + 13, p, 90_000.0, 20_000.0, 2), 74_000.0, 3).abs();
        let level = 1_050.0 + detail.fbm(s + 14, p, 60_000.0, 60.0, 4, 0.5) + 130.0 * smoothstep(0.05, 0.0, wrinkle);
        // The largest craters still stand out of it.
        let left = hits * 0.45;
        plain = fill.v;
        shape = shape.towards(Field { v: level + left.v, g: left.g }, fill);
    }

    // The vents: a low shield of soot about a vent.
    let mut soot = 0.0f64;
    for &(centre, wide_m) in VENTS.iter() {
        let away = away_from(p, centre, r);
        if away.v > 1.7 * wide_m {
            continue;
        }
        let x = away * (1.0 / wide_m);
        shape = shape + x.step(1.0, 0.0) * 750.0 + x.step(0.15, 0.08) * -900.0;
        let blown = x.v + 1.1 * mask(s + 15, p, 0.8 * wide_m, 5);
        soot = soot.max(smoothstep(1.05, 0.45, blown) * smoothstep(1.7, 1.3, x.v));
    }
    let mut rayed = 0.0f64;
    for &(centre, radius, seed) in RAYED.iter() {
        let Some(c) = recipe::rayed(seed, dir, r, centre, radius, TYLO_LAW) else { continue };
        shape = shape + c.up.unwrap_or(Field::flat(0.0));
        fresh = fresh.max(c.bright);
        rayed = rayed.max(c.near);
    }
    // Craters in a row.
    for (c, &(from, to, n, wide_m)) in CHAINS.iter().enumerate() {
        let along = sub(to, from);
        let t = (dot(sub(dir, from), along) / dot(along, along)).clamp(0.0, 1.0);
        let line = std::array::from_fn(|i| from[i] + along[i] * t);
        if length(sub(dir, normalize(line))) * r > 3.0 * wide_m {
            continue;
        }
        for k in 0..n {
            let u = k as f64 / (n - 1) as f64;
            let h = crate::math::hash(s + 16, c as i64, k as i64, 0);
            let radius_m = wide_m * (0.50 + 0.50 * libm::sin(std::f64::consts::PI * u)) * (0.75 + 0.25 * crate::math::unit(h, 1));
            let centre = normalize(std::array::from_fn(|i| from[i] + along[i] * u));
            let off = sub(dir, centre);
            if dot(off, off) * r * r < 6.25 * radius_m * radius_m {
                shape = shape + TYLO_LAW.at(p, centre, r, radius_m, 0.25, h).0;
            }
        }
    }
    let arch = away_from(p, *ARCH, r).step(4_500.0, 900.0);
    shape = shape.towards(Field::flat(ARCH_M), arch);
    let arch = arch.v;
    let broad = mask(s + 17, p, 230_000.0, 5);
    let mottled = mask(s + 18, p, 38_000.0, 5);
    // Old high ground worn down to knobs, on the plains only.
    let old = open.v * (1.0 - plain) * (1.0 - great.max(floor)) * (1.0 - soot) * (1.0 - arch);
    let knobs = old * smoothstep(-0.10, 0.12, mask(s + 23, p, 150_000.0, 4));
    TyloLand { shape, bend, arc: arc.v, rings, plain, blocks: blocks.v, great, floor, dark, soot, fresh, floors, rayed, broad, mottled, arch, knobs }
}

fn tylo_ground(planet: &Planet, dir: V, land: &TyloLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let TyloLand { shape, bend, arc, rings, plain, blocks, great, floor, dark, soot, mut fresh, floors, rayed, broad, mottled, arch, knobs } = *land;
    let mut h = shape.v;
    let level = plain.max(floor);

    // What slides down steep ground: wide chutes in the great scarps.
    let rugged = arc.max(blocks).max(rings.min(1.0));
    let wear = (lerp(0.06, 0.15, rugged) + 0.09 * arc) * smoothstep(0.03, 0.25, length(shape.g)) * (1.0 - 0.7 * arch);
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, bend, 5_200.0, 6, wear);
    h += cut + broken_where_steep(s + 41, p, 10.0 + 8.0 * rugged, length(slope), detail.steepest(length(slope), 5_200.0, 6, wear), detail);

    // Hummocks where the great craters threw their rims.
    let strewn = great * (1.0 - level);
    let hills = lerp(60.0, 190.0, strewn.max(0.8 * blocks)) * (1.0 - 0.85 * level) * (1.0 - arch);
    h += hills * detail.fbm(s + 42, p, 6_300.0, 1.0, 3, 0.5);
    detail.omitted_m += (hills - 1.0).max(0.0) * 1.75 * (1.0 - detail.shown(1_575.0));

    // Knobs: what is left of old crater rims, pale on top, their dark dust
    // slid down round them.
    let (mut knob, mut apron) = (0.0f64, 0.0f64);
    if knobs > 0.0 {
        for (k, cell) in [(0, 7_500.0), (1, 3_100.0)] {
            let w = detail.shown(0.3 * cell);
            let mut up = 0.0;
            let bent = warp(s + 43 + 2 * k, p, 0.4 * cell, 0.07 * cell, 3);
            scattered(s + 44 + k, dir, r, cell, |centre, h2| {
                let radius_m = cell * (0.12 + 0.15 * unit(h2, 4));
                let x = length(sub(bent, scale(centre, r))) / radius_m;
                // Fewer where the field ends.
                let here = smoothstep(0.0, 0.12, knobs - unit(h2, 5));
                if x < 1.4 && here > 0.0 {
                    // Some still flat on top, some worn to a point.
                    let top = smoothstep(1.0, 0.40 * unit(h2, 7), x) * here;
                    h += w * radius_m * (0.16 + 0.18 * unit(h2, 6)) * top;
                    up += radius_m * (0.16 + 0.18 * unit(h2, 6)) * top;
                    knob = knob.max(top);
                    apron = apron.max(here * smoothstep(1.4, 0.95, x));
                }
            });
            // As high as one can be here, or as these are where two meet.
            detail.omitted_m += (1.0 - w) * f64::max(up, 0.27 * 0.34 * cell * smoothstep(0.0, 0.12, knobs));
        }
    }

    if knob > 0.0 {
        h += knob * detail.broken(s + 48, p, 420.0, 16.0, 6, 0.5);
    }

    let (small, small_fresh) = craters(s + 11, dir, r, TYLO_LAW, 1_250.0, 10.0, detail, |_, _| 0.42);
    h += small * (1.0 - arch);
    fresh = fresh.max(0.5 * small_fresh);
    h += (1.0 - 0.5 * level) * (1.0 - 0.96 * arch) * detail.fbm(s + 12, p, 800.0, 7.5, 9, 0.5);

    // Pale on the heights, brown dust in the low places, soot by the vents.
    let edge = Frayed::at(s + 50, p, 13_000.0, detail);
    let steep = length(shape.g);
    let heights = smoothstep(3_800.0, 7_600.0, shape.v + 2_600.0 * broad + 900.0 * mottled);
    let lows = smoothstep(3_300.0, 900.0, shape.v + 1_600.0 * broad + 700.0 * mottled);
    let gully = smoothstep(10.0, 220.0, -cut);
    let m = Cover::of(0)
        .lay(3, 0.60 * edge.edge(smoothstep(-0.05, 0.30, broad), 0.8))
        .lay(5, 0.72 * edge.edge(lows, 0.8))
        .lay(3, 0.80 * heights)
        .lay(1, plain * lerp(0.92, 0.55, smoothstep(-0.10, 0.25, mottled)))
        .lay(7, 0.85 * edge.edge(dark, 0.4) * lerp(1.0, 0.6, smoothstep(-0.10, 0.25, mottled)))
        .lay(7, 0.70 * floors * (1.0 - level))
        .lay(3, 0.75 * smoothstep(0.14, 0.45, steep))
        .lay(5, 0.55 * gully)
        .lay(5, 0.65 * apron)
        .lay(2, 0.55 * smoothstep(0.25, 0.75, knob))
        .lay(6, 0.93 * edge.edge(soot, 0.6))
        .lay(2, 0.80 * fresh)
        .weights();
    let zone = if soot > 0.5 {
        6
    } else if floor > 0.5 || rayed > 0.5 {
        5
    } else if plain > 0.5 {
        1
    } else if arc > 0.22 {
        3
    } else if blocks > 0.5 {
        4
    } else if rings > 0.12 {
        2
    } else if knobs > 0.5 {
        7
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
