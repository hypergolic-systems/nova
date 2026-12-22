//! The planets.

use std::sync::LazyLock;

use crate::landform::{craters, scattered, CraterLaw, Volcano};
use crate::math::{direction, dot, length, lerp, mask, noise, normalize, scale, smoothstep, sub, unit, warp, Detail, V};
use crate::sample::{Planet, Surface};

pub fn all() -> Vec<Planet> {
    vec![kerbin(), mun(), duna()]
}
pub fn by_name(name: &str) -> Option<Planet> {
    all().into_iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// Metres along the chord between two directions.
fn apart(a: V, b: V, radius_m: f64) -> f64 {
    length(sub(a, b)) * radius_m
}

// ---- Kerbin ----

/// Where the Kerbal Space Centre stands, and its ground's height.
pub const KSC_LATITUDE: f64 = -0.0972;
pub const KSC_LONGITUDE: f64 = -74.5577;
pub const KSC_HEIGHT_M: f64 = 65.0;
static KSC: LazyLock<V> = LazyLock::new(|| direction(KSC_LATITUDE, KSC_LONGITUDE));

pub fn kerbin() -> Planet {
    Planet {
        name: "Kerbin",
        radius_m: 600_000.0,
        max_level: 14,
        sea: true,
        seed: 0x4b45_5242,
        max_relief_m: 11_000.0,
        zones: &["Ocean", "Archipelago", "Coast", "Plains", "Steppe", "Desert", "Highlands", "Mountains", "River Valley", "Volcanic Field", "Ice"],
        palette: [
            [0.13, 0.22, 0.06],
            [0.05, 0.12, 0.04],
            [0.36, 0.31, 0.14],
            [0.55, 0.38, 0.20],
            [0.22, 0.20, 0.18],
            [0.85, 0.88, 0.92],
            [0.50, 0.44, 0.30],
            [0.08, 0.07, 0.07],
        ],
        surface: kerbin_surface,
    }
}

static KERBIN_VOLCANOES: LazyLock<Vec<Volcano>> = LazyLock::new(|| {
    [
        (6.0, -82.0, 38_000.0, 5_200.0, 3_600.0, 900.0, 1.9),
        (24.0, 31.0, 30_000.0, 4_300.0, 2_400.0, 700.0, 2.1),
        (-33.0, 118.0, 46_000.0, 5_800.0, 5_200.0, 1_300.0, 1.7),
        (47.0, -20.0, 26_000.0, 3_900.0, 2_000.0, 500.0, 2.0),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius_m, height_m, caldera_m, caldera_depth_m, hollow))| Volcano { centre: direction(lat, lon), radius_m, height_m, caldera_m, caldera_depth_m, hollow, seed: 900 + i as u64 * 10 })
    .collect()
});

fn kerbin_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let site = apart(dir, *KSC, r);
    let w = warp(s + 1, p, 520_000.0, 150_000.0, 4);

    // Land and sea: above 0 is land. The space centre is on an east coast.
    let mut c = 1.7 * mask(s + 2, w, 820_000.0, 7) - 0.01 + 0.035 * mask(s + 20, p, 26_000.0, 4);
    if site < 700_000.0 {
        let east = dot(sub(dir, *KSC), normalize([-KSC[1], KSC[0], 0.0])) * r + (3_000.0 + 60_000.0 * smoothstep(12_000.0, 160_000.0, site)) * mask(s + 21, p, 90_000.0, 6);
        let coast = ((6_000.0 - east) / 120_000.0).clamp(-0.12, 0.3);
        c = lerp(c, coast, smoothstep(300_000.0, 40_000.0, site));
    }
    let inland = smoothstep(0.015, 0.11, c);
    let mut h = if c < 0.0 { -40.0 * smoothstep(0.0, 0.01, -c) - 3_600.0 * smoothstep(0.015, 0.42, -c) } else { 45.0 * smoothstep(0.0, 0.02, c) + 700.0 * smoothstep(0.02, 0.6, c) };

    let wet = mask(s + 11, w, 700_000.0, 4) * 1.8 + 0.45 * smoothstep(320_000.0, 60_000.0, site);
    let lat = dir[2].abs();
    let desert = smoothstep(0.02, -0.16, wet - 0.4 * smoothstep(0.35, 0.6, lat)) * inland;
    let steppe = smoothstep(0.24, 0.1, wet) * inland * (1.0 - desert);

    // Mountain belts, where plates met.
    let belt = smoothstep(0.085, 0.01, mask(s + 3, w, 1_000_000.0, 4).abs()) * inland;
    // Escarpments: high plateaus that end in a wall.
    let high = smoothstep(0.03, 0.16, mask(s + 6, p, 620_000.0, 2)) * inland * (1.0 - belt);
    let scarp = if high > 0.0 {
        // Gullies eat back into the wall.
        let e = mask(s + 5, w, 240_000.0, 7) + 0.006 * mask(s + 17, p, 2_600.0, 8);
        high * (520.0 * smoothstep(-0.0025, 0.0025, e) + 330.0 * smoothstep(0.075, 0.079, e))
    } else {
        0.0
    };
    h += scarp;
    // Tablelands in the desert.
    if desert > 0.0 {
        let t = mask(s + 7, p, 11_000.0, 9);
        h += desert * (1.0 - belt) * (170.0 * smoothstep(0.10, 0.125, t) + 130.0 * smoothstep(0.24, 0.26, t) + 60.0 * smoothstep(0.35, 0.36, t));
    }
    if belt > 0.0 {
        h += belt * (700.0 + detail.crests(s + 4, warp(s + 18, p, 9_000.0, 1_600.0, 4), 42_000.0, 2_500.0, 14));
        // Broken rock: spurs and gullies down to the size of a house.
        h += belt * detail.ridged(s + 19, p, 1_400.0, 95.0, 10, 0.56);
    }
    let walls = high.max(desert * (1.0 - belt));
    if walls > 0.0 {
        h += walls * detail.ridged(s + 22, p, 420.0, 9.0, 8, 0.55);
        h = detail.strata(h, 46.0, 0.75 * walls);
    }

    // Rivers: valleys cut down to near the sea, drowned near the coast.
    let run = mask(s + 8, warp(s + 9, p, 40_000.0, 9_000.0, 3), 210_000.0, 4).abs();
    let valley = smoothstep(0.004, lerp(0.05, 0.028, high), run);
    let river = (1.0 - valley) * smoothstep(0.0, 0.02, c);
    h = lerp(h, h.min(0.07 * h - 7.0), river);

    // Hills over all of it, gentle on the steppe and in the valleys.
    let hilly = (0.25 + 0.75 * smoothstep(-0.2, 0.3, mask(s + 12, p, 160_000.0, 3))) * (1.0 - 0.65 * steppe) * (1.0 - 0.85 * river) * smoothstep(-0.02, 0.03, c);
    h += hilly * detail.fbm(s + 13, p, 9_000.0, 130.0, 13, 0.46);

    let mut lava = 0.0f64;
    for v in KERBIN_VOLCANOES.iter() {
        let (up, rock) = v.at(dir, r);
        h += up;
        if rock > 0.0 {
            h += rock * detail.ridged(v.seed + 7, p, 1_100.0, 38.0, 10, 0.56);
        }
        lava = lava.max(rock);
    }

    // Archipelagos: drowned volcanoes, thick in some seas.
    let isles = smoothstep(0.0, 0.14, mask(s + 10, p, 760_000.0, 2)) * smoothstep(-0.01, -0.05, c);
    if isles > 0.0 {
        for (class, cell, tall) in [(0, 64_000.0, 2_300.0), (1, 30_000.0, 1_100.0), (2, 13_000.0, 420.0)] {
            scattered(s + 30 + class, dir, r, cell, |centre, k| {
                let x = apart(dir, centre, r) / (cell * (0.24 + 0.24 * unit(k, 4)));
                if x < 1.0 {
                    let shape = x * (1.0 + 0.35 * noise(k, scale(p, 5.0 / cell)));
                    let up = isles * (tall * (0.5 + 0.5 * unit(k, 5)) - h.min(0.0)) * libm::pow((1.0 - shape).max(0.0), 1.6) * smoothstep(1.0, 0.85, x);
                    h += up;
                }
            });
        }
        if h > -60.0 {
            h += isles * smoothstep(-60.0, 60.0, h) * detail.ridged(s + 34, p, 3_500.0, 110.0, 11, 0.54);
        }
    }

    // The space centre's ground.
    let flat = smoothstep(13_000.0, 5_500.0, site);
    let shore = smoothstep(-0.002, 0.012, c);
    h = lerp(h, lerp(h.min(-6.0), KSC_HEIGHT_M, shore), flat);

    let cold = smoothstep(0.90, 0.95, lat + 0.03 * mask(s + 14, p, 60_000.0, 3)) + {
        let line = lerp(3_900.0, 500.0, smoothstep(0.3, 0.93, lat));
        smoothstep(line, line + 500.0, h + 700.0 * mask(s + 16, p, 5_000.0, 5))
    };
    let cold = cold.min(1.0);
    let beach = smoothstep(14.0, 4.0, h);
    let mut m = [0.0f32; 8];
    let warm = (1.0 - cold) * (1.0 - lava) * (1.0 - beach);
    let woods = smoothstep(0.05, 0.3, mask(s + 15, p, 24_000.0, 4) + wet) * (1.0 - desert) * (1.0 - steppe);
    m[0] = (warm * (1.0 - desert) * (1.0 - steppe) * (1.0 - woods)) as f32;
    m[1] = (warm * woods) as f32;
    m[2] = (warm * steppe) as f32;
    m[3] = (warm * desert) as f32;
    m[4] = (warm * smoothstep(1_500.0, 2_600.0, h)) as f32;
    m[5] = cold as f32;
    m[6] = (beach * (1.0 - cold)) as f32;
    m[7] = (lava * (1.0 - cold)) as f32;

    let zone = if h < 0.0 {
        if isles > 0.4 { 1 } else { 0 }
    } else if cold > 0.6 && lat > 0.88 {
        10
    } else if lava > 0.3 {
        9
    } else if isles > 0.3 {
        1
    } else if river > 0.4 {
        8
    } else if belt > 0.35 {
        7
    } else if beach > 0.5 || c < 0.02 {
        2
    } else if scarp > 250.0 {
        6
    } else if desert > 0.5 {
        5
    } else if steppe > 0.5 {
        4
    } else {
        3
    };
    Surface { height_m: h, material: m, zone }
}

// ---- The Mun ----

pub fn mun() -> Planet {
    Planet {
        name: "Mun",
        radius_m: 200_000.0,
        max_level: 13,
        sea: false,
        seed: 0x4d55_4e00,
        max_relief_m: 12_000.0,
        zones: &["Highlands", "Mare", "Basin Rim", "Rayed Crater", "Rille"],
        palette: [
            [0.34, 0.33, 0.32],
            [0.12, 0.12, 0.125],
            [0.62, 0.61, 0.59],
            [0.22, 0.21, 0.20],
            [0.26, 0.255, 0.25],
            [0.34, 0.33, 0.32],
            [0.34, 0.33, 0.32],
            [0.34, 0.33, 0.32],
        ],
        surface: mun_surface,
    }
}

struct Basin {
    centre: V,
    radius_m: f64,
    /// How far lava filled it, 0 to 1.
    filled: f64,
    /// How high its rings stand.
    ring: f64,
}
/// Old impact basins, most on the side facing Kerbin, where the crust is
/// thin and lava rose into them.
static MUN_BASINS: LazyLock<Vec<Basin>> = LazyLock::new(|| {
    [
        (14.0, -57.0, 72_000.0, 1.0, 0.0),
        (34.0, -17.0, 56_000.0, 1.0, 1.0),
        (27.0, 18.0, 35_000.0, 1.0, 0.6),
        (8.0, 32.0, 43_000.0, 1.0, 0.15),
        (17.0, 60.0, 21_000.0, 1.0, 1.0),
        (-6.0, 52.0, 34_000.0, 0.95, 0.15),
        (-16.0, 35.0, 18_000.0, 1.0, 0.8),
        (-20.0, -17.0, 40_000.0, 0.95, 0.1),
        (-25.0, -39.0, 21_000.0, 1.0, 0.7),
        (57.0, 5.0, 26_000.0, 0.8, 0.0),
        (-19.0, -95.0, 44_000.0, 0.62, 1.2),
        (-54.0, 172.0, 92_000.0, 0.55, 0.35),
        (27.0, 148.0, 22_000.0, 0.8, 0.9),
        (-20.0, 129.0, 17_000.0, 0.85, 0.6),
        (5.0, -140.0, 38_000.0, 0.0, 0.8),
    ]
    .iter()
    .map(|&(lat, lon, radius_m, filled, ring)| Basin { centre: direction(lat, lon), radius_m, filled, ring })
    .collect()
});
/// Young craters whose rays still show: direction and radius.
static MUN_RAYED: LazyLock<Vec<(V, f64, u64)>> = LazyLock::new(|| {
    [(-43.0, -11.0, 8_500.0), (9.0, -20.0, 7_500.0), (24.0, -47.0, 4_200.0), (-9.0, 61.0, 6_000.0), (52.0, 118.0, 7_000.0), (-28.0, 140.0, 5_000.0)].iter().enumerate().map(|(i, &(lat, lon, radius))| (direction(lat, lon), radius, 700 + i as u64)).collect()
});
const MUN_LAW: CraterLaw = CraterLaw { complex_m: 9_000.0, wear: 0.8 };

/// How far inside a lava plain a place is, 0 to 1, and the height of the
/// basins there before the lava.
fn mun_basins(seed: u64, dir: V, r: f64) -> (f64, f64, f64) {
    let p = scale(dir, r);
    let ragged = 0.75 * mask(seed + 40, p, 60_000.0, 6);
    // Rings are ranges with gaps, worn more in some places than others.
    let standing = smoothstep(-0.3, 0.25, mask(seed + 41, p, 55_000.0, 4));
    let (mut mare, mut h, mut rim) = (0.0f64, 0.0f64, 0.0f64);
    for b in MUN_BASINS.iter() {
        let x = apart(dir, b.centre, r) / b.radius_m;
        if x > 2.0 {
            continue;
        }
        // An inner floor, a mountain ring steepest inward, and a fainter
        // ring beyond it.
        let y = x + 0.22 * ragged;
        let ring = b.ring * standing;
        let wall = smoothstep(0.93, 1.02, y) * smoothstep(1.3, 1.02, y);
        h = h.min(-2_100.0 * smoothstep(1.02, 0.72, y)) + 1_300.0 * ring * wall + 420.0 * ring * smoothstep(0.13, 0.0, (y - 1.47).abs());
        rim = rim.max((ring * wall).min(1.0));
        mare = mare.max(smoothstep(0.0, 0.16, b.filled - 0.08 - x - ragged * lerp(0.62, 0.3, b.ring.min(1.0))));
    }
    (mare, h, rim)
}

fn mun_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let (mare, basins, rim) = mun_basins(s, dir, r);
    let flooded = smoothstep(0.45, 0.6, mare);

    // Highlands: rolling old crust, highest on the far side.
    let mut h = 500.0 - 700.0 * dir[0] + basins;
    h += detail.fbm(s + 1, p, 70_000.0, 900.0, 9, 0.5) + rim * detail.crests(s + 2, warp(s + 14, p, 5_000.0, 900.0, 3), 12_000.0, 800.0, 12);
    // The oldest craters came before the lava, which buried them.
    let old = craters(s + 3, dir, r, MUN_LAW, 52_000.0, 11_000.0, detail, |_, _| 0.9);
    h += old.0;
    // Lava fills to a level, wrinkled where it settled.
    let wrinkle = mask(s + 5, warp(s + 6, p, 30_000.0, 6_000.0, 2), 26_000.0, 3).abs();
    let sea = -1_750.0 + detail.fbm(s + 4, p, 45_000.0, 90.0, 6, 0.5) + 85.0 * smoothstep(0.035, 0.0, wrinkle);
    h = lerp(h, sea.min(h + 900.0), flooded);

    // Rilles: collapsed lava channels winding across the plains.
    let channel = mask(s + 7, warp(s + 8, p, 9_000.0, 3_200.0, 3), 60_000.0, 3).abs();
    let rille = smoothstep(0.011, 0.004, channel) * smoothstep(0.75, 0.95, mare) * smoothstep(0.05, 0.2, mask(s + 9, p, 80_000.0, 2));
    h -= 260.0 * rille;

    // Craters since: the plains are younger and have fewer.
    let kept = |c: V, _: f64| if mun_basins(s, c, r).0 > 0.5 { 0.16 } else { 0.85 };
    let (young, mut fresh) = craters(s + 10, dir, r, MUN_LAW, 22_000.0, 1_300.0, detail, kept);
    // Small ones are everywhere, whatever is under them.
    let (small, small_fresh) = craters(s + 11, dir, r, MUN_LAW, 1_200.0, 9.0, detail, |_, _| 0.6);
    h += young + small;
    fresh = fresh.max(0.6 * small_fresh);

    let mut rayed = 0.0f64;
    for &(centre, radius, seed) in MUN_RAYED.iter() {
        let away = scale(sub(dir, centre), r);
        let d = length(away);
        if d > radius * 14.0 {
            continue;
        }
        h += MUN_LAW.height(d * (1.0 + 0.05 * noise(seed, scale(away, 1.8 / d.max(1e-6))) + 0.05 * mask(seed + 61, p, radius * 0.5, 5)), radius, 0.0) + smoothstep(1.25, 0.95, d / radius) * smoothstep(0.55, 0.75, d / radius) * detail.ridged(seed + 60, p, 1_300.0, 70.0, 9, 0.55);
        let spoke = noise(seed + 50, scale(away, 5.0 / d.max(1e-6))).max(0.0) + 0.6 * noise(seed + 51, scale(away, 13.0 / d.max(1e-6))).max(0.0);
        let x = d / radius;
        let bright = smoothstep(2.6, 0.9, x).max((1.7 * spoke).min(1.0) * smoothstep(14.0, 2.0, x));
        fresh = fresh.max(bright);
        rayed = rayed.max(smoothstep(2.5, 2.0, x));
    }
    // Regolith's own unevenness.
    h += detail.fbm(s + 12, p, 900.0, 11.0, 9, 0.52);

    let mut m = [0.0f32; 8];
    m[0] = ((1.0 - flooded) * (1.0 - 0.85 * fresh)) as f32;
    m[1] = (flooded * (1.0 - 0.7 * fresh)) as f32;
    m[2] = (0.85 * fresh) as f32;
    m[3] = (0.35 * (1.0 - flooded) * smoothstep(0.0, 0.5, mask(s + 13, p, 50_000.0, 3))) as f32;
    let zone = if rayed > 0.5 {
        3
    } else if rille > 0.3 {
        4
    } else if flooded > 0.5 {
        1
    } else if rim > 0.5 {
        2
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}

// ---- Duna ----

pub fn duna() -> Planet {
    Planet {
        name: "Duna",
        radius_m: 320_000.0,
        max_level: 13,
        sea: false,
        seed: 0x4455_4e41,
        max_relief_m: 18_000.0,
        zones: &["Southern Highlands", "Northern Lowlands", "Shield Volcano", "Great Canyon", "Dune Sea", "Polar Cap"],
        palette: [
            [0.42, 0.17, 0.075],
            [0.15, 0.085, 0.06],
            [0.52, 0.27, 0.12],
            [0.36, 0.14, 0.065],
            [0.24, 0.115, 0.07],
            [0.84, 0.82, 0.80],
            [0.47, 0.21, 0.10],
            [0.27, 0.12, 0.07],
        ],
        surface: duna_surface,
    }
}

static DUNA_VOLCANOES: LazyLock<Vec<Volcano>> = LazyLock::new(|| {
    [
        (19.0, -134.0, 78_000.0, 11_000.0, 9_500.0, 1_500.0, 0.85),
        (11.0, -104.0, 44_000.0, 7_200.0, 5_500.0, 1_100.0, 0.95),
        (1.0, -113.0, 42_000.0, 6_800.0, 6_500.0, 1_300.0, 0.95),
        (-9.0, -121.0, 46_000.0, 7_600.0, 7_500.0, 1_600.0, 0.95),
        (25.0, 147.0, 40_000.0, 6_000.0, 4_000.0, 800.0, 1.1),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius_m, height_m, caldera_m, caldera_depth_m, hollow))| Volcano { centre: direction(lat, lon), radius_m, height_m, caldera_m, caldera_depth_m, hollow, seed: 800 + i as u64 * 10 })
    .collect()
});
const DUNA_LAW: CraterLaw = CraterLaw { complex_m: 7_000.0, wear: 0.9 };

/// Metres from the great canyon's course, and how far along it, 0 to 1.
fn duna_course(p: V, r: f64) -> (f64, f64) {
    const LEGS: [(f64, f64); 5] = [(-6.0, -97.0), (-8.0, -80.0), (-12.0, -66.0), (-10.0, -50.0), (0.0, -36.0)];
    static POINTS: LazyLock<[V; 5]> = LazyLock::new(|| LEGS.map(|(a, o)| direction(a, o)));
    let q = scale(p, 1.0 / r);
    let (mut best, mut along) = (f64::MAX, 0.0);
    for i in 0..4 {
        let (a, b) = (POINTS[i], POINTS[i + 1]);
        let ab = sub(b, a);
        let t = (dot(sub(q, a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
        let d = length(sub(q, normalize(std::array::from_fn(|k| a[k] + ab[k] * t))));
        if d < best {
            (best, along) = (d, (i as f64 + t) / 4.0);
        }
    }
    (best * r, along)
}

fn duna_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let w = warp(s + 1, p, 300_000.0, 70_000.0, 4);

    // Old cratered highlands in the south, young lowlands in the north.
    let north = smoothstep(-0.03, 0.05, w[2] / r - 0.08 + 0.34 * mask(s + 2, w, 260_000.0, 7));
    let bulge = smoothstep(190_000.0, 20_000.0, apart(dir, direction(3.0, -112.0), r));
    let mut h = 1_500.0 - 3_400.0 * north + 2_300.0 * bulge;
    h += detail.fbm(s + 3, p, 110_000.0, lerp(750.0, 260.0, north), 12, 0.48);

    let kept = |c: V, _: f64| if c[2] > 0.12 { 0.07 } else { 0.6 };
    let (craters, _) = craters(s + 4, dir, r, DUNA_LAW, 46_000.0, 60.0, detail, |c, d| kept(c, d) * if d < 1_500.0 { 0.3 } else { 1.0 });
    h += craters * (1.0 - 0.8 * bulge);

    // Chaos: broken blocks where the lowlands begin.
    let chaos = smoothstep(0.0, 0.35, north) * smoothstep(1.0, 0.65, north) * smoothstep(0.0, 0.2, mask(s + 5, p, 200_000.0, 2));
    if chaos > 0.0 {
        h += chaos * 750.0 * (smoothstep(0.0, 0.03, mask(s + 6, p, 14_000.0, 4)) - 0.5);
    }

    // The great canyon: walls in steps, side canyons, a cluttered floor.
    let wild = add_warp(s + 7, p);
    let (away, along) = duna_course(wild, r);
    let width = 24_000.0 * smoothstep(-0.05, 0.3, along) * smoothstep(1.15, 0.7, along) + 5_000.0;
    let bite = 0.42 * mask(s + 8, p, 21_000.0, 5).abs() + 0.035 * mask(s + 25, p, 1_900.0, 8);
    let inside = 1.0 - away / width - bite;
    let mut canyon = 0.0;
    if inside > -0.05 {
        canyon = smoothstep(0.0, 0.07, inside) * 0.45 + smoothstep(0.10, 0.15, inside) * 0.30 + smoothstep(0.19, 0.27, inside) * 0.25;
        let depth = 5_200.0 * smoothstep(-0.02, 0.18, along) * smoothstep(1.1, 0.8, along) + 700.0;
        h -= canyon * depth;
        h += smoothstep(0.25, 0.5, inside) * detail.ridged(s + 9, p, 8_000.0, 260.0, 10, 0.5);
        // Beds of rock laid bare in the walls.
        h += canyon.min(1.0) * detail.ridged(s + 26, p, 700.0, 30.0, 9, 0.56);
        h = detail.strata(h, 95.0, 0.7 * smoothstep(0.0, 0.05, canyon));
    }

    let mut lava = 0.0f64;
    for v in DUNA_VOLCANOES.iter() {
        let (up, rock) = v.at(dir, r);
        h += up;
        if rock > 0.0 {
            h += rock * detail.ridged(v.seed + 7, p, 1_500.0, 30.0, 10, 0.55);
        }
        lava = lava.max(rock);
    }

    // Dune seas: long crests across the wind, gentle upwind and steep down.
    let sand = smoothstep(0.08, 0.2, mask(s + 10, warp(s + 21, p, 60_000.0, 22_000.0, 4), 190_000.0, 7)) * (1.0 - lava) * smoothstep(0.93, 0.85, dir[2].abs()) * (1.0 - bulge);
    if sand > 0.0 {
        for (length_m, tall, k) in [(1_700.0, 90.0, 0), (310.0, 13.0, 1)] {
            let w = detail.shown(length_m);
            detail.omitted_m += tall * (1.0 - w);
            if w > 0.0 {
                let bent = warp(s + 11 + k, p, length_m * 5.0, length_m * 1.1, 2);
                let phase = (0.83 * bent[0] + 0.31 * bent[1] + 0.46 * bent[2]) / length_m;
                let t = phase - phase.floor();
                let crest = if t < 0.72 { smoothstep(0.0, 0.72, t) } else { smoothstep(1.0, 0.72, t) };
                h += w * sand * tall * crest * (0.45 + 0.55 * smoothstep(-0.3, 0.3, noise(s + 15 + k, scale(p, 1.0 / (length_m * 3.0)))));
            }
        }
    }

    // Polar caps: ice in layers, cut by troughs that spiral in.
    let lat = dir[2].abs();
    let cap = smoothstep(0.955, 0.972, lat + 0.012 * mask(s + 16, p, 40_000.0, 4));
    if cap > 0.0 {
        let out = libm::sqrt(dir[0] * dir[0] + dir[1] * dir[1]);
        let turn = libm::atan2(dir[1], dir[0]) / std::f64::consts::TAU;
        let phase = turn * 3.0 + out * 26.0 + 0.3 * mask(s + 17, p, 30_000.0, 3);
        // The troughs die out at the pole, where the spiral has no place.
        let trough = smoothstep(0.30, 0.0, (phase - phase.floor() - 0.5).abs()) * smoothstep(0.02, 0.07, out);
        h = lerp(h, 0.35 * h + 1_500.0 - 650.0 * trough, cap);
    }
    h += detail.fbm(s + 18, p, 900.0, 10.0, 9, 0.53) * (1.0 - 0.8 * sand);

    let dark = smoothstep(0.02, 0.24, mask(s + 19, warp(s + 22, w, 50_000.0, 20_000.0, 4), 240_000.0, 8)) * (1.0 - sand);
    // Dust lies thick here and thin there, whatever the ground.
    let dust = smoothstep(-0.3, 0.35, mask(s + 23, warp(s + 24, p, 20_000.0, 9_000.0, 3), 48_000.0, 8));
    let bare = (1.0 - cap) * (1.0 - lava) * (1.0 - canyon);
    let mut m = [0.0f32; 8];
    let plain = lerp(0.15 + 0.35 * dust, 0.45 + 0.55 * dust, north);
    m[0] = (bare * (1.0 - sand) * (1.0 - dark) * plain) as f32;
    m[1] = (bare * dark) as f32;
    m[2] = (bare * sand) as f32;
    m[3] = (bare * (1.0 - sand) * (1.0 - dark) * (1.0 - plain)) as f32;
    m[5] = cap as f32;
    m[6] = ((1.0 - cap) * canyon) as f32;
    m[7] = ((1.0 - cap) * (1.0 - canyon) * lava) as f32;
    let zone = if cap > 0.5 {
        5
    } else if canyon > 0.3 {
        3
    } else if lava > 0.3 {
        2
    } else if sand > 0.5 {
        4
    } else if north > 0.5 {
        1
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
fn add_warp(seed: u64, p: V) -> V {
    warp(seed, p, 60_000.0, 13_000.0, 4)
}
