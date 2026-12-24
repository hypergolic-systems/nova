//! Moho: what is left of a world that shrank as it cooled, next to the Sun.
//!
//! Its crust is too large for it and has broken: great scarps, hundreds of
//! kilometres long and lobed like spilt batter, run over plains and craters
//! alike, steep before and gentle behind. Copper-brown country lies between a
//! broken upland in the north and a sheet of old lava in the south; dark lava
//! fills the basins. At the north pole stands the vent the last of its gas
//! blew out of, in a ring of orange ash: the Mohole. And here and there the
//! Sun has eaten bright hollows into the floors of craters.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, CraterLaw, Craters};
use crate::math::{cross, direction, dot, length, lerp, mask, mask_field, noise, normalize, ranges, noise_field, scale, smoothstep, sub, warp, warp_field, Detail, Field, Highest, V};
use crate::planets::path::{far_rays, Path};
use crate::recipe::{self, broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn moho() -> Planet {
    Planet {
        name: "Moho",
        radius_m: 250_000.0,
        max_level: 13,
        sea: None,
        air: None,
        seed: 0x4d4f_484f,
        max_relief_m: 12_000.0,
        dark_rock: false,
        zones: &["Midlands", "Northern Uplands", "Lowlands", "Southern Plains", "Great Scarp", "Northern Sinkhole", "Canyon", "Rayed Crater", "Mohole"],
        palette: [
            // Copper-brown country, dark lava, new ejecta, the darkest and
            // oldest ground, rock, ash, pale upland, hollows.
            [0.158, 0.095, 0.059],
            [0.050, 0.040, 0.037],
            [0.360, 0.270, 0.200],
            [0.078, 0.051, 0.037],
            [0.150, 0.102, 0.074],
            [0.270, 0.122, 0.048],
            [0.245, 0.166, 0.112],
            [0.300, 0.305, 0.305],
        ],
        surface: moho_surface,
        surfaces: |planet, grid| surfaces(planet, grid, moho_land, moho_ground),
        source: concat!(include_str!("moho.rs"), include_str!("path.rs"), include_str!("mohole.rs")).as_bytes(),
    }
}

/// Basins the lava lies in: latitude, longitude, radius in km, and how high
/// the mountains round it stand.
const BASINS: [(f64, f64, f64, f64); 17] = [
    (24.7, 25.2, 84.0, 1.0),
    (41.0, -98.0, 54.0, 0.6),
    (31.0, -113.0, 38.0, 0.3),
    (-24.5, 50.4, 56.0, 0.7),
    (-28.0, -174.0, 96.0, 0.8),
    (60.0, -125.0, 38.0, 0.4),
    (14.0, -151.0, 33.0, 0.5),
    (9.0, -20.0, 30.0, 0.8),
    (9.0, 128.0, 29.0, 0.9),
    (-24.0, 141.0, 33.0, 0.7),
    (-35.0, -17.0, 28.0, 0.9),
    (18.0, 78.0, 20.0, 0.6),
    (-3.0, 99.0, 26.0, 0.4),
    (68.0, 22.0, 30.0, 0.3),
    (1.0, 52.0, 18.0, 0.5),
    (52.0, -5.0, 24.0, 0.4),
    (54.0, 84.0, 22.0, 0.5),
];
static MOHO_BASINS: LazyLock<Vec<(V, f64, f64)>> = LazyLock::new(|| BASINS.iter().map(|b| (direction(b.0, b.1), b.2 * 1e3, b.3)).collect());
/// How far a basin's outline strays, of its radius.
const RAGGED: f64 = 0.34;

/// The round pit near the north pole, whose floor is as low as the lava.
static SINKHOLE: LazyLock<V> = LazyLock::new(|| direction(76.6, -88.8));
const SINKHOLE_M: f64 = 23_500.0;

/// A scarp the shrinking crust pushed up: a thrust, whose upper side came
/// over the lower.
struct Scarp {
    middle: V,
    /// Along it, and across it to its upper side.
    along: V,
    across: V,
    /// Half its length, m.
    long_m: f64,
    height_m: f64,
    /// How much it curves, per metre; the upper side is on the outside.
    curve: f64,
}
static SCARPS: LazyLock<Vec<Scarp>> = LazyLock::new(|| {
    // Latitude, longitude, the way it runs in degrees from north (its upper
    // side is on the right), half its length in km, its height, and the
    // radius it curves with in km.
    [
        (-9.0, -72.0, 25.0, 105.0, 1_900.0, 260.0),
        (-8.0, 8.0, 150.0, 80.0, 1_400.0, -220.0),
        (28.0, -58.0, 330.0, 75.0, 1_500.0, 180.0),
        (-47.0, 25.0, 70.0, 90.0, 1_500.0, 240.0),
        (-22.0, 96.0, 200.0, 85.0, 1_600.0, 200.0),
        (30.0, 152.0, 20.0, 95.0, 1_700.0, -240.0),
        (-48.0, -95.0, 285.0, 85.0, 1_400.0, 200.0),
        (-2.0, -128.0, 185.0, 70.0, 1_300.0, 170.0),
        (36.0, 62.0, 110.0, 60.0, 1_200.0, 200.0),
        (-70.0, 130.0, 40.0, 90.0, 900.0, 260.0),
        (-52.0, 165.0, 120.0, 65.0, 1_100.0, 180.0),
        (21.0, 34.0, 15.0, 55.0, 550.0, 160.0),
        (-31.0, -165.0, 340.0, 60.0, 650.0, 180.0),
    ]
    .iter()
    .map(|&(lat, lon, way, long_km, height_m, curve_km)| {
        let middle = direction(lat, lon);
        let east = normalize([-middle[1], middle[0], 0.0]);
        let north = cross(middle, east);
        let (s, c) = (libm::sin(f64::to_radians(way)), libm::cos(f64::to_radians(way)));
        let turned = |a: f64, b: f64| -> V { std::array::from_fn(|k| north[k] * a + east[k] * b) };
        Scarp { middle, along: turned(c, s), across: turned(-s, c), long_m: long_km * 1e3, height_m, curve: 1e-3 / (2.0 * curve_km) }
    })
    .collect()
});
/// How far a scarp's lobes reach out before it, m; how wide its face is; and
/// how far behind its brink the ground is down again.
const LOBES_M: f64 = 11_000.0;
const FACE_M: f64 = 3_000.0;
const BEHIND_M: f64 = 42_000.0;

/// What the scarps raise, and how much of a place is their face.
fn scarps(seed: u64, dir: V, p: V) -> (Field, f64) {
    let (mut up, mut face) = (Highest::default(), 0.0f64);
    let mut lobes = None;
    for f in SCARPS.iter() {
        if dot(dir, f.middle) <= 0.0 {
            continue;
        }
        let u = Field { v: dot(p, f.along), g: f.along };
        if u.v.abs() >= f.long_m {
            continue;
        }
        let v = Field { v: dot(p, f.across), g: f.across } + u * u * f.curve;
        // The lobes are from -1.6 to 1.25, and the foot reaches 1.9 faces out.
        if !(-1.9 * FACE_M - 1.25 * LOBES_M..BEHIND_M + 1.6 * LOBES_M).contains(&v.v) {
            continue;
        }
        // Lobes, blunt before and pinched between.
        let lobes = *lobes.get_or_insert_with(|| {
            let wide = mask_field(seed, p, 34_000.0, 4, 0.42);
            let cusps = mask_field(seed + 1, p, 15_000.0, 2, 0.5).rounded(0.08);
            wide * 1.15 + cusps * -0.55 + 0.1
        });
        let d = v + lobes * LOBES_M;
        // It dies away to its ends.
        let ends = u.rounded(500.0).step(f.long_m, 0.35 * f.long_m);
        let rise = d.step(-FACE_M, 0.0) * 0.86 + d.step(-1.9 * FACE_M, 0.8 * FACE_M) * 0.14;
        let up_here = rise * d.step(BEHIND_M, 0.0) * ends * f.height_m;
        face = face.max(smoothstep(-1.2 * FACE_M, -0.8 * FACE_M, d.v) * smoothstep(1_500.0, 0.0, d.v) * smoothstep(0.1, 0.4, ends.v));
        up.add(up_here);
    }
    (up.get(), face)
}

/// The cleft in the south.
static CANYON: LazyLock<Path> = LazyLock::new(|| Path::new(&[(-30.5, -142.5, 0.6), (-33.5, -139.5, 1.9), (-36.5, -141.0, 2.4), (-39.0, -139.0, 3.0), (-41.0, -141.5, 2.6), (-44.0, -143.5, 3.1), (-47.0, -141.5, 2.2), (-50.5, -143.0, 0.7)]));

const MOHO_LAW: CraterLaw = CraterLaw { complex_m: 7_500.0, wear: 0.85 };
/// Young craters whose rays still show: direction, radius, seed.
static MOHO_RAYED: LazyLock<Vec<(V, f64, u64)>> = LazyLock::new(|| [(0.5, -53.0, 7_200.0), (-37.0, 104.0, 8_800.0), (46.0, -37.0, 5_600.0)].iter().enumerate().map(|(i, &(lat, lon, radius))| (direction(lat, lon), radius, 910 + i as u64)).collect());
/// Where hollows are: direction and how far round, m. The rayed craters', the
/// middle of the greatest basin, and a few more floors.
static HOLLOWS: LazyLock<Vec<(V, f64)>> = LazyLock::new(|| [(24.7, 25.2, 9_000.0), (0.5, -53.0, 6_000.0), (-37.0, 104.0, 7_000.0), (76.6, -88.8, 15_000.0), (-35.0, -17.0, 9_000.0)].iter().map(|&(lat, lon, m)| (direction(lat, lon), m)).collect());

/// The craters older than the lava, which buried those that lay low.
pub fn moho_before(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 3, law: MOHO_LAW, largest_m: 58_000.0, smallest_m: 14_000.0, kept: (0.5, 0.5) }
}
/// The craters made since.
pub fn moho_since(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 10, law: MOHO_LAW, largest_m: 24_000.0, smallest_m: 1_400.0, kept: KEPT }
}
const KEPT: (f64, f64) = (0.10, 0.55);
/// The share of them a place still shows: roughly, for speed.
fn kept(c: V, r: f64) -> f64 {
    if c[2] < -0.86 {
        return KEPT.0;
    }
    let low = MOHO_BASINS.iter().any(|b| {
        let off = sub(c, b.0);
        dot(off, off) * r * r < b.1 * b.1
    });
    if low { KEPT.0 } else { KEPT.1 }
}

/// How far from the pole the vent and its ground reach, m.
const VENT_M: f64 = 9_000.0;
/// How high the ground at its lip is, and the bench its funnel ends in. Under
/// that it is a volume (`mohole.rs`), whose floor is at some 190 m.
const LIP_M: f64 = 5_000.0;
const BENCH_M: f64 = 990.0;
const SAG_M: f64 = 16.0;

fn moho_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = moho_land(planet, dir, detail);
    moho_ground(planet, dir, &land, detail)
}

land! {
    /// Moho with its lava, scarps and all but its small craters. The shape is
    /// as high as the ground, and slopes as it would had no lava come.
    MohoLand { north, south, flooded, shore, face, canyon, pit, fresh, floors, rayed, broad, patchy, tone, lapped, graben }
}

fn moho_land(planet: &Planet, dir: V, detail: &mut Detail) -> MohoLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let ragged = mask_field(s + 40, p, 62_000.0, 5, 0.5);
    // High in the north, low in the south.
    let up = Field { v: dir[2], g: [0.0, 0.0, 1.0 / r] } + ragged * 0.22;
    let (north, south) = (up.step(0.66, 0.90), up.step(-0.78, -0.93));
    let swell = mask_field(s + 1, p, 105_000.0, 4, 0.55);
    let mut shape = swell * 1_900.0 + 2_550.0 + north * 1_950.0 + south * -2_300.0;

    // Basins, each with a broken ring of mountains.
    let (mut low, mut rings) = (Highest::default(), Highest::default());
    for &(centre, radius_m, ring) in MOHO_BASINS.iter() {
        let near = 1.9 * radius_m / r;
        if dot(dir, centre) < 1.0 - 0.5 * near * near {
            continue;
        }
        let y = away_from(p, centre, r) * (1.0 / radius_m) + ragged * RAGGED;
        low.add(y.step(1.10, 0.72));
        rings.add(y.step(0.86, 1.04) * y.step(1.42, 1.06) * ring);
    }
    let (low, rings) = (low.get(), rings.get());
    let deep = low.under(Field::flat(1.0), 0.1);
    shape = shape.towards(Field::flat(-650.0), deep);
    // Ground broken into hills and blocks: rings, and the uplands, most of all
    // in the north and at one place in the south.
    let knobs = away_from(p, *KNOBS, r) + ragged * 60_000.0;
    let blocks = north.over(knobs.step(75_000.0, 30_000.0), 0.2);
    if blocks.v > 0.0 {
        // Lineated: drawn out one way, as if shaken along it.
        let q = warp_field(s + 63, p, 40_000.0, 7_000.0, 1);
        shape = shape + q.back(ranges(s + 64, q.at, 10_500.0, 3)) * blocks * 1_900.0 + blocks * -500.0;
    }
    let broken = swell.step(0.02, 0.30) * 0.35 + rings * 1.15;
    if broken.v > 0.0 {
        shape = shape + ranges(s + 2, p, 15_000.0, 3) * broken * 1_500.0;
    }
    let (old, _, _) = moho_before(planet).at(dir, r, detail, |_, _| 0.5);
    shape = shape + old * (1.0 - 0.6 * blocks.v);
    let hills = detail.fbm(s + 15, p, 9_500.0, 110.0, 4, 0.5);

    // Lava, to one level but for its long swells.
    let level = 210.0 + 420.0 * south.v;
    let uneven = if shape.v < level + 1_100.0 { smoothstep(level + 1_100.0, level + 200.0, shape.v) * 700.0 * mask(s + 18, p, 14_000.0, 4) } else { 0.0 };
    let mut h = shape.v + hills + uneven;
    let (mut flooded, mut shore, mut graben, mut lapped) = (0.0, 0.0, 0.0, 0.0);
    if shape.v < level + 1_250.0 {
        // Wrinkled as it was squeezed.
        let wrinkle = mask(s + 5, warp(s + 6, p, 34_000.0, 8_000.0, 2), 31_000.0, 3).abs();
        let lava = level + detail.fbm(s + 4, p, 26_000.0, 40.0, 4, 0.5) + 130.0 * smoothstep(0.045, 0.0, wrinkle);
        flooded = smoothstep(-30.0, 110.0, lava - h);
        shore = smoothstep(500.0, 40.0, lava - h);
        // How far in dust from the shore has come: hardly at all in places.
        lapped = smoothstep(860.0, 60.0, lava - h);
        let k = (0.5 + (lava - h) / 180.0).clamp(0.0, 1.0);
        h = lerp(h, lava, k) + 90.0 * k * (1.0 - k);
        shape = shape * (1.0 - k);
        // The middle of the greatest basin rose again and split like a star.
        let star = star(s, p, r);
        graben = star * k;
        h -= 260.0 * graben;
    }

    // Craters since; then the crust shrank, and its scarps cut them.
    let (young, mut fresh, floors) = moho_since(planet).at(dir, r, detail, |c, _| kept(c, r));
    fresh *= 0.35;
    shape = shape + young;
    h += young.v;
    let (thrust, face) = scarps(s + 50, dir, p);
    shape = shape + thrust;
    h += thrust.v;

    let mut canyon = 0.0;
    if let Some(inside) = CANYON.inside(p, r, 3_000.0, 9_000.0) {
        let inside = inside + mask_field(s + 60, p, 17_000.0, 5, 0.55) * 4_500.0;
        let drop = inside.step(-500.0, 1_900.0) * 0.8 + inside.step(1_500.0, 3_400.0) * 0.2;
        shape = shape + drop * -1_900.0;
        h -= 1_900.0 * drop.v;
        canyon = drop.v;
    }

    // The sinkhole: a floor of lava inside one great ring of cliffs.
    let hole = away_from(p, *SINKHOLE, r) + mask_field(s + 61, p, 13_000.0, 4, 0.5) * 3_800.0;
    let mut pit = 0.0;
    if hole.v < SINKHOLE_M + 9_000.0 {
        // Its wall slid down in two steps.
        let inside = hole.step(SINKHOLE_M, SINKHOLE_M - 5_200.0) * 0.62 + hole.step(SINKHOLE_M - 5_800.0, SINKHOLE_M - 9_500.0) * 0.38;
        let rim = hole.step(SINKHOLE_M + 9_000.0, SINKHOLE_M) * hole.step(SINKHOLE_M - 5_200.0, SINKHOLE_M);
        let floor = 150.0 + detail.fbm(s + 62, p, 6_000.0, 30.0, 3, 0.5);
        shape = (shape + rim * 350.0) * (Field::flat(1.0) - inside);
        h = lerp(h + 350.0 * rim.v, floor, inside.v);
        pit = inside.v;
    }

    let mut rayed = 0.0f64;
    for &(centre, radius, seed) in MOHO_RAYED.iter() {
        let Some(c) = recipe::rayed(seed, dir, r, centre, radius, MOHO_LAW) else { continue };
        if let Some(up) = c.up {
            shape = shape + up;
            h += up.v;
        }
        fresh = fresh.max(c.bright);
        rayed = rayed.max(c.near);
    }

    // Level ground round the vent.
    let vent = away_from(p, [0.0, 0.0, 1.0], r);
    if vent.v < VENT_M {
        let near = vent.step(VENT_M, 0.35 * VENT_M);
        h = lerp(h, LIP_M, near.v);
        shape = shape * (Field::flat(1.0) - near);
    }
    let broad = mask(s + 13, warp(s + 14, p, 80_000.0, 30_000.0, 1), 120_000.0, 4);
    let patchy = mask(s + 17, p, 27_000.0, 4);
    // One flow and the next.
    let tone = mask(s + 19, warp(s + 14, p, 80_000.0, 30_000.0, 1), 52_000.0, 5);
    MohoLand { shape: Field { v: h, g: shape.g }, north: north.v, south: south.v, flooded, shore, face, canyon, pit, fresh, floors, rayed, broad, patchy, tone, lapped, graben }
}
static KNOBS: LazyLock<V> = LazyLock::new(|| direction(-66.0, -92.0));

/// Cracks that run out from the middle of the greatest basin, 0 to 1.
fn star(seed: u64, p: V, r: f64) -> f64 {
    let centre = MOHO_BASINS[0].0;
    let away = away_from(p, centre, r);
    if away.v > 62_000.0 || away.v < 5_000.0 {
        return 0.0;
    }
    let east = normalize([-centre[1], centre[0], 0.0]);
    let north = cross(centre, east);
    const ARMS: f64 = 23.0;
    let turn = libm::atan2(dot(away.g, north), dot(away.g, east)) / std::f64::consts::TAU + 0.5;
    let wander = 0.55 * mask(seed + 70, p, 24_000.0, 3);
    let at = turn * ARMS + wander;
    let nearest = libm::floor(at + 0.5);
    // The deeper of the two it lies between: near the middle the arms are
    // wider than their share of the way round, and each is a depth of its own.
    let next = if at < nearest { nearest - 1.0 } else { nearest + 1.0 };
    let deep = |arm: f64| {
        let off = (at - arm).abs() / ARMS * std::f64::consts::TAU * away.v;
        if off >= 1_050.0 {
            return 0.0;
        }
        // No two are as long.
        let lot = noise(seed + 71, [(arm as i64).rem_euclid(ARMS as i64) as f64 * 0.73 + 0.37, 0.41, 0.23]);
        let (from, to) = (9_000.0 - 5_000.0 * lot, 36_000.0 + 40_000.0 * lot);
        smoothstep(1_050.0, 420.0, off) * smoothstep(from - 3_000.0, from + 2_000.0, away.v) * smoothstep(to, 0.72 * to, away.v)
    };
    deep(nearest).max(deep(next)) * smoothstep(62_000.0, 55_000.0, away.v) * smoothstep(5_000.0, 7_000.0, away.v)
}

fn moho_ground(planet: &Planet, dir: V, land: &MohoLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let MohoLand { shape, north, south, flooded, shore, face, canyon, pit, mut fresh, floors, rayed, broad, patchy, tone, lapped, graben } = *land;
    let mut h = shape.v;
    let steep = length(shape.g);
    let wear = 0.11 * smoothstep(0.12, 0.45, steep);
    let (cut, slope) = detail.erode(s + 41, p, dir, shape.g, 0.0, 700.0, 3, wear);
    h += cut + broken_where_steep(s + 42, p, 8.0, length(slope), detail.steepest(length(slope), 700.0, 3, wear), detail);

    let vent = away_from(p, [0.0, 0.0, 1.0], r).v;
    // Ash buries small craters.
    let ash = smoothstep(52_000.0, 9_000.0, vent + 20_000.0 * patchy + 12_000.0 * broad);
    let buried = 1.0 - 0.85 * smoothstep(20_000.0, 6_000.0, vent);
    let (small, small_fresh) = craters(s + 11, dir, r, MOHO_LAW, 1_300.0, 9.0, detail, |_, _| 0.42);
    h += buried * small;
    fresh = fresh.max(0.35 * small_fresh * buried);
    h += detail.fbm(s + 12, p, 700.0, 7.5, 9, 0.5) * (1.0 - 0.5 * flooded);

    // Lava that shrank as it set, and has been baked and frozen since, is
    // cracked into plates.
    let plates = flooded.max(pit) * smoothstep(0.25, 0.10, steep);
    if plates > 0.0 {
        let crack = |k: u64, wide: f64, half: f64, detail: &mut Detail| {
            let w = detail.shown(3.0 * half);
            let deep = 0.42 * half * plates;
            detail.omitted_m += deep * (1.0 - w);
            if w <= 0.0 {
                return 0.0;
            }
            let n = noise_field(s + k, scale(p, 1.0 / wide));
            w * deep * smoothstep(half, 0.15 * half, n.map(n.v, 1.0 / wide).distance(0.45 / wide).v.abs())
        };
        let (wide, fine, finest) = (crack(30, 1_150.0, 26.0, detail), crack(31, 610.0, 15.0, detail), crack(32, 260.0, 7.0, detail));
        h -= wide.max(fine).max(finest);
    }

    // Hollows: flat pits with ragged brinks where something in the rock has
    // boiled away, bright round about.
    let mut hollow = 0.0f64;
    for &(centre, reach) in HOLLOWS.iter() {
        let off = sub(dir, centre);
        let d2 = dot(off, off) * r * r;
        if d2 < reach * reach {
            let d = d2.sqrt() / reach;
            let at = mask(s + 21, p, 1_150.0, 5) + 0.45 * mask(s + 22, p, 5_200.0, 2) - 0.19 - 0.30 * smoothstep(0.4, 1.0, d);
            let ends = smoothstep(1.0, 0.85, d);
            let w = detail.shown(500.0);
            detail.omitted_m += 34.0 * (1.0 - w) * ends;
            h -= 34.0 * w * ends * smoothstep(0.02, 0.085, at);
            hollow = hollow.max(ends * smoothstep(-0.06, 0.06, at));
        }
    }

    // The vent itself: a funnel down to a bench, which sags to the hole in it.
    if vent < 3_200.0 {
        let round = scale([p[0], p[1], 0.0], 1.0 / vent.max(1.0));
        let grow = smoothstep(0.0, 300.0, vent);
        let lobed = vent * (1.0 + grow * (0.07 * noise(s + 80, scale(round, 1.7)) + 0.035 * noise(s + 81, scale(round, 5.3))));
        let w = detail.shown(1_600.0);
        let deep = 0.12 * smoothstep(2_400.0, 800.0, lobed) + 0.88 * smoothstep(880.0, 210.0, lobed);
        detail.omitted_m += (1.0 - w) * (LIP_M - BENCH_M + SAG_M) * smoothstep(3_200.0, 2_400.0, vent) + 0.02 * (LIP_M - BENCH_M) * w * smoothstep(0.0, 0.1, deep) * (1.0 - detail.shown(300.0));
        // What lies on the bench is small.
        h = lerp(h, LIP_M + (h - LIP_M) * lerp(1.0, 0.12, deep) - (LIP_M - BENCH_M) * deep - SAG_M * smoothstep(230.0, 70.0, vent), w);
    }

    let fray = Frayed::at(s + 90, p, 4_200.0, detail);
    // Dust on dust has no hard edge: that is for lava.
    let soft = |share: f64, much: f64| lerp(share, fray.edge(share, much), 0.35);
    let pale = soft(smoothstep(-0.04, 0.24, broad + 0.35 * patchy + 0.10 * north), 0.5);
    let dark = soft(smoothstep(-0.02, -0.26, broad + 0.35 * patchy), 0.5) * (1.0 - 0.6 * north);
    let lava = fray.edge(flooded * lerp(1.0, 0.72, shore * smoothstep(-0.1, 0.3, patchy)), 0.6);
    let lava = lava.max(smoothstep(0.75, 1.0, pit)) * (1.0 - 0.35 * graben);
    let old_lava = lava * smoothstep(-0.12, 0.16, tone + 0.25 * patchy + 0.15 * south);
    // Dust from the hills lies on it, far in here and not at all there.
    let dusted = lava * smoothstep(0.35, 0.95, lapped + 0.9 * tone + 0.35 * patchy) * (1.0 - pit);
    // And what the last great blows threw out lies on everything.
    let thrown = MOHO_RAYED.iter().map(|&(centre, radius, seed)| far_rays(seed + 40, dir, r, centre, 34.0 * radius)).fold(0.0, f64::max);
    let bare = smoothstep(0.10, 0.40, steep).max(0.8 * face);
    let m = Cover::of(0)
        .lay(3, 0.75 * dark)
        .lay(6, 0.75 * pale)
        .lay(3, 0.55 * floors)
        .lay(6, 0.7 * bare)
        .lay(1, lava)
        .lay(3, 0.70 * old_lava)
        .lay(0, 0.62 * dusted)
        .lay(5, 0.92 * ash)
        .lay(2, (0.80 * fresh).max(0.42 * thrown))
        .lay(7, 0.80 * hollow)
        .weights();
    let zone = if vent < 26_000.0 {
        8
    } else if rayed > 0.5 {
        7
    } else if pit > 0.4 {
        5
    } else if canyon > 0.4 {
        6
    } else if face > 0.5 {
        4
    } else if flooded > 0.5 {
        if south > 0.3 { 3 } else { 2 }
    } else if north > 0.5 {
        1
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
