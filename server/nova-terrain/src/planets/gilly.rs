//! Gilly: a caught asteroid, two lumps of rubble that came to rest against
//! each other (as Itokawa's did) with a neck between them and one great bite
//! out of the north. Hardly anything holds it together: its high ground is
//! boulders, what is fine has crept down into ponds of dust, soft and level,
//! and the blow that made the bite opened grooves right round it (as on
//! Phobos).

use std::sync::LazyLock;

use crate::landform::{away_from, craters, scattered, CraterLaw, Craters};
use crate::math::{add, cross, direction, dot, hash, length, mask, mask_field, normalize, ranges, scale, smoothstep, sub, turn, unit, warp_field, Detail, Field, V};
use crate::recipe::{broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

const SEED: u64 = 0x4749_4c4c;
const RADIUS_M: f64 = 13_000.0;

pub fn gilly() -> Planet {
    Planet {
        name: "Gilly",
        radius_m: RADIUS_M,
        max_level: 9,
        sea: None,
        air: None,
        seed: SEED,
        max_relief_m: 7_700.0,
        dark_rock: false,
        zones: &["Rubble Slopes", "Bite", "Boulder Crests", "Dust Ponds", "Grooves"],
        palette: [
            // Dust, a pond's fine dust, freshly bared, dark old ground, rock,
            // red dust, boulders, the floors of grooves.
            [0.118, 0.086, 0.069],
            [0.170, 0.131, 0.106],
            [0.215, 0.178, 0.150],
            [0.070, 0.051, 0.042],
            [0.180, 0.144, 0.120],
            [0.140, 0.086, 0.060],
            [0.128, 0.110, 0.099],
            [0.062, 0.046, 0.038],
        ],
        surface: gilly_surface,
        surfaces: |planet, grid| surfaces(planet, grid, gilly_land, gilly_ground),
        source: include_bytes!("gilly.rs"),
    }
}

/// The larger lump, the smaller, and the bite.
static HEAD: LazyLock<V> = LazyLock::new(|| direction(-26.0, -118.0));
static BODY: LazyLock<V> = LazyLock::new(|| direction(14.0, 84.0));
static BITE: LazyLock<V> = LazyLock::new(|| direction(57.0, 10.0));
/// A block 200 m high that stands by itself in a pond.
static BLOCK: LazyLock<V> = LazyLock::new(|| direction(-6.0, -28.0));
const LAW: CraterLaw = CraterLaw { complex_m: 60_000.0, wear: 0.80 };
pub fn gilly_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 20, law: LAW, largest_m: 4_200.0, smallest_m: 520.0, kept: (0.6, 0.6) }
}

/// Its outline, and how much of a place is in the bite.
fn lump(seed: u64, p: V, r: f64) -> (Field, f64) {
    // How far along the line from lump to lump, −1 to 1, both ends round.
    let along = |c: V| Field { v: dot(p, c) / r, g: scale(c, 1.0 / r) };
    let head = along(*HEAD).step(0.0, 1.0);
    let body = along(*BODY).step(0.05, 1.0);
    let w = warp_field(seed + 1, p, 11_000.0, 1_800.0, 1);
    let uneven = w.back(mask_field(seed + 2, w.at, 9_500.0, 3, 0.45));
    let bite = away_from(p, *BITE, r) + uneven * 1_500.0;
    let hollow = bite.step(11_000.0, 1_500.0);
    let rim = bite.step(12_500.0, 9_200.0) * bite.step(6_200.0, 9_200.0);
    // Pinched between the lumps.
    let neck = (along(*BODY) + along(*HEAD) * -1.0) * 0.5 + 0.06;
    let neck = neck.step(-0.46, -0.02) * neck.step(0.42, 0.02);
    (head * 4_000.0 + body * 3_300.0 + neck * -2_400.0 + uneven * 2_300.0 + hollow * -2_900.0 + rim * 420.0 + 2_300.0, hollow.v)
}

/// Its outline with what is hilly on it.
fn hills(seed: u64, p: V, r: f64) -> (Field, f64, f64) {
    let (outline, hollow) = lump(seed, p, r);
    (outline + mask_field(seed + 3, p, 3_400.0, 3, 0.5) * 520.0, hollow, outline.v)
}
/// A hollow with dust in it: where, how high it lies in the middle, which way
/// and how much it leans (with the ground round it, a little), and how far out
/// the ground closes round it everywhere.
struct Pond {
    centre: V,
    level_m: f64,
    lean: V,
    radius_m: f64,
}
/// Every hollow deep enough, looked for once: the deepest first, and none in
/// another.
static PONDS: LazyLock<Vec<Pond>> = LazyLock::new(|| {
    let ground = |d: V| hills(SEED, scale(d, RADIUS_M), RADIUS_M).0;
    let mut found: Vec<(f64, Pond)> = Vec::new();
    const LOOK: usize = 9_000;
    for i in 0..LOOK {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / LOOK as f64;
        let (c, s) = turn(0.618_034 * i as f64);
        let out = (1.0 - z * z).sqrt();
        let centre = [out * c, out * s, z];
        let here = ground(centre);
        let lean = sub(here.g, scale(centre, dot(here.g, centre)));
        if length(lean) > 0.16 {
            continue;
        }
        let east = normalize([-centre[1], centre[0], 0.0]);
        let north = cross(centre, east);
        for radius_m in [600.0, 900.0, 1_300.0] {
            let deep = (0..10).fold(f64::MAX, |deep: f64, k| {
                let (c, s) = turn(k as f64 / 10.0);
                let way = scale(add(scale(east, c), scale(north, s)), radius_m);
                let there = ground(normalize(add(scale(centre, RADIUS_M), way)));
                deep.min(there.v - here.v - dot(lean, way))
            });
            if deep > 36.0 {
                found.push((deep, Pond { centre, level_m: here.v + 0.62 * deep, lean, radius_m }));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut ponds: Vec<Pond> = Vec::new();
    for (_, pond) in found {
        if ponds.iter().all(|o| length(sub(o.centre, pond.centre)) * RADIUS_M > 1.6 * (o.radius_m + pond.radius_m)) {
            ponds.push(pond);
        }
    }
    ponds
});

fn gilly_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = gilly_land(planet, dir, detail);
    gilly_ground(planet, dir, &land, detail)
}

land! {
    /// Gilly with its craters, grooves and ponds, before any boulder.
    GillyLand { pond, groove, grooved, hollow, high, fresh, tone, rubble }
}

fn gilly_land(planet: &Planet, dir: V, detail: &mut Detail) -> GillyLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let (mut shape, hollow, high) = hills(s, p, r);
    // Ribs and knobs where the rubble is coarse.
    let knobs = ranges(s + 4, p, 1_350.0, 3) * mask_field(s + 32, p, 5_500.0, 2, 0.5).step(-0.25, 0.30);
    shape = shape + knobs * 260.0;
    let (pits, mut fresh, _) = gilly_craters(planet).at(dir, r, detail, |_, _| 0.6);
    shape = shape + pits;

    // Grooves: rows of pits run together, square to the way to the bite, but
    // not in it, nor right round on the other side.
    let from = dot(dir, *BITE);
    let grooved = smoothstep(0.60, 0.42, from) * smoothstep(-0.80, -0.55, from) * smoothstep(0.02, 0.16, mask(s + 5, p, 9_000.0, 2));
    let mut groove = 0.0;
    if grooved > 0.0 {
        let bent = Field { v: dot(p, *BITE), g: *BITE } + mask_field(s + 6, p, 7_000.0, 2, 0.4) * 900.0;
        const APART_M: f64 = 720.0;
        let row = (bent.v / APART_M).floor();
        let off = (bent.v / APART_M - row - 0.5).abs() * APART_M;
        // A bead every so often, and no two rows as deep.
        let bead = 0.65 + 0.7 * mask(s + 7, p, 330.0, 1);
        let deep = 0.25 + 0.75 * unit(hash(s + 8, row as i64, 0, 0), 1);
        let wide = 62.0 + 70.0 * deep;
        let across = (1.0 - (off / wide) * (off / wide)).max(0.0);
        groove = grooved * across * across * deep;
        let w = detail.shown(170.0);
        detail.omitted_m += 34.0 * 1.35 * grooved * deep * (1.0 - w);
        shape.v -= 34.0 * w * groove * bead;
        groove *= smoothstep(0.2, 0.8, deep);
    }

    // Dust crept down into the hollows and lies all but level there.
    let mut pond = 0.0f64;
    for lies in PONDS.iter() {
        let off = sub(p, scale(lies.centre, r));
        if dot(off, off) >= 2.56 * lies.radius_m * lies.radius_m {
            continue;
        }
        // It ends where it meets the ground, well before it falls away.
        let fall = away_from(p, lies.centre, r).step(lies.radius_m, 1.6 * lies.radius_m) * -4_000.0;
        let dust = fall + Field { v: lies.level_m + dot(off, lies.lean), g: lies.lean };
        const SHORE_M: f64 = 36.0;
        pond = pond.max(smoothstep(-8.0, 14.0, dust.v - shape.v));
        shape = shape.over(dust, SHORE_M);
    }
    let block = away_from(p, *BLOCK, r);
    let yard = block.step(1_300.0, 600.0);
    let level = lump(s, scale(*BLOCK, r), r).0.v - 60.0;
    shape = shape.towards(Field::flat(level), yard);
    pond = pond.max(yard.v);

    fresh *= 1.0 - pond;
    let tone = mask(s + 30, p, 6_500.0, 5);
    let rubble = smoothstep(-0.12, 0.28, mask(s + 31, p, 2_600.0, 4) + smoothstep(2_600.0, 5_400.0, high) * 0.45 - 0.22) * (1.0 - pond);
    GillyLand { shape, pond, groove, grooved, hollow, high, fresh, tone, rubble }
}

/// A block of rock `radius_m` across from its middle, 0 to 1, with flat faces:
/// `off` is how far a place is from its middle.
fn block(off: V, radius_m: f64, k: u64) -> f64 {
    let q = scale(off, 1.0 / radius_m);
    let mut x = 0.72 * length(q);
    for i in 0..6 {
        let n = [unit(k, 20 + 3 * i) - 0.5, unit(k, 21 + 3 * i) - 0.5, unit(k, 22 + 3 * i) - 0.5];
        x = x.max(dot(q, n) / length(n).max(0.05) * (1.0 + 0.35 * unit(k, 40 + i)));
    }
    let lean = 1.0 + 0.45 * dot(q, [unit(k, 50) - 0.5, unit(k, 51) - 0.5, unit(k, 52) - 0.5]);
    smoothstep(1.0, 0.62, x) * lean
}

/// Boulders of every size up to `largest_m` across, `much` (0 to 1) of all
/// there is room for: how high they stand, and how much of the ground they are.
fn boulders(seed: u64, dir: V, r: f64, largest_m: f64, sizes: u32, much: f64, detail: &mut Detail) -> (f64, f64) {
    let p = scale(dir, r);
    let (mut up, mut rock, mut wide) = (0.0f64, 0.0f64, largest_m);
    for i in 0..sizes as u64 {
        let w = detail.shown(0.6 * wide);
        // The tallest there can be of this size.
        let most = 0.5 * wide * 0.85 * 1.4;
        detail.omitted_m += most * smoothstep(0.0, 0.05, much) * (1.0 - w);
        if w > 0.0 && much > 0.0 {
            let mut here = 0.0f64;
            scattered(seed + i, dir, r, 2.6 * wide, |centre, k| {
                // Fewer, not smaller, where there are few: but none cut off.
                let share = much - 0.9 * unit(k, 3);
                if share <= 0.0 {
                    return;
                }
                let radius_m = 0.5 * wide * (0.45 + 0.55 * unit(k, 4)) * smoothstep(0.0, 0.08, share);
                let off = sub(p, scale(centre, r));
                if dot(off, off) < 1.95 * radius_m * radius_m {
                    here = here.max(block(off, radius_m, k) * radius_m * (0.45 + 0.40 * unit(k, 5)));
                }
            });
            up += w * here;
            rock = rock.max(w * smoothstep(0.02, 0.10, here / wide));
        }
        wide *= 0.5;
    }
    (up, rock)
}

fn gilly_ground(planet: &Planet, dir: V, land: &GillyLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let GillyLand { shape, pond, groove, grooved, hollow, high, fresh, tone, rubble } = *land;
    let mut h = shape.v;
    let steep = length(shape.g);
    let bare = 1.0 - pond;
    // Loose ground runs in lobes and shallow chutes.
    let wear = 0.075 * smoothstep(0.10, 0.45, steep);
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, 0.0, 340.0, 4, wear);
    h += cut + broken_where_steep(s + 41, p, 4.0, length(slope), detail.steepest(length(slope), 340.0, 4, wear), detail);
    let (small, new) = craters(s + 11, dir, r, LAW, 420.0, 9.0, detail, |_, _| 0.38);
    h += small * (0.25 + 0.75 * bare);
    let rough = 0.12 + 0.88 * bare;
    h += rough * detail.fbm(s + 12, p, 260.0, 5.0, 7, 0.5);

    let (up, rock) = boulders(s + 60, dir, r, 130.0, 6, 0.80 * rubble + 0.05 * bare, detail);
    // One is in sight from nearly anywhere, on the ponds too.
    let (lone, some) = boulders(s + 80, dir, r, 26.0, 4, 0.28 + 0.10 * bare, detail);
    let (up, rock) = (up.max(lone), rock.max(some));
    h += up;
    let mut stone = rock;
    let off = sub(p, scale(*BLOCK, r));
    if dot(off, off) < 160.0 * 160.0 {
        let b = block(off, 105.0, 0x51ab);
        h += 215.0 * b * detail.shown(60.0);
        stone = stone.max(smoothstep(0.05, 0.3, b));
    }
    if dot(off, off) < 3e3 * 3e3 {
        detail.omitted_m += 215.0 * 1.3 * (1.0 - detail.shown(60.0));
    }

    let frayed = Frayed::at(s + 61, p, 420.0, detail);
    let dark = frayed.edge(smoothstep(0.02, 0.30, tone + 0.15 * hollow), 0.5);
    let red = frayed.edge(smoothstep(-0.02, -0.30, tone), 0.5);
    let dust = frayed.edge(smoothstep(0.25, 0.85, pond), 0.35);
    let m = Cover::of(0)
        .lay(3, 0.75 * dark)
        .lay(5, 0.55 * red)
        .lay(6, 0.35 * rubble)
        .lay(2, 0.55 * smoothstep(0.35, 0.7, steep) + 0.55 * fresh.max(0.7 * new))
        .lay(7, 0.7 * groove)
        .lay(1, 0.9 * dust)
        .lay(6, 0.9 * stone)
        .weights();
    let zone = if pond > 0.6 {
        3
    } else if grooved > 0.5 {
        4
    } else if hollow > 0.45 {
        1
    } else if high > 3_100.0 {
        2
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
