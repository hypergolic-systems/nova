//! Bop: a splinter of something larger, dark brown and never pulled round.
//! Great blows have split flat faces off it, which meet in long sharp ridges;
//! down is towards its middle, so each face is a bowl, with what fell from its
//! sides lying level at the bottom. Later blows have battered all of it. It is
//! hard to land on, but for those floors; one crater, not old, has thrown pale
//! dust over a quarter of it.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, scattered, CraterLaw, Craters};
use crate::math::{add, cross, direction, dot, hash, length, mask, mask_field, noise, normalize, ranges, scale, smoothstep, sub, turn, unit, warp_field, Detail, Field, V};
use crate::recipe::{self, broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

const SEED: u64 = 0x424f_5000;
const RADIUS_M: f64 = 65_000.0;

pub fn bop() -> Planet {
    Planet {
        name: "Bop",
        radius_m: RADIUS_M,
        max_level: 11,
        sea: None,
        air: None,
        seed: SEED,
        max_relief_m: 30_000.0,
        dark_rock: false,
        zones: &["Slopes", "Peaks", "Ridges", "Valley", "Poles", "Pale Crater"],
        palette: [
            // Brown dust, what lies in the valleys, the pale crater's dust, red
            // brown, rock, old dark ground, bare tops, the floors of craters.
            [0.052, 0.037, 0.028],
            [0.033, 0.026, 0.022],
            [0.190, 0.165, 0.145],
            [0.068, 0.040, 0.025],
            [0.088, 0.066, 0.052],
            [0.036, 0.027, 0.022],
            [0.094, 0.074, 0.060],
            [0.023, 0.018, 0.016],
        ],
        surface: bop_surface,
        surfaces: |planet, grid| surfaces(planet, grid, bop_land, bop_ground),
        source: include_bytes!("bop.rs"),
    }
}

/// The faces: which way each lies, how high its middle is above the radius,
/// m, and how deep what fell into it lies there, 0 for one that has none.
static FACES: LazyLock<Vec<(V, f64, f64)>> = LazyLock::new(|| {
    [
        // The valleys.
        (38.0, -139.0, 2_500.0, 420.0),
        (6.0, -152.0, 4_200.0, 360.0),
        (62.0, -98.0, 4_300.0, 330.0),
        (6.0, -98.0, 4_700.0, 380.0),
        (24.0, 27.0, 4_000.0, 420.0),
        (-13.0, 4.0, 4_800.0, 360.0),
        (-58.0, 126.0, 3_900.0, 420.0),
        (4.0, 92.0, 6_300.0, 0.0),
        (60.0, -28.0, 6_100.0, 260.0),
        (21.0, 171.0, 5_600.0, 300.0),
        (-22.0, -160.0, 6_200.0, 300.0),
        // Higher ones, bare to the bottom.
        (-8.0, -49.0, 10_800.0, 0.0),
        (38.0, -88.0, 14_500.0, 0.0),
        (34.0, -40.0, 14_800.0, 0.0),
        (-42.0, -122.0, 12_800.0, 0.0),
        (-50.0, -66.0, 14_000.0, 0.0),
        (-49.0, -12.0, 13_600.0, 0.0),
        (-33.0, 48.0, 13_200.0, 0.0),
        (-23.0, 84.0, 10_200.0, 0.0),
        (-3.0, 134.0, 11_600.0, 0.0),
        (-27.0, 159.0, 13_300.0, 0.0),
        (44.0, 82.0, 11_400.0, 0.0),
        (39.0, 128.0, 12_600.0, 0.0),
        (68.4, 117.0, 12_300.0, 0.0),
        (74.0, 25.0, 12_900.0, 0.0),
        (46.0, 60.0, 14_600.0, 0.0),
        (-74.0, -170.0, 9_800.0, 0.0),
        (-77.0, 60.0, 13_800.0, 0.0),
        (-52.0, -174.0, 11_700.0, 0.0),
        (4.0, 58.0, 13_900.0, 0.0),
        (52.0, 178.0, 11_200.0, 0.0),
    ]
    .iter()
    .map(|&(lat, lon, height_m, fallen_m)| (direction(lat, lon), height_m, fallen_m))
    .collect()
});
/// Where what fell lies: the lowest place of a face, and the level it is filled
/// to, well below where the ground round it would let it run out.
static FLOORS: LazyLock<Vec<(V, f64)>> = LazyLock::new(|| {
    let ground = |d: V| faces(SEED, scale(d, RADIUS_M), RADIUS_M).0.v;
    let round = |n: V, out_m: f64, k: usize, of: usize| {
        let east = normalize([-n[1], n[0], 0.0]);
        let (c, s) = turn(k as f64 / of as f64);
        normalize(add(n, scale(add(scale(east, c), scale(cross(n, east), s)), out_m / RADIUS_M)))
    };
    let valleys = FACES.iter().filter(|(_, _, deep_m)| *deep_m > 0.0);
    valleys
        .map(|&(n, _, deep_m)| {
            // Downhill, in ever shorter steps.
            let (mut at, mut step_m) = (n, 4_000.0);
            while step_m > 100.0 {
                let next = (0..12).map(|k| round(at, step_m, k, 12)).min_by(|a, b| ground(*a).total_cmp(&ground(*b)));
                match next {
                    Some(next) if ground(next) < ground(at) => at = next,
                    _ => step_m *= 0.5,
                }
            }
            let rim = (0..24).map(|k| ground(round(at, FLOOR_M, k, 24))).fold(f64::MAX, f64::min);
            (at, ground(at) + deep_m.min(0.6 * (rim - ground(at))))
        })
        .collect()
});
/// No floor reaches farther than this from its middle.
const FLOOR_M: f64 = 11_000.0;
static PALE: LazyLock<V> = LazyLock::new(|| direction(4.6, 92.0));
const PALE_M: f64 = 5_200.0;
/// Where stock's dead Kraken lies. Stock puts it 13 949.7 m up whatever the
/// ground, its middle a little above stock's ground: so the shelf is there.
static SHELF: LazyLock<V> = LazyLock::new(|| direction(68.429, 116.990));
const SHELF_M: f64 = 13_948.2;
/// Older bones, a walk to the north of it.
static BONES: LazyLock<V> = LazyLock::new(|| direction(68.729, 116.990));
const LAW: CraterLaw = CraterLaw { complex_m: 90_000.0, wear: 0.75 };
/// The great old craters, and those since.
pub fn bop_craters(planet: &Planet) -> [Craters; 2] {
    let old = Craters { seed: planet.seed + 20, law: LAW, largest_m: 34_000.0, smallest_m: 5_200.0, kept: (0.75, 0.75) };
    [old, Craters { seed: planet.seed + 21, largest_m: 5_200.0, smallest_m: 900.0, kept: (0.55, 0.55), ..old }]
}

/// How high the splinter stands, and how much lower the face that is here is
/// than the next: nothing on a ridge.
fn faces(seed: u64, p: V, r: f64) -> (Field, f64) {
    // No face is quite flat, nor any edge straight.
    let bent = mask_field(seed + 1, p, 31_000.0, 3, 0.45) * 2_600.0;
    let w = warp_field(seed + 4, p, 19_000.0, 7_000.0, 3);
    let to = normalize(w.at);
    let far = length(w.at);
    let mut low = Field::flat(1e6);
    let (mut first, mut second) = (1e6f64, 1e6f64);
    for &(n, height_m, _) in FACES.iter() {
        let c = dot(to, n);
        // Farther round it is far above any other.
        if c < 0.45 {
            continue;
        }
        let k = (r + height_m) / c;
        let face = Field { v: k - r, g: scale(sub(n, scale(to, c)), -k / (c * far)) };
        (first, second) = if face.v < first { (face.v, first) } else { (first, second.min(face.v)) };
        low = low.under(face, 3_600.0);
    }
    // The points of it are worn blunt.
    ((w.back(low) + bent).under(Field::flat(21_500.0), 6_000.0), second - first)
}

fn bop_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = bop_land(planet, dir, detail);
    bop_ground(planet, dir, &land, detail)
}

land! {
    /// Bop with all but its small craters.
    BopLand { crest, fallen, shelf, fresh, floors, pale, near, tone }
}

fn bop_land(planet: &Planet, dir: V, detail: &mut Detail) -> BopLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let (mut shape, over) = faces(s, p, r);
    let crest = smoothstep(4_200.0, 300.0, over);
    // Broken along the ridges, less down the faces, and little where what fell
    // is to lie.
    let mut bowl = Field::flat(0.0);
    for &(n, _) in FLOORS.iter() {
        if dot(dir, n) > 0.95 {
            let near = away_from(p, n, r).step(19_000.0, 9_000.0);
            bowl = bowl + near * (bowl * -1.0 + 1.0);
        }
    }
    let high = shape.step(5_500.0, 15_000.0);
    let rough = bowl * -0.9 + 1.0;
    shape = shape + (ranges(s + 2, p, 11_500.0, 3) * (high * 2_100.0 + 400.0) + mask_field(s + 3, p, 13_000.0, 3, 0.5) * 1_500.0) * rough;

    let [old, since] = bop_craters(planet);
    let (great, _, deep) = old.at(dir, r, detail, |_, _| 0.75);
    // The pale crater has wiped out what was under it, and is too young to
    // have been hit.
    let clean = away_from(p, *PALE, r).step(3.4 * PALE_M, 1.8 * PALE_M).v;
    shape = shape + great * ((1.0 - bowl.v) * (1.0 - clean));
    // What fell lies level in the bottoms, and has filled what was there.
    let mut fallen = 0.0f64;
    for &(n, level_m) in FLOORS.iter() {
        if dot(dir, n) < 0.96 {
            continue;
        }
        let level = away_from(p, n, r).step(FLOOR_M, 1.6 * FLOOR_M) * -9_000.0 + level_m;
        fallen = fallen.max(smoothstep(-70.0, 90.0, level.v - shape.v));
        shape = shape.over(level, 260.0);
    }
    let yard = away_from(p, *SHELF, r).step(3_200.0, 1_300.0);
    shape = shape.towards(Field::flat(SHELF_M), yard);

    let (young, mut fresh, floor) = since.at(dir, r, detail, |_, _| 0.55);
    // Few have hit what fell last.
    shape = shape + young * (1.0 - 0.75 * fallen) * (1.0 - yard.v) * (1.0 - clean);
    fresh *= (1.0 - 0.75 * fallen) * (1.0 - clean);
    let (mut pale, mut near) = (0.0, 0.0);
    if let Some(c) = recipe::rayed(s + 900, dir, r, *PALE, PALE_M, CraterLaw { complex_m: 7_500.0, wear: 0.8 }) {
        if let Some(up) = c.up {
            shape = shape + up;
        }
        // The finest of it went farther than the rays, and lies in drifts.
        let drifts = 0.60 + 0.9 * mask(s + 31, p, 9_000.0, 4);
        let far = 0.62 * drifts * away_from(p, *PALE, r).step(42_000.0, 7_000.0).v;
        (pale, near) = (c.bright.max(far.clamp(0.0, 1.0)), c.near);
    }
    let tone = mask(s + 30, p, 27_000.0, 5);
    BopLand { shape, crest, fallen, shelf: yard.v, fresh, floors: floor.max(0.7 * deep) * (1.0 - fallen) * (1.0 - clean), pale, near, tone }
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

/// What is left of something, half buried on the shelf: a row of ribs in pairs
/// along a bent spine, 0 to 1.
fn ribs(p: V, r: f64) -> f64 {
    let off = sub(p, scale(*BONES, r));
    if dot(off, off) > 320.0 * 320.0 {
        return 0.0;
    }
    let east = normalize([-BONES[1], BONES[0], 0.0]);
    let (x, y) = (dot(off, east), dot(off, cross(*BONES, east)));
    let y = y - 0.0011 * x * x;
    let along = smoothstep(210.0, 130.0, x.abs());
    // The spine shows here and there.
    let spine = smoothstep(10.0, 1.0, y.abs()) * smoothstep(-0.35, 0.25, noise(SEED + 72, scale(p, 1.0 / 37.0))) * 0.5;
    // Ribs lean back, are longest in the middle, and stand highest half way
    // out. Some are gone, and none is whole.
    const APART_M: f64 = 31.0;
    let t = (x + 0.35 * y.abs()) / APART_M;
    let k = hash(SEED + 71, t.floor() as i64, (y > 0.0) as i64, 0);
    let off = (t - t.floor() - 0.5).abs() * APART_M;
    let long = 78.0 * (1.0 - (x / 235.0).powi(2)).max(0.0) * (0.35 + 0.65 * unit(k, 1)).min(0.92);
    let out = y.abs() / long.max(1.0);
    let whole = smoothstep(0.12, 0.35, unit(k, 2)) * smoothstep(1.0, 0.7, out) * smoothstep(0.05, 0.45, out);
    spine.max(smoothstep(9.0, 0.5, off) * whole) * along
}

fn bop_ground(planet: &Planet, dir: V, land: &BopLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let BopLand { shape, crest, fallen, shelf, mut fresh, floors, pale, near, tone } = *land;
    let steep = length(shape.g);
    let calm = fallen.max(shelf);
    let mut h = shape.v;
    let wear = 0.07 * smoothstep(0.12, 0.50, steep);
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, 0.0, 900.0, 5, wear);
    h += cut + broken_where_steep(s + 41, p, 11.0, length(slope), detail.steepest(length(slope), 900.0, 5, wear), detail);
    let (small, new) = craters(s + 11, dir, r, LAW, 850.0, 11.0, detail, |_, _| 0.42);
    let hit = 1.0 - 0.7 * calm;
    h += small * hit;
    fresh = fresh.max(0.6 * new * hit);
    // The floors are heaps and hollows of what fell, all of them low.
    h += (1.0 - 0.8 * shelf) * (detail.fbm(s + 12, p, 1_300.0, 24.0 * (1.0 - 0.45 * fallen), 9, 0.50) + detail.broken(s + 13, p, 60.0, 2.2, 5, 0.52));

    // Some of what fell was large.
    let (up, stone) = boulders(s + 70, dir, r, 110.0, 6, 0.42 * fallen * smoothstep(-0.25, 0.25, tone + 0.1), detail);
    h += up;
    let bones = ribs(p, r);
    let w = detail.shown(12.0);
    h += 6.0 * w * bones;
    detail.omitted_m += 6.0 * (1.0 - w) * shelf;
    // Quite level under the Kraken.
    let under = smoothstep(260.0, 60.0, length(sub(p, scale(*SHELF, r))));
    h += (SHELF_M - h) * under;

    let frayed = Frayed::at(s + 60, p, 1_100.0, detail);
    let dark = frayed.edge(smoothstep(-0.02, -0.28, tone), 0.5);
    let red = frayed.edge(smoothstep(0.04, 0.30, tone), 0.5);
    let bare = frayed.edge(smoothstep(0.25, 0.95, crest * smoothstep(9_000.0, 16_000.0, shape.v) + 0.8 * tone), 0.5);
    let laid = frayed.edge(fallen, 0.4);
    // It lies thin on what is steep, and what fell since has buried it.
    let dusted = pale * smoothstep(1.1, 0.5, steep) * (1.0 - 0.6 * laid);
    let m = Cover::of(0)
        .lay(5, 0.8 * dark)
        .lay(3, 0.7 * red)
        .lay(6, 0.7 * bare)
        .lay(6, 0.45 * smoothstep(0.35, 0.8, steep))
        .lay(7, 0.75 * floors)
        .lay(1, 0.92 * laid)
        .lay(6, 0.8 * fresh)
        .lay(2, 0.85 * (0.6 * dusted + 0.4 * frayed.edge(dusted, 0.9)))
        .lay(4, 0.85 * stone)
        .lay(2, 0.7 * w * smoothstep(0.05, 0.4, bones))
        .weights();
    let zone = if near > 0.5 {
        5
    } else if dir[2].abs() > 0.915 {
        4
    } else if fallen > 0.4 {
        3
    } else if crest > 0.8 {
        2
    } else if shape.v > 14_500.0 {
        1
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
