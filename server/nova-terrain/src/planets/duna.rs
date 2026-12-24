//! Duna.

use std::sync::LazyLock;

use crate::landform::{away_from, cliff, craters, scattered, CraterLaw, Craters, Volcano};
use crate::math::{add, direction, dot, length, lerp, mask, mask_field, noise_field, ranges, scale, smoothstep, sub, unit, warp, warp_field, Detail, Field, V};
use crate::recipe::{broken_where_steep, dunes, land, spiral_troughs, surfaces, Cover, DUNE_WIND};
use crate::sample::{Air, Planet, Surface};

pub fn duna() -> Planet {
    Planet {
        name: "Duna",
        radius_m: 320_000.0,
        max_level: 13,
        sea: None,
        air: Some(Air { colour: [0.62, 0.42, 0.30], much: 0.35, rim: [0.16, 0.10, 0.08] }),
        seed: 0x4455_4e41,
        max_relief_m: 18_000.0,
        dark_rock: false,
        zones: &["Southern Highlands", "Northern Lowlands", "Shield Volcano", "Great Canyon", "Dune Sea", "Polar Cap"],
        palette: [
            [0.315, 0.066, 0.027],
            [0.046, 0.014, 0.011],
            [0.385, 0.140, 0.060],
            [0.150, 0.029, 0.015],
            [0.115, 0.036, 0.020],
            [0.70, 0.62, 0.58],
            [0.340, 0.115, 0.048],
            [0.120, 0.036, 0.020],
        ],
        surface: duna_surface,
        surfaces: |planet, grid| surfaces(planet, grid, duna_land, duna_ground),
        source: include_bytes!("duna.rs"),
    }
}

static DUNA_VOLCANOES: LazyLock<Vec<Volcano>> = LazyLock::new(|| {
    [
        (19.0, -134.0, 78_000.0, 11_000.0, 9_500.0, 1_500.0, 0.85),
        (11.0, -104.0, 44_000.0, 7_200.0, 5_500.0, 1_100.0, 0.95),
        (1.0, -113.0, 35_000.0, 6_100.0, 5_000.0, 1_200.0, 0.95),
        (-9.0, -121.0, 51_000.0, 7_900.0, 7_500.0, 1_600.0, 0.95),
        (25.0, 147.0, 40_000.0, 6_000.0, 4_000.0, 800.0, 1.1),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius_m, height_m, caldera_m, caldera_depth_m, hollow))| Volcano { centre: direction(lat, lon), radius_m, height_m, caldera_m, caldera_depth_m, hollow, seed: 800 + i as u64 * 10 })
    .collect()
});
/// The high ground the great volcanoes stand on.
static DUNA_BULGE: LazyLock<V> = LazyLock::new(|| direction(3.0, -112.0));
const DUNA_LAW: CraterLaw = CraterLaw { complex_m: 7_000.0, wear: 0.9 };
/// Its craters, but for the smallest.
pub fn duna_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 4, law: DUNA_LAW, largest_m: 46_000.0, smallest_m: 1_400.0, kept: (0.035, 0.62) }
}

/// Metres inside the outline of the great canyon's troughs, as they would be
/// with smooth sides; below 0 outside. Several run side by side, and break
/// into one another in the middle, where they are widest. Continuous, and its
/// slope too, however far out it is asked for.
fn duna_troughs(p: V, r: f64) -> Field {
    // From and to (latitude, longitude, half its width there in km).
    const LEGS: [[(f64, f64, f64); 2]; 14] = [
        // The long southern one, from the maze to the broken ground.
        [(-5.6, -98.0, 2.0), (-7.4, -86.0, 11.0)],
        [(-7.4, -86.0, 11.0), (-7.8, -73.0, 21.0)],
        [(-7.8, -73.0, 21.0), (-10.8, -60.0, 15.0)],
        [(-10.8, -60.0, 15.0), (-10.4, -48.0, 10.0)],
        [(-10.4, -48.0, 10.0), (-12.0, -38.0, 14.0)],
        // One north of it, that joins it in the middle.
        [(-1.4, -92.0, 1.0), (-2.6, -80.0, 8.0)],
        [(-2.6, -80.0, 8.0), (-2.4, -69.0, 14.0)],
        [(-2.4, -69.0, 14.0), (-7.6, -65.0, 9.0)],
        // A short closed one, open to the south by a gap.
        [(3.0, -77.0, 4.0), (3.2, -68.0, 10.0)],
        [(3.0, -70.0, 3.0), (-2.0, -71.5, 4.0)],
        // Pits in a line beside the long one.
        [(-6.4, -56.0, 1.0), (-6.0, -43.0, 4.0)],
        // Out of the eastern end to the north, and a stub to the south.
        [(-12.0, -38.0, 14.0), (-4.5, -30.0, 9.0)],
        [(-4.5, -30.0, 9.0), (3.5, -28.0, 1.0)],
        [(-9.5, -64.0, 9.0), (-15.0, -59.0, 1.0)],
    ];
    static ENDS: LazyLock<[(V, V, f64); 14]> = LazyLock::new(|| {
        LEGS.map(|[a, b]| {
            let (from, to) = (direction(a.0, a.1), direction(b.0, b.1));
            let along = sub(to, from);
            (from, along, 1.0 / dot(along, along))
        })
    });
    let q = scale(p, 1.0 / r);
    let mut inside = Field::flat(-1e6);
    for (&(from, along, per), leg) in ENDS.iter().zip(&LEGS) {
        let t = dot(sub(q, from), along) * per;
        let c = t.clamp(0.0, 1.0);
        let off = sub(q, add(from, scale(along, c)));
        // Rounded over its middle line.
        const ROUND_M: f64 = 1_200.0;
        let d = (dot(off, off) * r * r + ROUND_M * ROUND_M).sqrt();
        let away = Field { v: d - ROUND_M, g: scale(off, r / d) };
        let wide = Field { v: t, g: scale(along, per / r) }.step(0.0, 1.0) * ((leg[1].2 - leg[0].2) * 1_000.0) + leg[0].2 * 1_000.0;
        inside = inside.over(wide - away, 5_000.0);
    }
    inside
}

/// Above 0 in the young northern lowlands, below in the old highlands. The
/// line between them is tilted across the planet, as Mars's is.
/// `octaves` of it: fewer is rougher and quicker.
fn duna_north(seed: u64, p: V, r: f64, octaves: u32) -> Field {
    let axis: V = *DUNA_NORTH;
    let w = warp_field(seed + 1, p, 300_000.0, 90_000.0, octaves.div_ceil(2));
    Field { v: dot(p, axis) / r - 0.04, g: scale(axis, 1.0 / r) } + w.back(mask_field(seed + 2, w.at, 330_000.0, octaves, 0.5)) * 0.62
}
/// The maze at the great canyon's head, and the fallen ground at its mouth.
static DUNA_MAZE: LazyLock<V> = LazyLock::new(|| direction(-5.4, -101.0));
static DUNA_FALLEN: LazyLock<V> = LazyLock::new(|| direction(-8.0, -33.0));
static DUNA_NORTH: LazyLock<V> = LazyLock::new(|| direction(62.0, 25.0));

fn duna_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = duna_land(planet, dir, detail);
    duna_ground(planet, dir, &land, detail)
}

land! {
    /// Duna before its gullies and all that is smaller.
    DunaLand { northern, north, bulge, canyon, floor, fretted, lava, ring, sea, drift, kept, lie_m, ridge, cracked, frost, dark, mottled, dust, flows, streaks }
}

fn duna_land(planet: &Planet, dir: V, detail: &mut Detail) -> DunaLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let edge = duna_north(s, p, r, 6);
    let north = smoothstep(-0.02, 0.06, edge.v);
    let bulge = away_from(p, *DUNA_BULGE, r).step(190_000.0, 20_000.0);
    let lat = dir[2].abs();

    // Old cratered highlands, young lowlands, and a worn scarp between, with
    // tables left standing in front of it.
    let line = edge.distance(1.5e-6);
    let troughs = duna_troughs(p, r);
    // In places a wall, in others a long slope, and by the canyon only that.
    let mut scarp = line.step(-60_000.0, 25_000.0);
    if (-60_000.0..25_000.0).contains(&line.v) {
        let sharp = mask_field(s + 13, p, 160_000.0, 3, 0.5).step(-0.02, 0.22) * smoothstep(-20_000.0, -70_000.0, troughs.v);
        scarp = scarp.towards(cliff(line, 420.0, 5_200.0), sharp);
    }
    let mut shape = Field::flat(1_500.0) + edge.step(-0.12, 0.30) * -2_300.0 + scarp * (-1_100.0 * (1.0 - bulge.v)) + bulge * 2_300.0;
    shape = shape + mask_field(s + 3, p, 110_000.0, 5, 0.72) * lerp(3_900.0, 1_000.0, north);
    let fretted = smoothstep(70_000.0, 25_000.0, line.v) * smoothstep(-1_000.0, 2_500.0, line.v) * smoothstep(-0.05, 0.12, mask(s + 5, p, 200_000.0, 2)) * (1.0 - bulge.v);
    if fretted > 0.0 {
        let table = mask_field(s + 6, p, 17_000.0, 5, 0.48);
        shape = shape + cliff((table + -0.10).distance(1.2e-5), 170.0, 1_300.0) * (850.0 * fretted);
    }

    // The great canyon: troughs whose sides are bitten into at every size, so
    // that they break up where they narrow; a maze of cracks at the head of
    // them, and ground fallen in on itself where they come out.
    let (mut canyon, mut floor) = (0.0, 0.0);
    let maze = away_from(p, *DUNA_MAZE, r) * -1.0 + 46_000.0;
    let fallen = away_from(p, *DUNA_FALLEN, r) * -1.0 + 40_000.0;
    const BITE_M: f64 = 17_000.0;
    // Each runs into the others within `JOIN_M` of where it ends, so it is
    // asked for until it is farther than that below nothing.
    const JOIN_M: f64 = 1_500.0;
    const FADE: f64 = 0.2;
    let mut inside = Field::flat(-1e6);
    if troughs.v > -BITE_M - JOIN_M {
        inside = troughs + mask_field(s + 8, p, 58_000.0, 7, 0.62) * BITE_M;
    }
    if maze.v > -1.1 * JOIN_M / FADE {
        let crack = mask_field(s + 71, p, 31_000.0, 4, 0.5).distance(1.2e-5).rounded(700.0);
        inside = inside.over((crack * -1.0 + 2_600.0).under(maze * FADE, JOIN_M), JOIN_M);
    }
    if fallen.v > -1.1 * JOIN_M / FADE {
        let pit = (mask_field(s + 72, p, 15_000.0, 4, 0.55) + -0.02).distance(2e-5);
        inside = inside.over(pit.under(fallen * FADE, JOIN_M), JOIN_M);
    }
    if inside.v > 0.0 {
        // Steep in some places, in others slid down into the trough.
        let slid = smoothstep(-0.05, 0.30, mask(s + 73, p, 34_000.0, 3));
        let sheer = inside.step(0.0, 1_700.0) * 0.55 + inside.step(1_300.0, 5_000.0) * 0.25;
        let slope = inside.step(0.0, 7_500.0) * 0.80;
        let drop = sheer * (1.0 - slid) + slope * slid + inside.step(6_500.0, 10_500.0) * 0.20;
        shape = shape + drop * -5_400.0;
        canyon = drop.v;
        floor = smoothstep(3_500.0, 7_500.0, inside.v);
        shape = shape + ranges(s + 9, p, 11_000.0, 3) * (700.0 * smoothstep(4_500.0, 11_000.0, inside.v));
    }

    let mut lava = 0.0f64;
    for v in DUNA_VOLCANOES.iter() {
        let (up, rock) = v.field(dir, r);
        shape = shape + up;
        lava = lava.max(rock);
    }

    // Dune seas, and the ring of sand round the northern ice.
    let ring = if (0.82..0.97).contains(&dir[2]) {
        // Broken, and wider in some places than in others.
        let ragged = mask(s + 20, p, 90_000.0, 5);
        smoothstep(0.0, 0.012, dir[2] - 0.89 + 0.055 * ragged) * smoothstep(0.955, 0.94, dir[2])
    } else {
        0.0
    };
    let sea = mask(s + 10, warp(s + 21, p, 60_000.0, 22_000.0, 2), 190_000.0, 5);
    let seas = smoothstep(0.13, 0.24, sea) * smoothstep(0.93, 0.85, lat);
    let drift = (1.0 - lava) * (1.0 - bulge.v) * (1.0 - canyon) * ring.max(seas);

    // The young plains have had less time to be hit.
    let old = |c: V, d: f64| (if duna_north(s, scale(c, r), r, 2).v > 0.03 { 0.10 } else { 0.62 }) * if d < 1_500.0 { 0.35 } else { 1.0 };
    let (large, _, _) = duna_craters(planet).at(dir, r, detail, old);
    let kept = (1.0 - 0.85 * bulge.v) * (1.0 - lava);
    // Sand fills all but the greatest.
    shape = shape + large * (kept * (1.0 - 0.9 * drift));
    let plain = north * (1.0 - fretted) * (1.0 - lava) * (1.0 - bulge.v) * (1.0 - drift);
    let (ridge, cracked) = if plain > 0.0 { (mask(s + 30, warp(s + 31, p, 40_000.0, 9_000.0, 2), 36_000.0, 3), smoothstep(0.0, 0.2, mask(s + 32, p, 150_000.0, 2))) } else { (0.0, 0.0) };
    let lie_m = if canyon.max(fretted) > 0.0 { 160.0 * mask(s + 25, p, 9_000.0, 4) } else { 0.0 };
    // Round each pole's ice a sheet of frost, much the wider in the south,
    // thin and torn at its edge.
    let ends = if dir[2] > 0.0 { 0.895 } else { 0.835 };
    let frost = if lat > ends - 0.13 {
        let edge = lat + 0.075 * mask(s + 15, p, 130_000.0, 4) + 0.030 * mask(s + 14, p, 16_000.0, 5);
        smoothstep(ends - 0.002, ends + 0.007, edge)
    } else {
        0.0
    };
    // Dust and dark sand lie in streaks along the wind.
    let along_wind = |k: f64| [p[0] * k, p[1] * k, p[2]];
    let dark = mask(s + 19, warp(s + 22, p, 70_000.0, 34_000.0, 2), 270_000.0, 5) + 0.10 * mask(s + 26, along_wind(0.22), 26_000.0, 3) + 0.16 * smoothstep(0.40, 0.12, (dir[2] + 0.18).abs()) - 0.02;
    let mottled = mask(s + 29, p, 21_000.0, 4);
    // Dust falls out of the winds about the great canyon, whose own floor is
    // swept.
    let dark = smoothstep(0.0, 0.20, dark + 0.17 * mottled) * (1.0 - 0.85 * smoothstep(-150_000.0, -30_000.0, troughs.v + 60_000.0 * mottled));
    let dust = mask(s + 23, warp(s + 24, p, 40_000.0, 18_000.0, 1), 110_000.0, 5);
    let dust = smoothstep(-0.28, 0.32, dust - 0.22 * mottled);
    // Flows run out raggedly from a shield's foot.
    let flows = if lava > 0.0 { smoothstep(0.0, 1.0, lava) * smoothstep(-0.35, 0.35, mask(s + 28, p, 34_000.0, 6)) } else { 0.0 };
    // Drawn out downwind across the dunes' crests.
    let streaks = if drift > 0.0 { mask(s + 74, sub(p, scale(DUNE_WIND, 0.82 * dot(p, DUNE_WIND))), 24_000.0, 5) } else { 0.0 };
    DunaLand { shape, northern: edge.v, north, bulge: bulge.v, canyon, floor, fretted, lava, ring, sea, drift, kept, lie_m, ridge, cracked, frost, dark, mottled, dust, flows, streaks }
}

fn duna_ground(planet: &Planet, dir: V, land: &DunaLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let lat = dir[2].abs();
    let DunaLand { shape, north, bulge, canyon, floor, fretted, lava, ring, sea, drift, kept, frost, dark, mottled, dust, flows, streaks, .. } = *land;
    let mut h = shape.v;

    // Gullies in canyon and crater walls, lava's long flows down the shields.
    let hard = 0.05 + 0.085 * canyon.max(fretted).min(1.0) + 0.02 * lava;
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, 0.0, 2_600.0, 5, hard);
    h += cut + broken_where_steep(s + 41, p, 9.0, length(slope), detail.steepest(length(slope), 2_600.0, 5, hard), detail);
    // Beds of rock laid bare in the walls.
    let beds = smoothstep(0.0, 0.05, canyon).max(0.7 * fretted) * smoothstep(0.1, 0.4, length(shape.g));
    if beds > 0.0 {
        // They stand out on the ribs; in the gullies between, debris has
        // buried them.
        if detail.shown(81.0) < 1.0 {
            detail.omitted_m += beds * 0.8 * 190.0 / std::f64::consts::TAU * 0.77;
        }
        let laid_bare = smoothstep(-60.0, 40.0, cut);
        (h, _) = detail.beds(h, land.lie_m, 190.0, 0.8 * beds * laid_bare);
    }

    // The northern plain: wrinkle ridges, ground cracked into polygons by
    // ice that came and went, and low cones where it burst out.
    let plain = north * (1.0 - fretted) * (1.0 - lava) * (1.0 - bulge) * (1.0 - drift);
    if plain > 0.0 {
        h += plain * 130.0 * smoothstep(0.05, 0.0, land.ridge.abs());
        let cracked = plain * land.cracked;
        if cracked > 0.0 {
            let crack = noise_field(s + 33, scale(p, 1.0 / 1_500.0));
            let crack = crack.map(crack.v, 1.0 / 1_500.0).distance(3e-4).v.abs();
            let other = noise_field(s + 34, scale(p, 1.0 / 900.0));
            let other = other.map(other.v, 1.0 / 900.0).distance(5e-4).v.abs();
            h -= cracked * (30.0 * smoothstep(130.0, 15.0, crack)).max(19.0 * smoothstep(80.0, 10.0, other));
        }
        scattered(s + 35, dir, r, 6_000.0, |centre, k| {
            if unit(k, 3) < 0.6 {
                let radius_m = 500.0 + 1_100.0 * unit(k, 4);
                let v = Volcano { centre, radius_m, height_m: radius_m * 0.26, caldera_m: radius_m * 0.18, caldera_depth_m: radius_m * 0.05, hollow: 1.3, seed: k >> 8 };
                h += plain * v.at(dir, r).0;
            }
        });
    }

    // Dunes, but not up the sides of hills.
    let sand = drift * smoothstep(0.35, 0.12, length(shape.g));
    if sand > 0.0 {
        h += sand * (dunes(s + 11, p, 520.0, 54.0, detail) + dunes(s + 60, p, 110.0, 5.0, detail) + 40.0 * mask(s + 61, p, 2_600.0, 2));
    }

    // Polar caps: ice in layers, cut by troughs that spiral in.
    // Round each a sheet of frost, much the wider in the south, thin and
    // torn at its edge.
    let cap = if lat > 0.92 { smoothstep(0.945, 0.972, lat + 0.020 * mask(s + 16, p, 60_000.0, 5)) } else { 0.0 };
    if cap > 0.0 {
        let trough = spiral_troughs(s + 17, dir, p, 15.0);
        h = lerp(h, 0.35 * h + 1_500.0 - 420.0 * trough, cap);
        h = detail.strata(h, 60.0, 0.6 * cap);
    }
    let rough = (1.0 - 0.9 * sand) * (1.0 - 0.6 * cap);
    h += rough * detail.fbm(s + 18, p, 900.0, 7.0, 9, 0.52);
    let (pits, _) = craters(s + 42, dir, r, DUNA_LAW, 700.0, 40.0, detail, |_, _| 0.12);
    h += pits * rough * kept * (1.0 - drift);

    // Dark sand and bare lava, blown out into streaks along the wind, and
    // bright dust that lies thick here and thin there, whatever the ground.
    let laid = smoothstep(0.03, 0.4, canyon) * (1.0 - floor);
    let plains = lerp(0.10 + 0.55 * dust, 0.25 + 0.70 * dust, north) * (1.0 - 0.5 * floor);
    let sandy = smoothstep(-0.05, 0.42, sea + 0.16 * (dust - 0.5) + 0.20 * mottled).max(ring) * smoothstep(0.93, 0.85, lat) * (1.0 - lava) * (1.0 - canyon);
    // Sand thins out from the heart of a dune sea, in streaks drawn out
    // downwind across its crests.
    let blown = if sand > 0.0 {
        let deep = sea.max(0.45 * ring);
        let thin = 0.45 * smoothstep(0.10, 0.38, deep + 0.30 * streaks);
        sand * lerp(thin, 1.0, smoothstep(0.12, 0.48, deep + 0.34 * streaks + 0.12 * mottled))
    } else {
        0.0
    };
    let m = Cover::of(3).lay(0, plains).lay(7, 0.85 * flows).lay(1, 0.92 * dark * (1.0 - 0.4 * dust * north)).lay(2, (0.30 * sandy * (0.5 + 0.5 * dust)).max(0.92 * blown)).lay(3, 0.8 * laid).lay(1, floor * (0.92 - 0.45 * dust)).lay(4, smoothstep(0.45, 0.8, length(slope))).lay(5, frost.max(cap)).weights();
    let zone = if frost.max(cap) > 0.5 {
        5
    } else if canyon > 0.3 {
        3
    } else if lava > 0.3 {
        2
    } else if sand > 0.5 {
        4
    } else if land.northern > 0.0 {
        1
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
