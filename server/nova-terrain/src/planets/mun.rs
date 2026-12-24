//! The Mun.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, Crater, CraterLaw, Craters};
use crate::math::{direction, dot, length, lerp, mask, mask_field, ranges, scale, smoothstep, sub, warp, Detail, Field, Highest, V};
use crate::recipe::{self, broken_where_steep, land, surfaces, Cover};
use crate::sample::{Planet, Surface};

pub fn mun() -> Planet {
    Planet {
        name: "Mun",
        radius_m: 200_000.0,
        max_level: 13,
        sea: None,
        air: None,
        seed: 0x4d55_4e00,
        max_relief_m: 12_000.0,
        dark_rock: false,
        zones: &["Highlands", "Mare", "Basin Rim", "Rayed Crater", "Rille"],
        palette: [
            // Highlands, lava, new ejecta, old lava, rock, dark highlands,
            // pale highlands, the floors of craters.
            [0.170, 0.164, 0.155],
            [0.034, 0.035, 0.038],
            [0.50, 0.49, 0.47],
            [0.068, 0.064, 0.060],
            [0.150, 0.146, 0.140],
            [0.100, 0.096, 0.090],
            [0.290, 0.282, 0.267],
            [0.070, 0.068, 0.066],
        ],
        surface: mun_surface,
        surfaces: |planet, grid| surfaces(planet, grid, mun_land, mun_ground),
        source: include_bytes!("mun.rs"),
    }
}

struct Basin {
    centre: V,
    radius_m: f64,
    /// How high its rings stand.
    ring: f64,
}
/// Old impact basins, most on the side facing Kerbin, where the crust is
/// thin and lava rose into them.
static MUN_BASINS: LazyLock<Vec<Basin>> = LazyLock::new(|| {
    [
        (14.0, -57.0, 72_000.0, 0.0),
        (34.0, -17.0, 56_000.0, 1.0),
        (27.0, 18.0, 35_000.0, 0.6),
        (8.0, 32.0, 43_000.0, 0.15),
        (17.0, 60.0, 21_000.0, 1.0),
        (-6.0, 52.0, 34_000.0, 0.15),
        (-16.0, 35.0, 18_000.0, 0.8),
        (-20.0, -17.0, 40_000.0, 0.1),
        (-25.0, -39.0, 21_000.0, 0.7),
        (57.0, 5.0, 26_000.0, 0.0),
        (-19.0, -95.0, 44_000.0, 1.2),
        (-54.0, 172.0, 92_000.0, 0.35),
        (27.0, 148.0, 22_000.0, 0.9),
        (-20.0, 129.0, 17_000.0, 0.6),
        (5.0, -140.0, 38_000.0, 0.8),
    ]
    .iter()
    .map(|&(lat, lon, radius_m, ring)| Basin { centre: direction(lat, lon), radius_m, ring })
    .collect()
});
/// Where the near side sags, m across several basins.
static MUN_SAG: LazyLock<V> = LazyLock::new(|| direction(12.0, -14.0));
/// Young craters whose rays still show: direction and radius.
static MUN_RAYED: LazyLock<Vec<(V, f64, u64)>> = LazyLock::new(|| {
    [(-43.0, -11.0, 8_500.0), (9.0, -20.0, 7_500.0), (24.0, -47.0, 4_200.0), (-9.0, 61.0, 6_000.0), (52.0, 118.0, 7_000.0), (-28.0, 140.0, 5_000.0)].iter().enumerate().map(|(i, &(lat, lon, radius))| (direction(lat, lon), radius, 700 + i as u64)).collect()
});
const MUN_LAW: CraterLaw = CraterLaw { complex_m: 9_000.0, wear: 0.8 };

/// How far a basin's outline strays, of its radius.
const RAGGED: f64 = 0.42;

/// The Mun's crust before any crater still to be seen: how high it stands,
/// how much of a place is a basin's rim, and the level lava rose to.
fn mun_crust(seed: u64, dir: V, r: f64) -> (Field, f64, f64) {
    let p = scale(dir, r);
    let ragged = mask_field(seed + 40, p, 60_000.0, 5, 0.5);
    // Rings are ranges with gaps, worn more in some places than others.
    let standing = mask_field(seed + 41, p, 55_000.0, 3, 0.5).step(-0.3, 0.25);
    let (mut low, mut rings, mut rim) = (Highest::default(), Field::flat(0.0), 0.0f64);
    for b in MUN_BASINS.iter() {
        if dot(dir, b.centre) < 1.0 - 2.15 * (b.radius_m / r) * (b.radius_m / r) {
            continue;
        }
        let away = away_from(p, b.centre, r) * (1.0 / b.radius_m);
        if away.v > 2.05 {
            continue;
        }
        // An inner floor, a mountain ring steepest inward, and a fainter
        // ring beyond it.
        let y = away + ragged * RAGGED;
        let wall = y.step(0.93, 1.02) * y.step(1.3, 1.02) * standing * b.ring;
        low.add(y.step(1.10, 0.52) * 2_300.0);
        rings = rings + wall * 1_300.0 + (y + -1.47).abs().step(0.13, 0.0) * standing * (420.0 * b.ring);
        rim = rim.max(wall.v.min(1.0));
    }
    // One wide shallow sag joins the plains of the near side.
    let sag = away_from(p, *MUN_SAG, r) + ragged * 70_000.0;
    low.add(sag.step(185_000.0, 95_000.0) * 1_500.0);
    let swell = mask_field(seed + 1, p, 85_000.0, 4, 0.62) * 1.45;
    let crust = Field { v: 420.0 - 620.0 * dir[0], g: [-620.0 / r, 0.0, 0.0] } + low.get() * -1.0 + rings + swell * 1_050.0;
    // Lava found its way up on the near side, where the crust is thin.
    let lava = -1_300.0 - 2_600.0 * smoothstep(0.15, -0.55, dir[0]) + 60.0 * swell.v;
    (crust, rim, lava)
}
/// The share of the craters made since the lava that a place still shows:
/// the plains are younger than what they buried. Where the plains are is
/// worked out roughly here, for speed.
fn mun_kept(seed: u64, dir: V, r: f64) -> f64 {
    let p = scale(dir, r);
    let lava = -1_360.0 - 2_600.0 * smoothstep(0.15, -0.55, dir[0]);
    let base = 420.0 - 620.0 * dir[0];
    // A mask is never beyond 1 either way, so most of the highlands are told
    // from the plains without working one out.
    const SWELL_M: f64 = 1_050.0;
    let mut nearest = f64::MAX;
    for b in MUN_BASINS.iter() {
        let off = sub(dir, b.centre);
        nearest = nearest.min(dot(off, off) * (r / b.radius_m) * (r / b.radius_m));
    }
    let nearest = nearest.sqrt();
    let sag = length(sub(dir, *MUN_SAG)) * r;
    let low = if nearest >= 1.10 + RAGGED && sag >= 185_000.0 + 70_000.0 {
        0.0
    } else {
        let ragged = mask(seed + 40, p, 60_000.0, 2);
        (-2_300.0 * smoothstep(1.10, 0.52, nearest + RAGGED * ragged)).min(-1_500.0 * smoothstep(185_000.0, 95_000.0, sag + 70_000.0 * ragged))
    };
    if base + low - SWELL_M >= lava {
        return MUN_KEPT.1;
    }
    if base + low + SWELL_M < lava || base + low + SWELL_M * mask(seed + 1, p, 85_000.0, 2) < lava { MUN_KEPT.0 } else { MUN_KEPT.1 }
}
const MUN_KEPT: (f64, f64) = (0.14, 0.8);
/// The craters made before the lava, which buried those that lay low.
pub fn mun_before(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 3, law: MUN_LAW, largest_m: 52_000.0, smallest_m: 11_000.0, kept: (0.85, 0.85) }
}
/// The craters made since the lava.
pub fn mun_since(planet: &Planet) -> [Craters; 2] {
    let all = Craters { seed: planet.seed + 10, law: MUN_LAW, largest_m: 22_000.0, smallest_m: 1_300.0, kept: MUN_KEPT };
    // One scattering has room for one crater to a cell: the highlands are
    // fuller than that.
    [all, Craters { seed: planet.seed + 60, largest_m: 11_000.0, smallest_m: 2_600.0, ..all }]
}
/// Every crater made since the lava whose rim is round `dir`, down to about
/// a kilometre across; and whether the ground there is a lava plain.
pub fn mun_craters_round(planet: &Planet, dir: V) -> (Vec<Crater>, bool) {
    let (s, r) = (planet.seed, planet.radius_m);
    let mut found = Vec::new();
    for craters in mun_since(planet) {
        craters.reaching(dir, r, |_| true, |c, _| mun_kept(s, c, r), |c| {
            if length(sub(c.centre, dir)) * r < c.radius_m {
                found.push(c);
            }
        });
    }
    let (crust, _, lava) = mun_crust(s, dir, r);
    (found, crust.v < lava - 60.0)
}

fn mun_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = mun_land(planet, dir, detail);
    mun_ground(planet, dir, &land, detail)
}

land! {
    /// The Mun with its lava and all but its small craters. The shape is as
    /// high as the ground, and slopes as it would had no lava come.
    MunLand { rim, rille, flooded, shore, thick, fresh, floors, rayed, broad, flood }
}

fn mun_land(planet: &Planet, dir: V, detail: &mut Detail) -> MunLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let (crust, rim, level) = mun_crust(s, dir, r);
    let mut shape = crust;
    if rim > 0.0 {
        shape = shape + ranges(s + 2, p, 13_000.0, 3) * (900.0 * rim);
    }
    // The oldest craters came before the lava, which buried what lay low.
    let (old, _, _) = mun_before(planet).at(dir, r, detail, |_, _| 0.85);
    shape = shape + old;
    let hills = detail.fbm(s + 15, p, 10_500.0, 95.0, 4, 0.5);
    // Lava fills to a level, wrinkled where it settled.
    let (mut flooded, mut shore, mut thick) = (0.0, 0.0, 0.0);
    // Low ground was uneven before the lava came, so that its shores have
    // capes and islands.
    let low = smoothstep(level + 650.0, level + 150.0, shape.v);
    let uneven = if low > 0.0 { low * 900.0 * mask(s + 18, p, 13_000.0, 4) } else { 0.0 };
    let mut mare = shape.v + hills + uneven;
    if shape.v < level + 700.0 {
        let wrinkle = mask(s + 5, warp(s + 6, p, 30_000.0, 6_000.0, 2), 26_000.0, 3).abs();
        let sea = level + detail.fbm(s + 4, p, 24_000.0, 26.0, 4, 0.5) + 75.0 * smoothstep(0.035, 0.0, wrinkle) * smoothstep(-0.1, 0.2, mask(s + 16, p, 70_000.0, 2));
        flooded = smoothstep(-40.0, 90.0, sea - mare);
        shore = smoothstep(420.0, 40.0, sea - mare);
        thick = smoothstep(-60.0, 640.0, sea - mare + 420.0 * mask(s + 19, p, 17_000.0, 4));
        // The shore is a blunt one: ground slumped onto it.
        let k = (0.5 + (sea - mare) / 160.0).clamp(0.0, 1.0);
        mare = lerp(mare, sea, k) + 80.0 * k * (1.0 - k);
        shape = shape * (1.0 - k);
        // Rilles: collapsed lava channels winding across the plains.
        let deep = smoothstep(80.0, 420.0, level - crust.v);
        if deep > 0.0 {
            let channel = mask_field(s + 7, warp(s + 8, p, 11_000.0, 4_200.0, 3), 70_000.0, 2, 0.5).distance(5e-6);
            let rille = smoothstep(620.0, 170.0, channel.v.abs()) * deep * smoothstep(0.02, 0.2, mask(s + 9, p, 80_000.0, 2));
            mare -= 240.0 * rille * k;
            // How far the lava filled it is off by what is left out so far.
            detail.omitted_m += (240.0 / 160.0 * detail.omitted_m).min(240.0) * rille;
            if rille * k > 0.3 {
                flooded = 2.0;
            }
        }
    }
    let rille = flooded > 1.0;
    let flooded = flooded.min(1.0);
    let mut h = mare;

    // Craters since.
    let (mut fresh, mut floors) = (0.0f64, 0.0f64);
    for craters in mun_since(planet) {
        let (young, new, floor) = craters.at(dir, r, detail, |c, _| mun_kept(s, c, r));
        shape = shape + young;
        h += young.v;
        (fresh, floors) = (fresh.max(new), floors.max(floor));
    }
    let mut rayed = 0.0f64;
    for &(centre, radius, seed) in MUN_RAYED.iter() {
        let Some(c) = recipe::rayed(seed, dir, r, centre, radius, MUN_LAW) else { continue };
        if let Some(up) = c.up {
            shape = shape + up;
            h += up.v;
        }
        fresh = fresh.max(c.bright);
        rayed = rayed.max(c.near);
    }
    let broad = if flooded < 1.0 { mask(s + 13, p, 90_000.0, 5) } else { 0.0 };
    let flood = if flooded > 0.0 { mask(s + 17, p, 46_000.0, 5) } else { 0.0 };
    MunLand { shape: Field { v: h, g: shape.g }, rim, rille: rille as u8 as f64, flooded, shore, thick, fresh, floors, rayed, broad, flood }
}

fn mun_ground(planet: &Planet, dir: V, land: &MunLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let MunLand { shape, rim, rille, flooded, shore, thick, mut fresh, floors, rayed, broad, flood } = *land;
    let mut h = shape.v;
    // Steep ground sheds: chutes and spurs down the walls of large craters
    // and ranges, and broken rock in them. Flat ground is left alone.
    let wear = 0.10 * smoothstep(0.12, 0.45, length(shape.g));
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, 0.0, 640.0, 3, wear);
    h += cut + broken_where_steep(s + 41, p, 7.0, length(slope), detail.steepest(length(slope), 640.0, 3, wear), detail);

    // Small craters are everywhere, whatever is under them.
    let (small, small_fresh) = craters(s + 11, dir, r, MUN_LAW, 1_200.0, 9.0, detail, |_, _| 0.55);
    h += small;
    fresh = fresh.max(0.6 * small_fresh);
    // Regolith's own unevenness.
    h += detail.fbm(s + 12, p, 700.0, 7.0, 9, 0.5);

    // The highlands are not one grey: broad pale and dark country, with
    // patches in it. Slopes shed their old dust and are paler; the floors of
    // craters hold it.
    let pale = smoothstep(-0.02, 0.30, broad) * (1.0 - flooded) + 1.1 * smoothstep(0.12, 0.42, length(shape.g));
    let dark = smoothstep(0.04, -0.28, broad) * (1.0 - flooded);
    // Lava came in many floods, some paler; its shores are strewn with what
    // was thrown over them.
    // Where it lies thin the old ground is mixed into it.
    let young = flooded * (0.93 + 0.12 * flood) * lerp(0.12, 1.0, thick);
    let older = smoothstep(-0.05, 0.22, flood + 0.35 * shore);
    let m = Cover::of(0).lay(5, 0.85 * dark).lay(6, 0.85 * pale).lay(7, 0.85 * floors).lay(1, young).lay(3, 0.9 * flooded * older * lerp(0.35, 1.0, thick)).lay(2, 0.85 * fresh).weights();
    let zone = if rayed > 0.5 {
        3
    } else if rille > 0.5 {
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
