//! Pol: a grain of pollen the size of a moon. Its yellow crust of sulphur and
//! ice has shrunk in the cold and buckled into high thin ridges that run round
//! it and meet, and gas on its way out has left spines of stone, most along
//! the ridges and in thickets. Between them the ground is a sponge (as
//! Hyperion's is): sharp deep pits with dark red floors, and smooth pans of
//! yellow dust to land on.

use std::sync::LazyLock;

use crate::landform::{craters, scattered, CraterLaw, Craters};
use crate::math::{add, direction, dot, hash, length, mask, mask_field, noise, ranges, scale, smoothstep, sub, unit, warp_field, Detail, Field, V};
use crate::recipe::{broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

const SEED: u64 = 0x504f_4c4c;
const RADIUS_M: f64 = 44_000.0;

pub fn pol() -> Planet {
    Planet {
        name: "Pol",
        radius_m: RADIUS_M,
        max_level: 11,
        sea: None,
        air: None,
        seed: SEED,
        max_relief_m: 10_000.0,
        dark_rock: false,
        zones: &["Pitted Ground", "Dust Pans", "Great Ridges", "Thickets"],
        palette: [
            // Pollen yellow, orange dust, pale sulphur, the grey green of the
            // ridges, rock, ochre, spines, the floors of pits.
            [0.300, 0.222, 0.100],
            [0.300, 0.172, 0.064],
            [0.420, 0.345, 0.185],
            [0.198, 0.205, 0.120],
            [0.250, 0.205, 0.115],
            [0.205, 0.112, 0.064],
            [0.330, 0.275, 0.160],
            [0.110, 0.064, 0.036],
        ],
        surface: pol_surface,
        surfaces: |planet, grid| surfaces(planet, grid, pol_land, pol_ground),
        source: include_bytes!("pol.rs"),
    }
}

/// The ridges' crest lines (latitude, longitude, how high there, km).
const LINES: &[&[(f64, f64, f64)]] = &[
    // Along the equator for most of the way round.
    &[(0.0, -155.0, 1.6), (-3.0, -145.0, 2.6), (8.0, -130.0, 2.9), (12.0, -118.0, 2.5), (5.0, -95.0, 3.0), (0.0, -80.0, 3.2), (1.0, -40.0, 2.4), (2.0, -10.0, 2.0), (-3.0, 20.0, 2.6), (-15.0, 40.0, 3.3), (-20.0, 55.0, 3.6), (-38.0, 60.0, 2.8)],
    &[(8.0, -130.0, 2.9), (15.0, -130.0, 2.4), (28.0, -135.0, 1.2)],
    // The straightest of them, due south.
    &[(0.0, -82.0, 3.2), (-10.0, -83.0, 3.0), (-30.0, -90.0, 3.3), (-55.0, -95.0, 2.6)],
    // Round the south.
    &[(-35.0, -170.0, 1.2), (-38.0, -150.0, 2.5), (-52.0, -143.0, 2.8), (-62.0, -125.0, 2.6), (-63.0, -95.0, 3.0), (-62.0, -70.0, 1.6)],
    &[(-57.0, -75.0, 1.8), (-45.0, -50.0, 2.4), (-42.0, -25.0, 2.6), (-38.0, -8.0, 1.4)],
    &[(-42.0, 3.0, 1.6), (-47.0, 18.0, 2.9), (-45.0, 38.0, 2.8), (-35.0, 55.0, 2.9), (-45.0, 80.0, 2.7), (-47.0, 105.0, 2.8), (-42.0, 122.0, 2.8), (-25.0, 125.0, 2.2), (-15.0, 105.0, 3.0)],
    // The tangle in the east.
    &[(-20.0, 55.0, 3.6), (-5.0, 75.0, 2.2), (-2.0, 95.0, 2.8), (-15.0, 105.0, 3.0)],
    &[(-2.0, 95.0, 2.8), (10.0, 100.0, 2.7), (25.0, 110.0, 2.9), (35.0, 110.0, 3.2), (28.0, 128.0, 2.8), (15.0, 142.0, 2.6), (0.0, 130.0, 2.4), (-10.0, 115.0, 2.7)],
    // A ring not quite closed, and what runs down from it.
    &[(30.0, -4.0, 1.4), (38.0, 0.0, 2.6), (45.0, -2.0, 2.5), (49.0, 12.0, 3.1), (48.0, 25.0, 2.9), (38.0, 32.0, 1.8)],
    &[(30.0, 0.0, 1.6), (10.0, 10.0, 2.2), (-3.0, 20.0, 2.6)],
    &[(22.0, 56.0, 1.2), (12.0, 54.0, 2.4), (0.0, 45.0, 2.4), (-15.0, 40.0, 3.3)],
    // The north.
    &[(60.0, -165.0, 1.2), (65.0, -150.0, 2.4), (68.0, -120.0, 2.9), (63.0, -95.0, 2.6), (45.0, -85.0, 2.4), (35.0, -70.0, 2.8), (25.0, -60.0, 2.9), (5.0, -65.0, 2.5), (0.0, -72.0, 2.9)],
    &[(58.0, 72.0, 1.6), (63.0, 85.0, 3.2), (60.0, 100.0, 2.6), (45.0, 112.0, 2.7), (35.0, 110.0, 3.2)],
    // Two short ones, and the highest of all in the far south.
    &[(27.0, 160.0, 1.6), (15.0, 165.0, 2.8), (5.0, 178.0, 2.7), (0.0, -176.0, 1.4)],
    &[(-50.0, 157.0, 1.8), (-62.8, 164.6, 4.9), (-73.0, 176.0, 2.6)],
];
struct Leg {
    from: V,
    along: V,
    per: f64,
    middle: V,
    reach: f64,
    high_m: [f64; 2],
}
static LEGS: LazyLock<Vec<Leg>> = LazyLock::new(|| {
    let leg = |w: &[(f64, f64, f64)]| {
        let (from, to) = (direction(w[0].0, w[0].1), direction(w[1].0, w[1].1));
        let along = sub(to, from);
        let middle = scale(add(from, to), 0.5);
        Leg { from, along, per: 1.0 / dot(along, along), middle, reach: 0.5 * length(along) + 2.2 * WIDE_M / RADIUS_M, high_m: [w[0].2 * 1e3, w[1].2 * 1e3] }
    };
    LINES.iter().flat_map(|line| line.windows(2).map(leg)).collect()
});
/// Half as wide as a ridge 3 km high is at its foot.
const WIDE_M: f64 = 7_000.0;

/// How high the great ridges stand: thin on top and spread at the foot, their
/// slope nothing where they end. And how near a crest it is, 0 to 1.
fn great_ridges(p: V, r: f64) -> (Field, f64) {
    let q = scale(p, 1.0 / length(p));
    let (mut up, mut crest) = (Field::flat(0.0), 0.0f64);
    for l in LEGS.iter() {
        let from_middle = sub(q, l.middle);
        if dot(from_middle, from_middle) > l.reach * l.reach {
            continue;
        }
        let t = dot(sub(q, l.from), l.along) * l.per;
        let on = add(l.from, scale(l.along, t.clamp(0.0, 1.0)));
        let off = sub(q, scale(on, 1.0 / length(on)));
        const ROUND_M: f64 = 160.0;
        let d = (dot(off, off) * r * r + ROUND_M * ROUND_M).sqrt();
        let away = Field { v: d - ROUND_M, g: scale(off, r / d) };
        let high = Field { v: t, g: scale(l.along, l.per / r) }.step(0.0, 1.0) * (l.high_m[1] - l.high_m[0]) + l.high_m[0];
        // As steep whatever its height: a low one is narrow.
        let wide = high * (WIDE_M / 3_000.0);
        if away.v >= wide.v {
            continue;
        }
        let x = away.v / wide.v;
        let t = Field { v: 1.0 - x, g: scale(sub(scale(wide.g, x), away.g), 1.0 / wide.v) };
        let ridge = high * t.map(t.v * t.v * (0.45 + 0.55 * t.v), t.v * (0.9 + 1.65 * t.v));
        crest = crest.max(t.v);
        // Where two meet they are one.
        let round = 500.0f64.min(4.0 * ridge.v).min(4.0 * up.v);
        up = if round > 0.0 { up.over(ridge, round) } else { up.max(ridge) };
    }
    (up, crest)
}

const LAW: CraterLaw = CraterLaw { complex_m: 60_000.0, wear: 0.50 };
/// The sponge's pits: the largest, and those between.
pub fn pol_craters(planet: &Planet) -> [Craters; 2] {
    let large = Craters { seed: planet.seed + 20, law: LAW, largest_m: 6_000.0, smallest_m: 1_700.0, kept: (0.7, 0.7) };
    [large, Craters { seed: planet.seed + 21, largest_m: 1_700.0, smallest_m: 420.0, kept: (0.55, 0.55), ..large }]
}
/// How high the dust lies in the pans.
const PAN_M: f64 = 480.0;

fn pol_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = pol_land(planet, dir, detail);
    pol_ground(planet, dir, &land, detail)
}

land! {
    /// Pol with all but its smallest pits, and without its spines.
    PolLand { crest, pan, floors, fresh, thicket, tone, ribs }
}

fn pol_land(planet: &Planet, dir: V, detail: &mut Detail) -> PolLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let bent = warp_field(s + 1, p, 10_500.0, 3_300.0, 4);
    let (ridge, crest) = great_ridges(bent.at, r);
    // They rise and sink along their length, and are crags on top.
    let w = detail.shown(800.0);
    let crags = ranges(s + 4, p, 3_300.0, 3) * (0.34 * w) + 0.12 * (1.0 - w);
    let ridge = bent.back(ridge);
    let ridge = ridge * (mask_field(s + 5, p, 9_000.0, 2, 0.5) * 0.75 + 0.85) + ridge * crags;
    detail.omitted_m += 0.34 * ridge.v * (1.0 - w);
    // Lesser buckles between the ridges, and wide low places.
    let wide = mask_field(s + 2, p, 21_000.0, 2, 0.45);
    let bowed = warp_field(s + 6, p, 14_000.0, 3_000.0, 1);
    let ribs = bowed.back(ranges(s + 3, bowed.at, 10_500.0, 2));
    // Crags on those too, which from afar are only noise.
    let w = detail.shown(400.0);
    let ribs = ribs + ribs * ranges(s + 7, p, 2_500.0, 2) * (0.34 * w) + ribs * (0.12 * (1.0 - w));
    detail.omitted_m += 700.0 * (1.0 - w);
    let mut shape = ridge + wide * 1_500.0 + ribs * (wide.step(-0.40, 0.20) * 1_780.0 + 640.0) + 300.0;
    let (mut floors, mut fresh) = (0.0f64, 0.0f64);
    let spared = 1.0 - 0.75 * smoothstep(0.45, 0.85, crest);
    for (i, pits) in pol_craters(planet).iter().enumerate() {
        let (up, new, floor) = pits.at(dir, r, detail, |_, _| 0.72);
        shape = shape + up * (spared * [0.8, 0.85][i]);
        floors = floors.max(floor * spared);
        fresh = fresh.max(new * spared);
    }
    // Dust in the lowest places: it buries pits and runs up to the ridges.
    let pan = smoothstep(-40.0, 130.0, PAN_M - shape.v);
    shape = shape.over(Field::flat(PAN_M), 330.0);
    floors *= 1.0 - pan;
    let tone = mask(s + 30, p, 16_000.0, 5);
    let thicket = smoothstep(0.16, 0.42, mask(s + 31, p, 7_500.0, 3) + 0.22 * smoothstep(0.3, 0.8, crest)) * (1.0 - pan);
    PolLand { shape, crest, pan, floors, fresh, thicket, tone, ribs: ribs.v }
}

/// A stem of stone, 0 to 1 high, `q` from the middle of its foot in radii of
/// it: flaring below and blunt on top, its top bent over to one side, though
/// none can overhang. `k` makes it unlike the next, and breaks some off.
fn stem(q: V, dir: V, k: u64) -> f64 {
    let d2 = dot(q, q);
    if d2 >= 1.0 {
        return 0.0;
    }
    let bent = [unit(k, 20) - 0.5, unit(k, 21) - 0.5, unit(k, 22) - 0.5];
    let bent = scale(sub(bent, scale(dir, dot(bent, dir))), 0.9);
    // Knuckles and flutes, none at the edge.
    let knobs = 0.34 * noise(k, scale(q, 2.6)) * (1.0 - d2);
    // The higher, the farther its middle is over.
    let mut t = 1.0 - d2.sqrt();
    for _ in 0..3 {
        t = (1.0 - length(sub(q, scale(bent, t * t)))).max(0.0);
    }
    let t = (t + knobs * t).clamp(0.0, 1.0);
    let up = t * t * (1.9 - 0.9 * t);
    // Three in ten have lost their top, and what is left ends in a slant.
    if unit(k, 23) < 0.3 {
        let end = 0.25 + 0.45 * unit(k, 24) + 0.35 * dot(q, bent);
        let over = smoothstep(-0.05, 0.05, up - end);
        return up + (end.min(up) + 0.12 * (up - end).max(0.0) - up) * over;
    }
    up
}

/// Spines of stone up to `tallest_m` high, alone or in clumps; `much` (0 to 1)
/// of all there is room for, and `small` of those no taller than a house.
/// How high they stand, and how much of the ground they are.
#[allow(clippy::too_many_arguments)]
fn spines(seed: u64, dir: V, r: f64, tallest_m: f64, sizes: u32, much: f64, small: f64, detail: &mut Detail) -> (f64, f64) {
    let p = scale(dir, r);
    let (mut up, mut stone, mut tall) = (0.0f64, 0.0f64, tallest_m);
    for i in 0..sizes as u64 {
        // How far the widest reaches.
        let wide = 0.46 * tall;
        let much = if tall < 40.0 { much.max(small) } else { much };
        let w = detail.shown(0.7 * wide);
        detail.omitted_m += tall * smoothstep(0.0, 0.05, much) * (1.0 - w);
        if w > 0.0 && much > 0.0 {
            let mut here = 0.0f64;
            scattered(seed + i, dir, r, 2.7 * wide, |centre, k| {
                let share = much - 0.95 * unit(k, 3);
                if share <= 0.0 {
                    return;
                }
                let off = sub(p, scale(centre, r));
                if dot(off, off) >= 1.7 * wide * wide {
                    return;
                }
                // Many low, few tall.
                let tallness = 0.30 + 0.70 * unit(k, 4);
                let high = tall * tallness * smoothstep(0.0, 0.10, share);
                let radius_m = wide * (0.50 + 0.45 * unit(k, 5)) * tallness.sqrt();
                here = here.max(high * stem(scale(off, 1.0 / radius_m), dir, k));
                // Others grew from the same root.
                let more = [0, 0, 1, 1, 2, 3][(unit(k, 7) * 5.999) as usize];
                for j in 0..more {
                    let way = [unit(k, 30 + 3 * j) - 0.5, unit(k, 31 + 3 * j) - 0.5, unit(k, 32 + 3 * j) - 0.5];
                    let way = sub(way, scale(dir, dot(way, dir)));
                    let part = 0.35 + 0.30 * unit(k, 50 + j);
                    let off = sub(off, scale(way, 0.72 * radius_m / length(way).max(0.05)));
                    here = here.max(high * (part + 0.1) * stem(scale(off, 1.0 / (part * radius_m)), dir, hash(k, j as i64, 0, 0)));
                }
            });
            up = up.max(w * here);
            stone = stone.max(w * smoothstep(0.03, 0.12, here / tall));
        }
        tall *= 0.5;
    }
    (up, stone)
}

fn pol_ground(planet: &Planet, dir: V, land: &PolLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let PolLand { shape, crest, pan, floors, mut fresh, thicket, tone, ribs } = *land;
    let steep = length(shape.g);
    let bare = 1.0 - pan;
    let mut h = shape.v;
    let wear = 0.075 * smoothstep(0.15, 0.55, steep);
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, 0.0, 700.0, 5, wear);
    h += cut + broken_where_steep(s + 41, p, 9.0, length(slope), detail.steepest(length(slope), 700.0, 5, wear), detail);
    let (small, new) = craters(s + 11, dir, r, LAW, 400.0, 9.0, detail, |_, _| 0.55);
    h += small * (0.15 + 0.85 * bare);
    fresh = fresh.max(0.5 * new * bare);
    h += (0.12 + 0.88 * bare) * detail.fbm(s + 12, p, 700.0, 13.0, 9, 0.5);
    // Crowds of small ones where the ridges begin to rise.
    let foot = smoothstep(0.02, 0.15, crest.max(0.7 * ribs - 0.15)) * smoothstep(0.60, 0.35, crest) * smoothstep(-0.10, 0.15, mask(s + 62, p, 2_400.0, 2));
    let (up, stone) = spines(s + 60, dir, r, 270.0, 7, 0.75 * thicket + 0.07 * smoothstep(0.55, 0.9, crest) * bare + 0.015 * bare, 0.34 * foot * bare, detail);
    h += up;

    let frayed = Frayed::at(s + 61, p, 800.0, detail);
    let orange = frayed.edge(smoothstep(0.02, 0.32, tone), 0.5);
    let ochre = frayed.edge(smoothstep(-0.06, -0.34, tone), 0.5);
    let green = frayed.edge(smoothstep(0.30, 0.95, crest + 0.9 * (ribs - 0.30) + 0.5 * tone), 0.6);
    let dust = frayed.edge(pan, 0.4);
    let m = Cover::of(0)
        .lay(1, 0.70 * orange)
        .lay(5, 0.65 * ochre)
        .lay(3, 0.72 * green)
        .lay(3, 0.35 * smoothstep(0.45, 0.9, steep))
        .lay(2, 0.55 * fresh)
        .lay(7, 0.85 * frayed.edge(floors, 0.3))
        .lay(2, 0.62 * dust)
        .lay(6, 0.9 * stone)
        .weights();
    let zone = if thicket > 0.45 {
        3
    } else if crest > 0.48 {
        2
    } else if pan > 0.3 {
        1
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
