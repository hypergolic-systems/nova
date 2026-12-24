//! Ike: a mountain range with no planet under it.
//!
//! Dark, and too small to have pulled itself round: bent ranges up to a tenth
//! of its radius high wall in deep hollows. Nothing ever melted here, so there
//! is no lava; what lies level in the hollows is dust that Duna's winds lost,
//! dull red on the side that always faces it. Duna's pull has also combed the
//! ground between into grooves, ring on ring about the place under it. Walls
//! too steep to stand have come down in slides that ran across whole hollows,
//! and boulders lie wherever something fell.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, horn, scattered, CraterLaw, Craters};
use crate::math::{direction, dot, length, lerp, mask, mask_field, noise, ranges, scale, smoothstep, sub, unit, warp, Detail, Field, Highest, V};
use crate::planets::path::Path;
use crate::recipe::{broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn ike() -> Planet {
    Planet {
        name: "Ike",
        radius_m: 130_000.0,
        max_level: 12,
        sea: None,
        air: None,
        seed: 0x494b_4500,
        max_relief_m: 18_000.0,
        dark_rock: false,
        zones: &["Midlands", "Mountains", "Lowlands", "Grooved Ground", "Dark Band", "Landslide"],
        palette: [
            // Grey ground, the dark band, Duna's dust, dark ground, rock,
            // rubble, pale crests, dust on grey.
            [0.090, 0.089, 0.090],
            [0.019, 0.019, 0.021],
            [0.112, 0.086, 0.074],
            [0.042, 0.041, 0.042],
            [0.100, 0.097, 0.096],
            [0.070, 0.068, 0.067],
            [0.200, 0.198, 0.196],
            [0.094, 0.086, 0.082],
        ],
        surface: ike_surface,
        surfaces: |planet, grid| surfaces(planet, grid, ike_land, ike_ground),
        source: concat!(include_str!("ike.rs"), include_str!("path.rs")).as_bytes(),
    }
}

/// The ranges: through these places, half as wide in km.
static RANGES: LazyLock<[Path; 6]> = LazyLock::new(|| {
    [
        // Eastern, with the highest ground.
        Path::new(&[(66.0, -140.0, 8.0), (45.0, -165.0, 13.0), (25.0, 178.0, 16.0), (6.0, -174.0, 9.0), (-18.0, -160.0, 12.0), (-44.0, -146.0, 13.0), (-64.0, -118.0, 6.0)]),
        // Central, bent round a hollow.
        Path::new(&[(40.0, -76.0, 9.0), (24.9, -84.0, 15.0), (4.0, -104.0, 13.0), (-18.0, -102.0, 11.0), (-31.0, -76.0, 10.0), (-17.0, -44.0, 12.0), (12.0, -31.0, 8.0), (24.0, -36.0, 4.0)]),
        // Western, and the one that comes down from it.
        Path::new(&[(56.0, 132.0, 9.0), (62.0, 90.0, 13.0), (57.0, 55.0, 12.0), (46.0, 25.0, 10.0), (40.0, -14.0, 7.0), (36.0, -30.0, 3.0)]),
        Path::new(&[(50.0, 40.0, 9.0), (28.0, 50.0, 13.0), (6.0, 48.0, 8.0), (-17.0, 57.0, 11.0), (-40.0, 54.0, 7.0)]),
        // South eastern.
        Path::new(&[(18.0, 104.0, 5.0), (3.0, 118.0, 11.0), (-18.0, 128.0, 17.0), (-36.0, 142.0, 11.0), (-20.0, 164.0, 7.0)]),
        // Southern.
        Path::new(&[(-52.0, 88.0, 11.0), (-70.0, 60.0, 15.0), (-84.0, 150.0, 17.0), (-68.0, 168.0, 8.0)]),
    ]
});
/// The highest peaks: latitude, longitude, half as wide as they are in km, and
/// how high over the range they stand on.
static PEAKS: LazyLock<Vec<(V, f64, f64, u64)>> = LazyLock::new(|| {
    [
        (25.26, 178.29, 15.0, 4_300.0),
        (24.86, -83.73, 14.0, 3_900.0),
        (28.5, 52.0, 12.0, 3_000.0),
        (-18.5, 129.0, 14.0, 3_300.0),
        (-71.0, 70.0, 14.0, 3_100.0),
        (-44.0, -146.0, 12.0, 2_800.0),
        (62.0, 92.0, 12.0, 2_700.0),
        (-16.0, -45.0, 11.0, 2_700.0),
        (4.0, -104.0, 11.0, 2_300.0),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, km, high))| (direction(lat, lon), km * 1e3, high, 0x9e37 * (i as u64 + 5)))
    .collect()
});
/// The hollows: latitude, longitude, radius in km, how high its floor is,
/// and how full of dust: 0 is all over the floor, -1 nearly none.
static HOLLOWS: LazyLock<Vec<(V, f64, f64, f64)>> = LazyLock::new(|| {
    [
        (-13.0, 24.5, 34.0, 110.0, 0.00),
        (-9.0, -73.0, 29.0, 2_300.0, 0.00),
        (30.0, 122.0, 27.0, 1_100.0, -0.55),
        (6.0, -143.0, 23.0, 2_600.0, -0.45),
        (80.6, -96.8, 27.0, 350.0, 0.00),
        (-41.0, -108.0, 21.0, 2_100.0, -0.80),
        (-46.0, -14.0, 24.0, 1_700.0, -0.50),
        (-62.0, 14.0, 20.0, 2_200.0, -1.00),
        (-5.0, 93.0, 20.0, 1_900.0, -0.60),
        (1.0, 164.0, 17.0, 3_000.0, -0.30),
        (27.0, 74.0, 18.0, 2_700.0, -1.00),
        (9.0, -57.0, 13.0, 3_200.0, -1.00),
        (-50.0, 167.0, 17.0, 2_900.0, -0.70),
    ]
    .iter()
    .map(|&(lat, lon, km, m, fill)| (direction(lat, lon), km * 1e3, m, fill))
    .collect()
});
/// How far a hollow's outline strays, of its radius.
const RAGGED: f64 = 0.45;

/// The dark band, bent like a boomerang, and two patches of the same.
static BAND: LazyLock<[Path; 3]> = LazyLock::new(|| {
    [
        Path::new(&[(47.0, 4.0, 5.0), (25.0, -14.0, 15.0), (0.0, -32.0, 21.0), (-18.0, -62.0, 19.0), (-31.0, -102.0, 7.0)]),
        Path::new(&[(12.0, -172.0, 9.0), (0.0, -158.0, 14.0)]),
        Path::new(&[(30.0, 118.0, 8.0), (20.0, 140.0, 13.0)]),
    ]
});
/// The slides, each from its head to its toe.
static SLIDES: LazyLock<[Path; 3]> = LazyLock::new(|| {
    [
        Path::new(&[(-9.5, 38.0, 3.0), (-10.5, 33.0, 5.0), (-12.5, 25.5, 8.5)]),
        Path::new(&[(17.0, 172.0, 2.5), (10.0, 167.5, 4.0), (3.0, 164.0, 7.0)]),
        Path::new(&[(-22.0, -70.0, 2.5), (-16.0, -72.0, 4.5), (-10.0, -75.0, 7.5)]),
    ]
});
/// Beyond this an outline that is ragged by less than it reaches nothing.
const FAR_M: f64 = 30_000.0;

const IKE_LAW: CraterLaw = CraterLaw { complex_m: 16_000.0, wear: 0.9 };
/// Its craters, but for the smallest and the hollows.
pub fn ike_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 10, law: IKE_LAW, largest_m: 17_000.0, smallest_m: 1_000.0, kept: (0.36, 0.36) }
}

fn ike_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = ike_land(planet, dir, detail);
    ike_ground(planet, dir, &land, detail)
}

land! {
    /// Ike but for its grooves, its boulders and its small craters.
    IkeLand { high, pond, foot, slide, band, bend, fresh, broad, patchy, tone }
}

fn ike_land(planet: &Planet, dir: V, detail: &mut Detail) -> IkeLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let ragged = mask_field(s + 40, p, 34_000.0, 5, 0.52);
    let swell = mask_field(s + 1, p, 62_000.0, 4, 0.55);
    let mut shape = swell * 2_600.0 + 5_100.0;

    // Ranges: a broad back, and crests on it.
    let mut belt = Highest::default();
    for range in RANGES.iter() {
        if let Some(inside) = range.inside(p, r, 7_000.0, FAR_M) {
            belt.add((inside + ragged * 17_000.0).step(-13_000.0, 11_000.0));
        }
    }
    let belt = belt.get();
    shape = shape + belt * 2_100.0;
    let crests = belt.step(-0.02, 0.75) * 0.78 + 0.22;
    let mut bend = 0.0;
    shape = shape + ranges(s + 2, p, 19_000.0, 5) * crests * 3_300.0;
    let mut high = belt.v;
    for &(centre, radius_m, high_m, k) in PEAKS.iter() {
        // A summit on a mountain: one alone is blunt when it is this wide.
        for (radius_m, high_m, k) in [(radius_m, 0.80 * high_m, k), (0.36 * radius_m, 0.34 * high_m, k + 1)] {
            let peak = horn(p, centre, r, radius_m, high_m, k);
            if peak.up.v > 0.0 {
                shape = shape + peak.up;
                bend += peak.bend;
                high = high.max(peak.up.v / high_m);
            }
        }
    }

    // Hollows, bowls with one long wall, and the dust lying in them.
    let (mut dust, mut foot) = (-1e5f64, 0.0f64);
    for &(centre, radius_m, level, fill) in HOLLOWS.iter() {
        let near = 1.6 * radius_m / r;
        if dot(dir, centre) < 1.0 - 0.5 * near * near {
            continue;
        }
        let y = away_from(p, centre, r) * (1.0 / radius_m) + ragged * RAGGED;
        let deep = y.step(1.12, 0.50);
        shape = shape.towards(Field::flat(level - 420.0) + ragged * 900.0 + swell * 600.0, deep);
        // Only within its own bowl.
        dust = dust.max(level - 6_000.0 * smoothstep(0.72, 1.10, y.v) + 700.0 * fill);
        foot = foot.max(4.0 * deep.v * (1.0 - deep.v));
    }

    let (large, fresh, _) = ike_craters(planet).at(dir, r, detail, |_, _| 0.36);
    shape = shape + large;
    let mut h = shape.v + detail.fbm(s + 15, p, 7_000.0, 150.0, 4, 0.5);

    // Slides: a sheet of rubble with a blunt edge, furrowed the way it ran.
    let mut slide = 0.0f64;
    for path in SLIDES.iter() {
        let Some(inside) = path.inside(p, r, 2_500.0, 6_000.0) else { continue };
        let inside = inside + mask_field(s + 60, p, 7_000.0, 4, 0.5) * 3_800.0;
        slide = slide.max(smoothstep(-100.0, 750.0, inside.v));
    }

    let mut pond = 0.0;
    if dust > h - 400.0 {
        let level = dust + detail.fbm(s + 4, p, 9_000.0, 14.0, 3, 0.5);
        let k = (0.5 + (level - h) / 260.0).clamp(0.0, 1.0);
        h = lerp(h, level, k) + 130.0 * k * (1.0 - k);
        shape = shape * (1.0 - k);
        pond = smoothstep(0.55, 1.0, k);
    }
    h += 190.0 * slide;
    // What came down lies on the dust.
    pond *= 1.0 - slide;

    let mut band = -1e6f64;
    for path in BAND.iter() {
        if let Some(inside) = path.inside(p, r, 6_000.0, 1.2 * FAR_M) {
            band = band.max(inside.v);
        }
    }
    let broad = mask(s + 13, warp(s + 14, p, 40_000.0, 14_000.0, 2), 66_000.0, 5);
    let patchy = mask(s + 17, p, 15_000.0, 5);
    let tone = mask(s + 19, warp(s + 14, p, 40_000.0, 14_000.0, 2), 29_000.0, 5);
    // Sharp on one stretch of its edge and drawn out over tens of kilometres
    // on another.
    let drawn_out = 4_000.0 + 10_000.0 * smoothstep(-0.15, 0.25, broad);
    let band = smoothstep(-1.2 * drawn_out, drawn_out, band + 21_000.0 * ragged.v + 9_000.0 * patchy);
    IkeLand { shape: Field { v: h, g: shape.g }, high, pond, foot, slide, band, bend, fresh, broad, patchy, tone }
}

fn ike_ground(planet: &Planet, dir: V, land: &IkeLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let IkeLand { shape, high, pond, foot, slide, band, bend, fresh, broad, patchy, tone } = *land;
    let mut h = shape.v;
    let steep = length(shape.g);

    // Grooves, ring on ring about the place under Duna: rows of pits where
    // the ground was pulled apart.
    let under_duna = away_from(p, [1.0, 0.0, 0.0], r).v;
    let combed = smoothstep(0.10, 0.24, mask(s + 20, p, 52_000.0, 3) + 0.12 * smoothstep(1.7 * r, 0.9 * r, under_duna)) * smoothstep(14_000.0, 24_000.0, under_duna) * smoothstep(1.85 * r, 1.75 * r, under_duna) * (1.0 - pond) * (1.0 - slide) * smoothstep(0.42, 0.22, steep) * smoothstep(0.5, 0.25, high);
    if combed > 0.0 {
        const APART_M: f64 = 4_300.0;
        let w = detail.shown(1_300.0);
        detail.omitted_m += 330.0 * combed * (1.0 - w);
        if w > 0.0 {
            let at = (under_duna + 4_200.0 * mask(s + 23, p, 21_000.0, 3)) / APART_M;
            let row = libm::floor(at);
            let off = (at - row - 0.5).abs() * APART_M;
            // Each ends and begins again.
            let along = noise(s + 24, [p[0] / 9e9 + row * 0.71, p[1] / 13_000.0, p[2] / 13_000.0]);
            let pits = 0.72 + 0.28 * noise(s + 25, [row * 0.37, p[1] / 1_250.0, p[2] / 1_250.0]);
            let groove = smoothstep(780.0, 200.0, off) * smoothstep(-0.42, -0.10, along) * pits;
            h += combed * w * (50.0 * smoothstep(2_000.0, 800.0, off) * smoothstep(-0.42, -0.10, along) - 330.0 * groove);
        }
    }

    // Rock with chutes in it; the dust has none.
    let wear = 0.15 * smoothstep(0.15, 0.55, steep);
    let (cut, slope) = detail.erode(s + 41, p, dir, shape.g, bend, 1_500.0, 5, wear);
    h += cut + broken_where_steep(s + 42, p, 11.0, length(slope), detail.steepest(length(slope), 1_500.0, 5, wear), detail);

    if slide > 0.0 {
        h += slide * (detail.ridged(s + 61, warp(s + 62, p, 3_000.0, 700.0, 2), 1_250.0, 34.0, 3, 0.55) + detail.broken(s + 63, p, 210.0, 13.0, 4, 0.55));
    }
    let bare = 1.0 - pond;
    let (small, small_fresh) = craters(s + 11, dir, r, IKE_LAW, 900.0, 9.0, detail, |_, _| 0.40);
    h += small * lerp(0.45, 1.0, bare);
    h += detail.fbm(s + 12, p, 520.0, 9.0, 9, 0.53) * lerp(0.22, 1.0, bare);

    // Boulders, below whatever they fell from.
    let strewn = (smoothstep(0.16, 0.40, steep) * smoothstep(0.95, 0.60, steep)).max(0.9 * slide).max(0.55 * foot * bare) * bare;
    let strewn = strewn * smoothstep(-0.25, 0.15, patchy + 0.5 * mask(s + 26, p, 1_700.0, 2));
    if strewn > 0.0 {
        for (k, cell_m) in [(27, 150.0), (28, 62.0)] {
            let widest = 0.11 * cell_m;
            let w = detail.shown(2.0 * widest);
            detail.omitted_m += 0.95 * widest * (1.0 - w);
            if w > 0.0 {
                let mut up = 0.0f64;
                scattered(s + k, dir, r, cell_m, |centre, lot| {
                    let size = widest * (0.35 + 0.65 * unit(lot, 1));
                    let d = length(sub(centre, dir)) * r;
                    // Where they thin out they are smaller, not cut off.
                    let grown = smoothstep(0.0, 0.2, strewn - 0.9 * unit(lot, 2));
                    if grown > 0.0 && d < size {
                        // Blocks, not balls: flat on top, one side higher.
                        let lean = 1.0 + 0.35 * dot(sub(dir, centre), [unit(lot, 3) - 0.5, unit(lot, 4) - 0.5, unit(lot, 5) - 0.5]) * r / size;
                        up = up.max(grown * 0.95 * size * (0.45 + 0.4 * unit(lot, 6)) * smoothstep(size, 0.52 * size, d) * lean);
                    }
                });
                h += w * up;
            }
        }
    }

    let fray = Frayed::at(s + 90, p, 2_600.0, detail);
    // Dust on dust has no hard edge: that is for what lies in hollows.
    let soft = |share: f64, much: f64| lerp(share, fray.edge(share, much), 0.35);
    let facing = smoothstep(-0.35, 0.85, dir[0]);
    // Dust lies where it is level, and on Duna's side in the lee of things.
    let level = smoothstep(0.42, 0.10, length(slope));
    let film = soft(level * smoothstep(-0.12, 0.30, 0.55 * broad + 0.6 * patchy + 0.36 * facing - 0.14), 0.6) * (1.0 - 0.75 * high.clamp(0.0, 1.0));
    let red = pond * smoothstep(-0.12, 0.22, tone + 0.6 * patchy) * facing;
    // The low ground is the darkest, so that its lumps are seen from afar.
    let low = smoothstep(5_600.0, 2_600.0, shape.v);
    let dark = soft(smoothstep(0.04, -0.30, broad + 0.4 * patchy - 0.22 * low), 0.5);
    let crest = smoothstep(0.30, 0.80, high) * smoothstep(-0.25, 0.2, patchy + 0.5 * tone) + 0.6 * smoothstep(0.35, 0.75, steep);
    let black = fray.edge(band, 0.7) * lerp(0.68, 1.0, smoothstep(0.22, -0.10, tone + 0.3 * patchy));
    let m = Cover::of(0)
        .lay(3, 0.75 * dark)
        .lay(6, 0.62 * crest)
        .lay(1, 0.92 * black * (1.0 - 0.35 * smoothstep(0.35, 0.75, steep)))
        .lay(6, 0.45 * fresh.max(0.7 * small_fresh))
        .lay(5, 0.8 * slide)
        .lay(7, 0.40 * film * (1.0 - 0.55 * black))
        .lay(7, 0.60 * pond)
        .lay(3, 0.70 * pond * smoothstep(0.16, -0.16, tone + 0.6 * patchy))
        .lay(2, 0.28 * red)
        .weights();
    let zone = if slide > 0.5 {
        5
    } else if pond > 0.5 {
        2
    } else if band > 0.5 {
        4
    } else if high > 0.5 {
        1
    } else if combed > 0.5 {
        3
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
