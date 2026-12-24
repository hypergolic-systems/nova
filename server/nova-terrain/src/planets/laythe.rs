//! Laythe: an ocean kept warm from below.
//!
//! Jool's tides knead it, so it is a sea of volcanoes. A few have grown into
//! long islands of dark rock and tan sand; the oldest have emptied themselves
//! and fallen in, and stand as rings with the sea inside; small ones come up
//! in swarms, and those that died are cut down by the waves to banks just
//! under the surface with a broken ring of sand on them. It is cool: snow
//! lies on the summits and on the long islands of the north, and the poles
//! are under sea ice.
//!
//! Its large islands, its rings and its empty side lie where stock's do.
//!
//! Worth the journey: the great ring in the north, a drowned volcano sound
//! all the way round; and the banks, where there is sand to land on with
//! shallow water on both sides.

use std::sync::LazyLock;

use crate::landform::{away_from, scattered, Volcano};
use crate::math::{cross, direction, dot, length, lerp, mask, mask_field, normalize, ranges, scale, smoothstep, sub, unit, warp, warp_field, Detail, Field, Highest, V};
use crate::recipe::{broken_where_steep, dunes, land, surfaces, Cover, Frayed, DUNE_WIND};
use crate::sample::{Air, Planet, Sea, Surface};
use crate::strokes::{Belt, Strokes};

pub fn laythe() -> Planet {
    Planet {
        name: "Laythe",
        radius_m: 500_000.0,
        max_level: 14,
        sea: Some(Sea { deep: [0.0045, 0.0220, 0.0560], shallows: [0.0190, 0.0950, 0.1350] }),
        air: Some(Air { colour: [0.30, 0.50, 0.85], much: 0.45, rim: [0.25, 0.50, 0.95] }),
        seed: 0x4C61_7900,
        max_relief_m: 9_000.0,
        dark_rock: false,
        zones: &["Sagen Sea", "Degrasse Sea", "Shallows", "Crater Bay", "Shores", "Dunes", "Uplands", "Peaks", "Volcanoes", "Banks", "Polar Ice"],
        palette: [
            // Sand, ash and dark lava, ash gone to rust, weathered lava, rock,
            // ice, the strand, new lava.
            [0.270, 0.200, 0.118],
            [0.047, 0.041, 0.037],
            [0.150, 0.088, 0.050],
            [0.112, 0.090, 0.066],
            [0.078, 0.069, 0.061],
            [0.640, 0.700, 0.760],
            [0.370, 0.300, 0.195],
            [0.020, 0.018, 0.018],
        ],
        surface: laythe_surface,
        surfaces: |planet, grid| surfaces(planet, grid, laythe_land, laythe_ground),
        source: concat!(include_str!("laythe.rs"), include_str!("../strokes.rs")).as_bytes(),
    }
}

/// Its islands, as stock's lie: half their width in km.
static ISLANDS: LazyLock<Strokes> = LazyLock::new(|| {
    Strokes::new(&[
        // The big ones of the east. Round Crescent Bay, and south of it.
        &[(43.0, 154.0, 42.0), (35.0, 152.0, 36.0), (28.0, 155.0, 54.0), (20.0, 163.0, 38.0), (14.0, 167.0, 14.0)],
        &[(43.0, 154.0, 36.0), (42.0, 164.0, 22.0), (37.5, 167.5, 13.0)],
        &[(28.0, 155.0, 40.0), (29.0, 165.0, 24.0)],
        // The hook beside it.
        &[(48.0, 142.0, 34.0), (48.0, 133.0, 42.0), (41.0, 127.5, 26.0), (33.0, 126.0, 9.0)],
        &[(16.0, 147.0, 5.0), (8.0, 146.5, 22.0), (0.5, 147.5, 40.0), (-6.0, 150.0, 18.0)],
        &[(-9.0, 163.0, 9.0), (-14.0, 168.0, 46.0), (-19.0, 174.0, 42.0), (-28.0, 172.0, 22.0)],
        &[(-13.0, 154.0, 28.0), (-22.0, 157.0, 38.0), (-29.0, 162.0, 26.0)],
        // Across the date line.
        &[(18.0, -178.0, 26.0), (9.0, -172.0, 42.0), (0.0, -166.0, 28.0), (-7.0, -160.0, 6.0)],
        // The west.
        &[(47.0, -125.0, 42.0)],
        &[(36.5, -157.0, 20.0), (36.0, -151.0, 14.0)],
        &[(41.0, -141.0, 13.0)],
        &[(-16.0, -126.0, 12.0), (-17.0, -115.0, 24.0), (-24.0, -107.0, 36.0), (-33.0, -104.0, 28.0)],
        &[(-25.5, -156.0, 13.0), (-26.5, -152.0, 8.0)],
        &[(46.0, -52.0, 2.0), (38.0, -48.5, 7.0), (32.0, -53.0, 2.0)],
        // What stands of Crater Bay's ring.
        &[(19.0, -76.0, 3.0), (12.0, -74.0, 7.0), (7.0, -67.0, 8.0), (6.5, -61.0, 3.0)],
        &[(23.0, -57.5, 8.0), (17.0, -55.5, 12.0), (11.5, -57.0, 6.0)],
        &[(25.0, -71.0, 2.0), (30.0, -67.0, 4.0)],
        &[(-5.0, -53.5, 20.0), (-10.0, -51.0, 34.0), (-17.0, -55.0, 14.0)],
        &[(-20.0, -71.5, 14.0)],
        &[(-33.0, -64.0, 24.0), (-34.0, -55.0, 24.0), (-36.0, -47.0, 16.0), (-44.0, -37.0, 18.0)],
        &[(-38.0, -66.0, 17.0), (-46.0, -65.0, 28.0)],
        &[(-44.0, -25.0, 44.0), (-45.0, -19.0, 26.0)],
        &[(-52.5, -15.0, 9.0)],
        &[(-55.0, -35.5, 21.0)],
        &[(-57.5, -114.0, 20.0)],
        // The long ones of the north and the south.
        &[(61.0, -44.0, 18.0), (65.0, -36.0, 24.0), (71.5, -22.0, 34.0), (75.0, -12.0, 24.0), (74.0, 6.0, 5.0)],
        &[(71.5, 26.0, 8.0), (72.5, 38.0, 14.0), (70.0, 47.0, 14.0), (63.0, 54.0, 7.0)],
        &[(-58.5, 14.0, 7.0), (-57.5, 28.0, 14.0), (-53.0, 43.0, 18.0)],
        // About the ring in the north, and south of it.
        &[(54.0, 62.0, 10.0)],
        &[(20.0, 98.0, 10.0), (24.0, 103.0, 18.0), (25.0, 107.0, 11.0)],
        &[(28.0, 113.0, 9.0), (33.0, 115.5, 7.0)],
        &[(4.0, 107.5, 24.0)],
        &[(-21.0, 95.0, 7.0), (-28.0, 93.5, 22.0)],
        &[(-39.0, 62.0, 9.0), (-36.5, 69.0, 7.0)],
        &[(-48.0, 88.0, 10.0)],
        &[(-65.0, 71.0, 20.0), (-66.5, 82.0, 34.0)],
    ])
});

/// A volcano that emptied itself and fell in: a ring with the sea inside.
struct Ring {
    centre: V,
    /// To the crest of what still stands, and half as wide as that is, m.
    radius_m: f64,
    wide_m: f64,
    height_m: f64,
    /// How much of the ring stands: above 1 all of it.
    whole: f64,
    /// Whether it stands by itself, or is only a bay in an island.
    alone: bool,
}
const CRESCENT: usize = 0;
const CRATER_BAY: usize = 1;
static RINGS: LazyLock<Vec<Ring>> = LazyLock::new(|| {
    [
        (35.3, 160.5, 31_000.0, 9_000.0, 900.0, 0.5, false),
        (16.2, -65.5, 82_000.0, 10_500.0, 800.0, 0.35, true),
        (34.1, 74.2, 53_000.0, 10_500.0, 1_250.0, 2.0, true),
        (-5.0, 157.5, 27_000.0, 6_000.0, 620.0, 0.75, true),
        (-25.0, -109.5, 15_000.0, 6_000.0, 500.0, 0.8, false),
    ]
    .iter()
    .map(|&(lat, lon, radius_m, wide_m, height_m, whole, alone)| Ring { centre: direction(lat, lon), radius_m, wide_m, height_m, whole, alone })
    .collect()
});

/// Ranges of old lava, folded and raised along the islands.
static BELTS: LazyLock<Vec<Belt>> = LazyLock::new(|| {
    [
        ((-13.0, 167.0, 26.0), (-20.0, 174.5, 34.0), 2_700.0),
        ((45.0, 153.0, 26.0), (37.0, 152.0, 26.0), 2_500.0),
        ((27.0, 154.0, 26.0), (21.0, 162.5, 26.0), 1_500.0),
        ((8.0, 146.5, 18.0), (-3.0, 148.0, 30.0), 2_300.0),
        ((-15.0, 154.5, 22.0), (-26.0, 159.5, 28.0), 2_200.0),
        ((49.0, 141.0, 24.0), (45.0, 130.0, 30.0), 1_900.0),
        ((15.0, -176.0, 20.0), (3.0, -168.0, 30.0), 1_500.0),
        ((66.0, -34.0, 18.0), (75.0, -12.0, 24.0), 1_500.0),
        ((-58.0, 20.0, 12.0), (-53.5, 41.0, 18.0), 1_500.0),
        ((-33.0, -63.0, 18.0), (-35.0, -49.0, 18.0), 1_300.0),
        ((-18.0, -114.0, 16.0), (-31.0, -105.0, 24.0), 1_100.0),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(from, to, height_m))| Belt::new(from, to, height_m, 0x4C61_9000 + 16 * i as u64))
    .collect()
});

/// The great volcanoes that are alive.
static VOLCANOES: LazyLock<Vec<Volcano>> = LazyLock::new(|| {
    [
        (-17.6, 172.5, 44_000.0, 4_300.0, 2_600.0, 420.0, 1.75),
        (42.3, 153.8, 40_000.0, 3_700.0, 3_300.0, 480.0, 1.60),
        (0.5, 147.3, 34_000.0, 2_900.0, 2_300.0, 340.0, 1.65),
        (47.0, -125.0, 46_000.0, 3_600.0, 5_200.0, 620.0, 1.30),
        (-44.3, -24.0, 40_000.0, 2_900.0, 4_200.0, 560.0, 1.30),
        (-22.5, 157.4, 30_000.0, 2_300.0, 2_200.0, 330.0, 1.60),
        (7.5, -171.0, 36_000.0, 2_400.0, 3_600.0, 430.0, 1.35),
        (4.0, 107.5, 25_000.0, 2_200.0, 2_300.0, 380.0, 1.45),
        (-45.5, -65.0, 27_000.0, 2_200.0, 2_400.0, 330.0, 1.55),
        (-10.0, -51.0, 28_000.0, 1_700.0, 3_000.0, 420.0, 1.25),
        (-66.0, 80.0, 34_000.0, 1_900.0, 3_600.0, 400.0, 1.20),
        // The small island in the middle of Crater Bay.
        (15.6, -65.0, 17_000.0, 3_500.0, 1_500.0, 260.0, 1.50),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius_m, height_m, caldera_m, caldera_depth_m, hollow))| Volcano { centre: direction(lat, lon), radius_m, height_m, caldera_m, caldera_depth_m, hollow, seed: 0x4C61_7000 + i as u64 * 10 })
    .collect()
});

/// The empty side, that Jool stands over.
static DEGRASSE: LazyLock<V> = LazyLock::new(|| direction(9.0, 15.5));
const BED_M: f64 = -1_750.0;
/// Where the shelf under the ice comes up from the deep, as `ice` counts: some
/// two kilometres of ground, for its edge is frayed.
const SHELF_M: f64 = -9_500.0;

fn laythe_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = laythe_land(planet, dir, detail);
    laythe_ground(planet, dir, &land, detail)
}

land! {
    /// Laythe before its gullies and all that is smaller.
    LaytheLand { shore, inland, folded, bend, lava, vent, bank, ringed, hard, ice, sands, dusty, mottled, flows, cold }
}

fn laythe_land(planet: &Planet, dir: V, _: &mut Detail) -> LaytheLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);

    // Land and sea: metres inland of the shore, about.
    let ragged = mask_field(s + 1, p, 92_000.0, 7, 0.55);
    let bent = warp_field(s + 4, p, 130_000.0, 34_000.0, 2);
    let drawn = normalize(bent.at);
    let mut inland = bent.back(ISLANDS.inside(drawn, r, 22_000.0, 260_000.0)) + ragged * 72_000.0 + -4_000.0;
    let mut ringed = Field::flat(0.0);
    let mut bay = false;
    for (i, ring) in RINGS.iter().enumerate() {
        let away = away_from(p, ring.centre, r).rounded(900.0);
        if away.v > 2.0 * ring.radius_m + 90_000.0 {
            continue;
        }
        let k = s + 20 + 3 * i as u64;
        // What has fallen in, and what the sea has carried off.
        let stands = (mask_field(k, p, 1.25 * ring.radius_m, 3, 0.5) + ring.whole).step(0.10, 0.75);
        let away = away + ragged * (0.10 * ring.radius_m) + mask_field(k + 1, p, 0.45 * ring.radius_m, 4, 0.55) * (0.24 * ring.radius_m);
        let off = away + -ring.radius_m;
        if ring.alone {
            let wall = (off.rounded(1_500.0) * -1.0 + ring.wide_m) + (stands + -1.0) * 34_000.0;
            inland = inland.over(wall, 5_000.0);
        } else {
            inland = inland.under(off + ring.wide_m + (stands + -1.0) * 20_000.0, 5_000.0);
        }
        // Steep on the inside, long on the outside.
        let across = off.step(-1.15 * ring.wide_m, -0.35 * ring.wide_m) * off.step(2.2 * ring.wide_m, 0.0);
        ringed = ringed + across * stands * ring.height_m;
        bay |= i == CRATER_BAY && off.v < 0.0 || i == CRESCENT && off.v < 0.0;
    }

    // The bed: a slope from the strand, a shelf, and the deep, which is a net
    // of ridges where the crust is pulled apart.
    let net = ranges(s + 2, p, 60_000.0, 4);
    let mut h = if inland.v < 0.0 {
        let deep = inland.step(-14_000.0, -46_000.0);
        inland.step(0.0, -900.0) * -5.0 + inland.step(-500.0, -9_000.0) * -32.0 + inland.step(-7_000.0, -20_000.0) * -90.0 + deep * (BED_M + 127.0) + (net * 900.0 + -260.0) * deep
    } else {
        inland.step(0.0, 1_500.0) * 14.0 + inland.step(900.0, 9_000.0) * 70.0 + inland.step(5_000.0, 60_000.0) * 520.0
    };
    // How far the shore is, by how fast that changes.
    let shore = inland.distance(0.6);
    // Sand bars off the soft coasts, and lagoons behind them.
    let hard = smoothstep(-0.02, 0.14, mask(s + 23, p, 70_000.0, 3));
    if inland.v < 0.0 && inland.v > -8_000.0 {
        let bar = (inland + 4_300.0).abs().step(1_500.0, 300.0) * mask_field(s + 24, p, 21_000.0, 3, 0.5).step(-0.12, 0.10) * (1.0 - hard);
        h = h.towards(Field::flat(5.0), bar);
    }

    // Ground: old lava, cut into hills; low places full of sand.
    let mut bend = 0.0;
    let mut folded = 0.0;
    let mut sands = 0.0;
    if inland.v > 0.0 {
        let hills = mask_field(s + 7, p, 9_000.0, 3, 0.5);
        let swell = mask_field(s + 8, p, 46_000.0, 3, 0.5);
        let (crest, turns) = crate::math::bent_ranges(s + 9, p, 27_000.0, 3);
        let core = inland.step(3_000.0, 26_000.0) * (swell + 0.10).step(-0.10, 0.35);
        h = h + core * (crest * 1_250.0 + 150.0) + (hills * 150.0 + swell * 260.0 + 30.0) * inland.step(500.0, 9_000.0);
        bend += core.v * 1_250.0 * turns;
        sands = smoothstep(0.10, -0.12, swell.v) * smoothstep(1_500.0, 8_000.0, inland.v);
    }
    for belt in BELTS.iter() {
        if let Some((up, turns, share)) = belt.up(&bent, r, ragged) {
            let on = inland.step(-1_000.0, 12_000.0);
            h = h + up * on;
            bend += turns * on.v;
            folded = f64::max(folded, share * on.v);
        }
    }
    h = h + ringed * inland.step(0.0, 5_000.0);

    // The volcanoes: the great ones first, on the islands they have made.
    let (mut lava, mut vent) = (0.0f64, 0.0f64);
    for v in VOLCANOES.iter() {
        let (up, rock) = v.field(dir, r);
        if rock > 0.0 {
            h = h + up;
            lava = lava.max(rock);
            vent = vent.max(smoothstep(4.2, 1.2, length(crate::math::sub(p, scale(v.centre, r))) / v.caldera_m));
        }
    }
    // Then the small ones, in swarms. Each stands on the bed: some still grow,
    // some are dead and cut off at the waves.
    let mut bank = 0.0f64;
    if inland.v < -3_000.0 {
        let room = inland.step(-3_000.0, -16_000.0);
        let mut cones = Highest::default();
        let mut flat = Highest::default();
        let shoals = std::cell::OnceCell::new();
        scattered(s + 32, dir, r, 46_000.0, |centre, k| {
            let swarm = smoothstep(0.76, 0.68, dot(centre, *DEGRASSE)) * smoothstep(0.02, 0.20, mask(s + 33, scale(centre, r), 420_000.0, 2));
            if unit(k, 2) > 0.62 * swarm {
                return;
            }
            if unit(k, 3) < 0.55 {
                let radius_m = 9_000.0 + 11_000.0 * unit(k, 4);
                let height_m = 1_500.0 + 0.105 * radius_m * (0.4 + unit(k, 5));
                let v = Volcano { centre, radius_m, height_m, caldera_m: radius_m * (0.09 + 0.10 * unit(k, 6)), caldera_depth_m: 90.0 + 260.0 * unit(k, 7), hollow: 1.25 + 0.5 * unit(k, 8), seed: k >> 8 };
                let (up, rock) = v.field(dir, r);
                cones.add(up);
                lava = lava.max(rock * smoothstep(400.0, 1_400.0, up.v) * room.v);
            } else {
                // A bank: level a few metres down. No two alike: most are
                // small, some long, some worn through, and few have sand on
                // their rim, on the side the waves leave it.
                let radius_m = 3_500.0 + 12_500.0 * unit(k, 4) * unit(k, 9);
                let shoals = shoals.get_or_init(|| warp_field(s + 34, p, 17_000.0, 6_000.0, 2));
                let off = sub(shoals.at, scale(centre, r));
                let side = normalize(cross(centre, [unit(k, 10) - 0.5, unit(k, 11) - 0.5, 0.31]));
                let long = 1.0 - 0.62 * unit(k, 12);
                let across = dot(off, side);
                // (Rounded over its middle.)
                let d = (dot(off, off) - (1.0 - long * long) * across * across + 300.0 * 300.0).sqrt();
                let away = shoals.back(Field { v: d, g: scale(sub(off, scale(side, (1.0 - long * long) * across)), 1.0 / d) });
                let x = away * (1.0 / radius_m) + mask_field(k, p, 1.7 * radius_m, 5, 0.56) * 0.9;
                let edge = away_from(p, centre, r).step(21_500.0, 16_500.0);
                if x.v < 1.32 && edge.v > 0.0 {
                    let worn = mask_field(k + 2, p, 1.1 * radius_m, 3, 0.55) + (0.45 - 0.75 * unit(k, 13));
                    let here = x.step(1.32, 0.90) * worn.step(-0.10, 0.06);
                    let rim = if unit(k, 14) < 0.45 { 1.0 } else { 0.0 };
                    let sand = (x + -0.84).abs().step(0.12, 0.015) * mask_field(k + 1, p, 1.5 * radius_m, 4, 0.55).step(0.0, 0.18) * rim;
                    flat.add(edge * here * (Field::flat(-BED_M + 200.0 - 10.0 - 22.0 * unit(k, 15)) + x.step(0.80, 0.55) * (-8.0 - 26.0 * unit(k, 5)) + sand * (18.0 + 22.0 * unit(k, 15))));
                    bank = bank.max(smoothstep(0.55, 0.95, here.v) * edge.v * room.v);
                }
            }
        });
        let foot = Field::flat(BED_M - 200.0);
        // From where the bed is they stand up through it.
        h = h.towards(h.over(foot + cones.get(), 90.0), room);
        h = h.towards(foot + flat.get(), (foot + flat.get() - h).step(0.0, 160.0) * room);
    }

    // Sea ice at the poles, in floes at its edge.
    let mut ice = -1e6;
    let pole = r * libm::acos(dir[2].abs().min(1.0));
    if pole < 190_000.0 {
        let wide = mask(s + 40, p, 120_000.0, 3) * 62_000.0;
        let floes = mask(s + 41, p, 13_000.0, 4) * 26_000.0;
        ice = 92_000.0 - pole + wide + floes;
    }

    let dusty = mask(s + 52, warp(s + 53, p, 60_000.0, 24_000.0, 1), 90_000.0, 4);
    let mottled = mask(s + 54, p, 14_000.0, 4);
    let flows = if lava > 0.0 { mask(s + 57, warp(s + 58, p, 24_000.0, 12_000.0, 1), 34_000.0, 5) } else { 0.0 };
    let north = dir[2].abs();
    let cold = 3_900.0 - 3_900.0 * smoothstep(0.45, 0.97, north) + 500.0 * dusty;
    LaytheLand { shape: h, shore: shore.v, inland: inland.v, folded, bend, lava, vent, bank, ringed: if bay { 1.0 } else { 0.0 }, hard, ice, sands, dusty, mottled, flows, cold }
}

fn laythe_ground(planet: &Planet, dir: V, land: &LaytheLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let LaytheLand { shape, shore, inland, folded, bend, lava, vent, bank, ringed, hard, ice, sands, dusty, mottled, flows, cold } = *land;
    let mut h = shape.v;
    let dry = smoothstep(-60.0, 8.0, shape.v);
    let level = smoothstep(0.26, 0.10, length(shape.g));

    // Where the coast is hard the sea has cut it back to a wall. (Its slope
    // is left out: gullies are for the land behind it.)
    let hard = hard * (1.0 - bank);
    if hard > 0.0 && shore.abs() < 9_000.0 {
        let tall = 70.0 + 70.0 * smoothstep(-0.25, 0.25, dusty);
        h += hard * (tall * smoothstep(0.0, 60.0, shore) - 8.0 * smoothstep(60.0, -40.0, shore)) * smoothstep(9_000.0, 1_500.0, shore.abs());
    }

    let wear = dry * (0.07 + 0.075 * folded.max(0.95 * lava)) * (1.0 - 0.6 * sands * level);
    let (cut, slope) = detail.erode(s + 70, p, dir, shape.g, bend, 2_600.0, 5, wear);
    h += cut;
    let steep = length(slope);
    let finest = detail.steepest(steep, 2_600.0, 5, wear);
    h += broken_where_steep(s + 71, p, 14.0, steep, finest, detail);
    // Flow lies on flow, and the harder ones stand out.
    let mut ledge = 1.0;
    let beds = dry * smoothstep(0.12, 0.34, length(shape.g)) * (1.0 - 0.5 * folded);
    if beds > 0.0 {
        if detail.shown(80.0) < 1.0 {
            detail.omitted_m += beds * 0.5 * 90.0 / std::f64::consts::TAU * 0.77;
        }
        (h, ledge) = detail.beds(h, 60.0 * mottled, 90.0, 0.5 * beds);
    }
    // Sand in the low places.
    let sand = sands * level * (1.0 - folded) * (1.0 - smoothstep(0.0, 0.25, lava)) * smoothstep(12.0, 40.0, shape.v);
    if sand > 0.0 {
        h += sand * (dunes(s + 91, p, 420.0, 34.0, detail) + dunes(s + 92, p, 85.0, 3.6, detail));
    }
    h += dry * (1.0 - 0.8 * sand) * detail.fbm(s + 93, p, 1_300.0, 15.0, 10, 0.50);
    // The bed: ripples and rocks of its own.
    if dry < 1.0 {
        h += (1.0 - dry) * detail.fbm(s + 94, p, 900.0, 5.0, 9, 0.48) * smoothstep(-4.0, -30.0, shape.v);
    }

    // Soft shores the sea has levelled.
    let soft = 1.0 - hard * smoothstep(2_500.0, 600.0, shore.abs());
    if h.abs() - detail.omitted_m < 40.0 {
        detail.omitted_m *= 1.0 + soft + 2.0 * (1.0 - soft);
    }
    if h.abs() < 40.0 {
        h = lerp(h, h * (h.abs() + 5.0) / 45.0, soft);
    }

    // Sea ice: a sheet some metres out of the water, cracked, with ridges
    // where its plates have met.
    // It lies on a shelf, which runs out some way under the open sea.
    if ice > SHELF_M {
        h = h.max(lerp(BED_M - 1_000.0, -40.0 + 6.0 * mottled, smoothstep(SHELF_M, 0.3 * SHELF_M, ice)));
    }
    let sheet = if ice > -400.0 { smoothstep(-25.0, 0.0, ice) * smoothstep(40.0, 5.0, h) } else { 0.0 };
    if sheet > 0.0 {
        let plates = mask_field(s + 95, p, 5_200.0, 3, 0.5).distance(3e-5).v.abs();
        let w = detail.shown(60.0);
        detail.omitted_m += sheet * 7.0 * (1.0 - w);
        let up = 7.0 + 1.6 * mottled + detail.fbm(s + 96, p, 400.0, 0.9, 8, 0.5) + w * (4.0 * smoothstep(70.0, 5.0, plates) * smoothstep(-0.2, 0.2, dusty) - 3.0 * smoothstep(9.0, 2.0, plates));
        h = lerp(h, up, sheet);
    }

    // What it is made of.
    let frayed = Frayed::at(s + 100, p, 3_400.0, detail);
    let face = steep.max(steep * ledge * 0.9);
    let old = smoothstep(-0.25, 0.25, dusty + 0.4 * mottled);
    // Bare weathered lava on whatever is not low and level.
    let bare = (smoothstep(0.05, 0.17, length(shape.g)) * 0.85).max(0.9 * folded).max(smoothstep(500.0, 1_700.0, shape.v)).max(0.95 * smoothstep(0.02, 0.24, 0.5 * mottled - dusty)) * (1.0 - 0.8 * sand);
    let dark = lava * smoothstep(-0.12, 0.10, flows + 0.25 * mottled);
    let new = lava * smoothstep(0.12, 0.20, flows + 0.10 * mottled);
    let rock = frayed.edge(smoothstep(0.42, 0.78, face).max(hard * smoothstep(500.0, 100.0, shore.abs()) * smoothstep(0.25, 0.6, steep)), 0.6);
    let mut snow = 0.0;
    if h > 0.0 && h + 1_400.0 > cold {
        let line = h + 500.0 * mottled + 1_100.0 * dot(shape.g, DUNE_WIND).clamp(-0.5, 0.5) + 6.0 * (shape.v - h).clamp(-60.0, 60.0);
        snow = 0.95 * frayed.edge(smoothstep(cold - 350.0, cold + 900.0, line) * smoothstep(0.85, 0.42, face), 1.1);
    }
    let strand = smoothstep(9.0, 3.5, h).max(bank * smoothstep(-60.0, -10.0, h));
    let m = Cover::of(0)
        .lay(3, frayed.edge(bare, 0.8))
        .lay(2, 0.75 * frayed.edge(old * smoothstep(0.1, 0.6, bare), 0.8))
        .lay(1, 0.9 * frayed.edge(dark, 0.7))
        .lay(2, 0.8 * frayed.edge(vent * lava, 1.0))
        .lay(7, 0.9 * frayed.edge(new, 0.7))
        .lay(4, rock)
        .lay(6, strand)
        .lay(1, 0.75 * strand * lava * smoothstep(0.0, 0.2, flows))
        .lay(5, snow)
        .lay(5, smoothstep(0.0, 0.08, sheet))
        .weights();
    let zone = if sheet > 0.5 {
        10
    } else if bank > 0.5 && h > -60.0 {
        9
    } else if h < 0.0 {
        if ringed > 0.0 {
            3
        } else if h > -140.0 {
            2
        } else if dot(dir, *DEGRASSE) > 0.74 {
            1
        } else {
            0
        }
    } else if lava > 0.35 {
        8
    } else if h < 12.0 || inland < 1_200.0 {
        4
    } else if folded > 0.35 {
        7
    } else if sand > 0.4 {
        5
    } else {
        6
    };
    Surface { height_m: h, material: m, zone }
}
