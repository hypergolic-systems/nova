//! Kerbin.

use std::sync::LazyLock;

use crate::landform::{away_from, cliff, horn, scattered, Hill, Island, Peaks, Volcano};
use crate::math::{add, cross, direction, dot, length, lerp, mask, mask_field, noise_field, bent_ranges, ranges, scale, smoothstep, sub, unit, warp_field, Detail, Field, Highest, V};
use crate::recipe::{dunes, land, surfaces, Cover, Frayed};
use crate::sample::{Air, Planet, Sea, Surface};

/// Where the Kerbal Space Centre stands, and its ground's height.
pub const KSC_LATITUDE: f64 = -0.0972;
pub const KSC_LONGITUDE: f64 = -74.5577;
pub const KSC_HEIGHT_M: f64 = 65.0;
static KSC: LazyLock<V> = LazyLock::new(|| direction(KSC_LATITUDE, KSC_LONGITUDE));
/// The middle of the continent it is on.
static KSC_CONTINENT: LazyLock<V> = LazyLock::new(|| direction(6.0, -118.0));

pub fn kerbin() -> Planet {
    Planet {
        name: "Kerbin",
        radius_m: 600_000.0,
        max_level: 14,
        // About as stock's globe has it.
        sea: Some(Sea { deep: [0.0036, 0.0130, 0.0380], shallows: [0.0100, 0.0480, 0.1000] }),
        air: Some(Air { colour: [0.42, 0.58, 0.80], much: 0.9, rim: [0.42, 0.68, 0.86] }),
        seed: 0x4b45_5242,
        max_relief_m: 11_000.0,
        dark_rock: true,
        zones: &["Ocean", "Archipelago", "Coast", "Plains", "Steppe", "Desert", "Highlands", "Mountains", "River Valley", "Volcanic Field", "Ice"],
        palette: [
            [0.125, 0.16, 0.040],
            [0.026, 0.055, 0.016],
            [0.17, 0.135, 0.050],
            [0.32, 0.175, 0.070],
            [0.170, 0.159, 0.149],
            [0.66, 0.70, 0.76],
            [0.30, 0.25, 0.15],
            [0.026, 0.024, 0.024],
        ],
        surface: kerbin_surface,
        surfaces: |planet, grid| surfaces(planet, grid, kerbin_land, kerbin_ground),
        source: include_bytes!("kerbin.rs"),
    }
}

static KERBIN_VOLCANOES: LazyLock<Vec<Volcano>> = LazyLock::new(|| {
    [
        (11.0, -92.0, 25_000.0, 5_600.0, 1_500.0, 600.0, 1.75),
        (24.0, 31.0, 21_000.0, 4_400.0, 1_900.0, 700.0, 1.8),
        (-33.0, 118.0, 36_000.0, 6_000.0, 4_200.0, 1_300.0, 1.5),
        (47.0, -20.0, 18_000.0, 4_000.0, 1_200.0, 450.0, 1.8),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius_m, height_m, caldera_m, caldera_depth_m, hollow))| Volcano { centre: direction(lat, lon), radius_m, height_m, caldera_m, caldera_depth_m, hollow, seed: 900 + i as u64 * 10 })
    .collect()
});

/// The ground under stock's other sites, which would be under the sea without
/// it: the Island Airfield, Cove and MahiMahi. Where they are, how high each
/// building stands over the middle one, and the airfield's height were read
/// from a running KSP; the airfield's island has stock's size and its place in
/// a chain of four.
static KERBIN_SITES: LazyLock<[Island; 3]> = LazyLock::new(|| {
    let hill = |east_m, north_m, long_m, wide_m, bearing_deg: f64, height_m| Hill { east_m, north_m, long_m, wide_m, way: libm::sincos(bearing_deg.to_radians()), height_m };
    [
        Island {
            site: direction(-1.54092, -71.90989),
            reach_m: 34_000.0,
            hills: vec![
                hill(-850.0, -2_350.0, 2_900.0, 1_900.0, 55.0, 860.0),
                hill(100.0, 0.0, 2_350.0, 1_600.0, 70.0, 100.0),
                hill(-7_400.0, -8_900.0, 1_750.0, 1_300.0, 20.0, 850.0),
                hill(-7_500.0, -18_500.0, 1_250.0, 850.0, 60.0, 500.0),
                hill(-5_200.0, -25_000.0, 2_500.0, 1_450.0, 100.0, 700.0),
            ],
            ragged_m: 800.0,
            height_m: 115.0,
            yard: [0.0, 175.0, 870.0, 385.0],
            yard_fades_m: 700.0,
            // Stock's runway lies on a mound whose green is half way between
            // our grass and our woods.
            cleared: 0.5,
            stands: vec![],
            seed: 700,
        },
        // On a beach at the head of a bay.
        Island {
            site: direction(3.74748, -72.21311),
            reach_m: 11_000.0,
            hills: vec![
                hill(-1_300.0, 510.0, 1_900.0, 1_150.0, 25.0, 420.0),
                hill(1_150.0, 710.0, 1_700.0, 1_000.0, 140.0, 300.0),
                hill(-100.0, 1_060.0, 1_500.0, 1_150.0, 90.0, 180.0),
            ],
            ragged_m: 480.0,
            height_m: 3.0,
            yard: [-60.0, 70.0, 150.0, 130.0],
            yard_fades_m: 260.0,
            cleared: 0.0,
            stands: vec![[0.0, 0.0, 48.0, 0.0], [-7.0, 143.5, 9.0, 16.5], [-20.5, 162.0, 9.0, 18.5], [-34.5, 180.0, 9.0, 20.2], [-124.0, 50.0, 12.0, 15.2], [-159.0, 83.0, 18.0, 20.9]],
            seed: 720,
        },
        Island {
            site: direction(-49.80236, -120.76560),
            reach_m: 11_000.0,
            hills: vec![hill(-300.0, 100.0, 2_000.0, 1_350.0, 40.0, 20.0), hill(-1_500.0, 900.0, 1_700.0, 1_150.0, 10.0, 260.0)],
            ragged_m: 700.0,
            height_m: 65.0,
            yard: [-65.0, -55.0, 135.0, 110.0],
            yard_fades_m: 320.0,
            cleared: 0.0,
            stands: vec![[0.0, 0.0, 48.0, 0.0], [-39.5, -115.5, 9.0, -4.6], [-63.5, -129.5, 9.0, -4.9], [-86.5, -143.0, 9.0, -5.8], [-110.5, 31.5, 18.0, -3.3], [-179.0, -17.0, 12.0, -6.8]],
            seed: 740,
        },
    ]
});

/// A river's course: metres from its middle, wandering.
fn kerbin_river(s: u64, p: V) -> Field {
    let w = warp_field(s + 9, p, 60_000.0, 14_000.0, 2);
    let run = w.back(mask_field(s + 8, w.at, 230_000.0, 3, 0.45)).distance(1.2e-6);
    let bend = |k: u64, l: f64, reach: f64| {
        let n = noise_field(s + k, scale(p, 1.0 / l));
        n.map(n.v * reach, reach / l)
    };
    (run + bend(24, 7_000.0, 1_900.0) + bend(25, 2_300.0, 500.0)).abs()
}

/// The most beds of rock and broken blocks move the ground, m.
const BEDS_M: f64 = 0.9 * 230.0 / std::f64::consts::TAU * 0.77;
const BLOCKS_M: f64 = 1.0 / (1.0 - 0.55);

fn kerbin_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = kerbin_land(planet, dir, detail);
    kerbin_ground(planet, dir, &land, detail)
}

land! {
    /// Kerbin's ground before water and weather had their way with it, and all
    /// that is as wide as a hill.
    KerbinLand {
        belt, isles, walls, lava, sands, steppe, desert, quiet, river, drowned, ribs_m, ribs_left_m, bend, hard, bank,
        yard, yard_m, cleared, inland, wet, watered, scarp, hills, lie_m, erg, caught, wooded, bare,
    }
}

fn kerbin_land(planet: &Planet, dir: V, detail: &mut Detail) -> KerbinLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let site = away_from(p, *KSC, r);
    let w = warp_field(s + 1, p, 520_000.0, 150_000.0, 4);

    // Land and sea: above 0 is land. The space centre is on the east coast
    // of a continent.
    let inland_of_site = away_from(p, *KSC_CONTINENT, r).step(1_000_000.0, 150_000.0);
    let mut c = w.back(mask_field(s + 2, w.at, 820_000.0, 7, 0.5)) * 1.7 + mask_field(s + 20, p, 26_000.0, 4, 0.5) * 0.035 + inland_of_site * 0.34 + -0.02;
    if site.v < 420_000.0 {
        let east = [-KSC[1], KSC[0], 0.0];
        let l = length(east);
        let north = scale(cross(*KSC, east), 1.0 / l);
        let along = |way: V| Field { v: dot(sub(p, scale(*KSC, r)), way), g: way };
        let (east, north) = (along(scale(east, 1.0 / l)), along(north));
        // Straight past the pads, ragged farther off.
        let reach = site.step(9_000.0, 90_000.0) * 190_000.0 + 3_000.0;
        // In metres inland of it, before what is there only near by.
        let mut coast = east * -1.0 + 6_000.0 + mask_field(s + 21, p, 130_000.0, 7, 0.55) * reach;
        // Coves and points along it, in the space centre's view. They are
        // worked out only where they are not nothing.
        let by = site.step(60_000.0, 40_000.0) * coast.abs().step(7_500.0, 3_500.0);
        if by.v > 0.0 {
            coast = coast + by * mask_field(s + 85, p, 5_200.0, 4, 0.62) * 2_600.0;
        }
        // A sound behind the cape the space centre is on, north of it. Only
        // the lesser of the two tells, so it need not be worked out where it
        // cannot be that, whatever its wandering.
        const WANDERS: f64 = 4_500.0;
        const MEET: f64 = 2_500.0;
        let bent = north + east * 0.18 + -10_500.0;
        let sound = |bent: Field| (bent.rounded(300.0) + east * -0.09 + -3_000.0).over(east * -1.0 + -16_000.0, 3_000.0) * 2.5;
        if sound(Field::flat((bent.v.abs() - WANDERS).max(0.0))).v < coast.v + MEET {
            coast = coast.under(sound(bent + mask_field(s + 81, p, 14_000.0, 4, 0.5) * WANDERS), MEET);
        }
        c = c.towards(coast * (1.0 / 330_000.0), site.step(330_000.0, 60_000.0));
    }
    let shore = c.distance(1.2e-6);
    let inland = smoothstep(0.015, 0.11, c.v);
    let mut h = if c.v < 0.0 { c.step(0.0, -0.01) * -40.0 + c.step(-0.015, -0.42) * -3_600.0 } else { c.step(0.0, 0.02) * 45.0 + c.step(0.02, 0.6) * 700.0 };

    // Its shore by the space centre is a bank, not a flat.
    if site.v < 60_000.0 {
        h = h + c.step(0.0, 0.0013) * site.step(60_000.0, 30_000.0) * 24.0;
    }

    // Dry belts either side of the equator, as sinking air makes them.
    let lat = dir[2].abs();
    // They wander, and the middle of a continent is drier than its shores.
    let dry = lat + 0.16 * mask(s + 17, p, 380_000.0, 4);
    let wet = 1.75 * mask(s + 11, w.at, 700_000.0, 5) + 0.24 - 0.34 * smoothstep(0.18, 0.42, dry) * smoothstep(0.74, 0.5, dry) - 0.16 * smoothstep(0.12, 0.45, c.v) + 0.30 * smoothstep(0.60, 0.80, dry) + 0.35 * smoothstep(420_000.0, 60_000.0, site.v);
    let desert = smoothstep(-0.16, -0.32, wet) * inland;
    let steppe = smoothstep(0.12, -0.06, wet) * inland * (1.0 - desert);

    // Mountain belts, where plates met.
    let belt = mask_field(s + 3, w.at, 1_000_000.0, 4, 0.5).abs().step(0.075, 0.012) * inland;
    // Escarpments: high plateaus that end in a wall.
    let high = inland * (1.0 - belt.v) * smoothstep(120_000.0, 260_000.0, site.v);
    // (No noise is asked for where what it is wanted for is nothing anyway.)
    let high = if high > 0.0 { smoothstep(0.0, 0.13, mask(s + 6, p, 620_000.0, 2)) * high } else { 0.0 };
    let mut walls = 0.0f64;
    let mut scarp = 0.0;
    if high > 0.0 {
        let e = mask_field(s + 5, p, 240_000.0, 8, 0.47);
        let up = cliff(e.distance(1.5e-6), 150.0, 1_100.0) * 460.0 + cliff((e + -0.10).distance(1.5e-6), 110.0, 800.0) * 340.0;
        h = h + up * high;
        scarp = up.v * high;
        walls = high;
    }
    // Tablelands in the desert: mesas, and buttes left standing off them.
    let sands = desert * (1.0 - belt.v);
    if sands > 0.0 {
        let t = mask_field(s + 7, p, 13_000.0, 6, 0.5);
        let tier = |at: f64, tall: f64| cliff((t + -at).distance(2e-5), 45.0, 260.0) * tall;
        h = h + (tier(0.15, 190.0) + tier(0.27, 130.0) + tier(0.37, 70.0)) * sands;
        walls = walls.max(sands);
    }
    // The steppe lies in broad steps, each ending in a low scarp, with
    // outliers left before it.
    let steps = steppe * (1.0 - belt.v) * (1.0 - high) * smoothstep(60_000.0, 140_000.0, site.v);
    if steps > 0.0 {
        let t = mask_field(s + 70, p, 27_000.0, 5, 0.5);
        let up = cliff((t + -0.05).distance(1.5e-5), 55.0, 620.0) * 95.0 + cliff((t + -0.21).distance(1.5e-5), 45.0, 380.0) * 75.0;
        h = h + up * steps;
        walls = walls.max(0.8 * steps * smoothstep(0.04, 0.25, length(up.g)));
    }
    let mut drowned = Field::flat(0.0);
    // How fast the slope turns about, in mountains.
    let mut bend = 0.0;
    // The buttresses of its peaks, and how much of them is left out.
    let mut ribs = (0.0, 0.0);
    if belt.v > 0.0 {
        // Ranges with their spurs, and the peaks that stand on them.
        let (ridge, ridge_bend) = bent_ranges(s + 4, p, 58_000.0, 4);
        let mut peaks = Peaks::default();
        let share = ridge.step(0.04, 0.50);
        for (class, cell) in [(0, 23_000.0), (1, 11_000.0)] {
            if share.v <= 0.0 {
                break;
            }
            scattered(s + 82 + class, dir, r, cell, |centre, k| {
                let radius_m = cell * (0.38 + 0.12 * unit(k, 4));
                peaks.add(horn(p, centre, r, radius_m, radius_m * (0.32 + 0.26 * unit(k, 5)), k), 0.16 * ridge.v, detail);
            });
        }
        ribs = peaks.ribs();
        ribs = (belt.v * share.v * ribs.0, belt.v * share.v * ribs.1);
        let (peaks, peaks_bend) = peaks.get();
        h = h + belt * (ridge * 3_600.0 + peaks * share + 250.0);
        // And the hills'.
        bend = belt.v * (ridge_bend * 3_600.0 + peaks_bend * share.v + 4e-5);
        // The deepest hollows between them hold water, at the sea's level.
        let deep = belt.step(0.55, 0.9) * site.step(30_000.0, 50_000.0);
        if deep.v > 0.0 && 0.9 * ridge.v < 0.8 {
            let hollow = mask_field(s + 87, p, 42_000.0, 2, 0.5) * 0.6 + ridge * -0.9;
            drowned = hollow.step(-0.20, -0.02) * deep;
        }
    }
    // Hills over all of it, gentle on the steppe.
    let hilly = (0.2 + 0.8 * smoothstep(-0.2, 0.3, mask(s + 12, p, 160_000.0, 3))) * (1.0 - 0.55 * steppe) * (1.0 - 0.7 * desert) * smoothstep(0.0, 0.03, c.v);
    let hills = mask_field(s + 13, p, 9_000.0, 3, 0.45);
    h = h + hills * (320.0 * hilly);

    if drowned.v > 0.0 {
        h = h.towards(Field::flat(-150.0), drowned);
    }

    // Rivers: valleys cut down to the level of the sea, gorges through high
    // ground. In the mountains the valley floor climbs, and is dry.
    let (mut river, mut quiet, mut bank, mut watered) = (0.0, 0.0, f64::MIN, 0.0);
    if c.v > 0.0 {
        // Here and there a river widens to a lake, or an arm of the sea.
        let mut run = kerbin_river(s, p);
        let mut lake = Field::flat(0.0);
        // Farther from it than this neither its valley nor its green comes.
        const REACH_M: f64 = 9_700.0;
        const WIDENS_M: f64 = 1_100.0;
        let near = run.v < REACH_M + WIDENS_M;
        if near {
            lake = mask_field(s + 86, p, 46_000.0, 2, 0.5).step(-0.12, 0.22) * site.step(15_000.0, 30_000.0);
            run = run + lake * -WIDENS_M;
        }
        // Green along its banks, however dry the country.
        watered = smoothstep(9_000.0, 1_800.0, run.v) * (1.0 - belt.v);
        let gorge = high.max(sands);
        let wide = lerp(lerp(5_500.0, 2_600.0, gorge), 5_000.0 + if run.v < REACH_M && belt.v > 0.0 { 2_200.0 * mask(s + 88, p, 17_000.0, 2) } else { 0.0 }, belt.v) + 2_500.0 * smoothstep(0.04, 0.0, c.v);
        if run.v < wide {
            let bed = run.step(420.0, wide) * 26.0 + belt * (lake.step(0.7, 0.0) * 600.0) + 8.0;
            let down = run.step(wide, 520.0) * c.step(0.0, 0.004);
            quiet = smoothstep(1_500.0, 350.0, run.v) * (1.0 - belt.v * (1.0 - lake.v)) * smoothstep(0.0, 0.004, c.v);
            // Only down, and without a crease where the two meet.
            let cut = (h - bed).step(0.0, lerp(30.0, 200.0, belt.v));
            h = h.towards(bed, down * cut);
            // The channel's own banks are too small to start gullies.
            h.v -= 60.0 * cut.v * down.v * smoothstep(420.0, 230.0, run.v);
            river = down.v;
            bank = 4.0 - 64.0 * smoothstep(420.0, 230.0, run.v) - 3_000.0 * smoothstep(0.35, 0.15, river) - 200.0 * smoothstep(0.012, 0.004, c.v);
        }
    }
    // Sea cliffs, where the coast is hard.
    let hard = if site.v > 12_000.0 { smoothstep(0.02, 0.2, mask(s + 23, p, 150_000.0, 3)) * (1.0 - river) * smoothstep(12_000.0, 40_000.0, site.v) } else { 0.0 };
    if hard > 0.0 && shore.v.abs() < 30_000.0 {
        // Its slope is left out: gullies are for the land behind it.
        h.v += hard * (95.0 * smoothstep(0.0, 70.0, shore.v) + 12.0 * smoothstep(-60.0, 0.0, shore.v)) * smoothstep(26_000.0, 3_000.0, shore.v);
    }

    // Archipelagos: drowned ranges and the volcanoes that stand on them.
    let isles = if c.v < -0.01 { smoothstep(0.0, 0.14, mask(s + 10, p, 760_000.0, 2) - 0.07) * smoothstep(-0.01, -0.05, c.v) } else { 0.0 };
    if isles > 0.0 {
        let mut top = ranges(s + 30, p, 31_000.0, 4) * 2_500.0 + mask_field(s + 31, p, 210_000.0, 5, 0.6) * 5_600.0 + -2_300.0;
        let mut cones = Highest::default();
        for (class, cell) in [(0, 118_000.0), (1, 47_000.0)] {
            scattered(s + 32 + class, dir, r, cell, |centre, k| {
                let radius_m = cell * (0.13 + 0.14 * unit(k, 4));
                let v = Volcano { centre, radius_m, height_m: radius_m * (0.15 + 0.06 * unit(k, 5)), caldera_m: radius_m * 0.09, caldera_depth_m: radius_m * 0.016, hollow: 1.75, seed: k >> 8 };
                cones.add(v.field(dir, r).0);
            });
        }
        // They stand on the drowned ranges, and only the taller, or those on
        // a shoal, reach the air.
        top = top + cones.get() * 0.85;
        h = h.towards(top, (top - h).step(0.0, 60.0) * isles);
    }

    // Land for the sites that would be in the sea.
    let (mut isles, mut yard) = (isles, (0.0, 0.0));
    let mut cleared = 0.0;
    if c.v < 0.0 {
        for island in KERBIN_SITES.iter() {
            if let Some(raised) = island.raise(p, dir, r, h) {
                h = raised.up;
                isles = isles.max(raised.isle);
                yard = (raised.yard, raised.level_m);
                cleared = island.cleared * raised.yard;
                bend = raised.bend;
            }
        }
    }

    let mut lava = 0.0f64;
    for v in KERBIN_VOLCANOES.iter() {
        let (up, rock) = v.field(dir, r);
        h = h + up;
        lava = lava.max(rock);
    }

    // What is not asked for where nothing comes of it, with room for what the
    // finest ground adds.
    let (_, snows) = kerbin_lines(lat, desert);
    let lie_m = if walls > 0.0 && belt.v < 0.3 { 110.0 * mask(s + 24, p, 5_200.0, 3) } else { 0.0 };
    let erg = if sands > 0.0 { smoothstep(0.02, 0.12, mask(s + 26, p, 130_000.0, 4)) } else { 0.0 };
    let caught = if h.v > snows - 5_000.0 { mask(s + 100, p, 62_000.0, 4) } else { 0.0 };
    let wooded = if site.v > 5_500.0 { 0.8 * mask(s + 15, p, 40_000.0, 6) + 0.8 * wet } else { 0.0 };
    let bare = if steppe.max(desert) > 0.0 { mask(s + 29, p, 60_000.0, 6) } else { 0.0 };
    KerbinLand {
        shape: h, belt: belt.v, isles, walls, lava, sands, steppe, desert, quiet, river, drowned: drowned.v, ribs_m: ribs.0, ribs_left_m: ribs.1, bend, hard, bank,
        yard: yard.0, yard_m: yard.1, cleared, inland: c.v, wet, watered, scarp, hills: hills.v, lie_m, erg, caught, wooded, bare,
    }
}

/// The heights bare rock and snow begin about, m.
fn kerbin_lines(lat: f64, desert: f64) -> (f64, f64) {
    (lerp(4_100.0, 2_000.0, smoothstep(0.35, 0.91, lat)) + 700.0 * desert, lerp(3_900.0, 1_700.0, smoothstep(0.25, 0.88, lat)) + 900.0 * desert)
}

fn kerbin_ground(planet: &Planet, dir: V, land: &KerbinLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let site = length(sub(p, scale(*KSC, r)));
    let lat = dir[2].abs();
    let KerbinLand { shape, belt, isles, walls, lava, sands, steppe, desert, quiet, river, drowned, hard, bank, inland, .. } = *land;

    // What water made of it: gullies down every slope, deepest in hard high
    // rock, then broken rock on what is steep.
    let calm = smoothstep(5_500.0, 14_000.0, site) * (1.0 - land.yard);
    let dry = smoothstep(-90.0, 5.0, shape.v);
    let wear = (0.075 + 0.05 * steppe + 0.075 * belt.max(isles).max(0.9 * walls).max(1.4 * lava)) * (1.0 - 0.6 * sands) * calm * dry * (1.0 - quiet);
    let hewn = dry * (1.0 - river) * (1.0 - drowned);
    let mut h = shape.v + land.ribs_m * hewn;
    detail.omitted_m += land.ribs_left_m * hewn;
    let mut slope = shape.g;
    // How many times as steep the bed of rock here makes it.
    let mut ledge = 1.0;
    if wear > 0.0 {
        let cut;
        (cut, slope) = detail.erode(s + 40, p, dir, shape.g, land.bend, 3_800.0, 5, wear);
        h += cut;
        // Down to the flutes in a rock face, where there is one.
        let faces = walls.max(belt);
        if faces > 0.0 {
            let cut;
            (cut, slope) = detail.erode(s + 48, p, dir, slope, 0.0, 118.75, 2, 0.16 * faces * calm * dry * (1.0 - quiet));
            h += cut;
        }
        let steep = length(slope);
        // Mountain faces are broken into crags.
        let crags = 13.0 * belt;
        let bare = |steep: f64| calm * dry * smoothstep(lerp(0.3, 0.12, walls), 0.8, steep);
        // Gullies too fine for this spacing may make it steeper, and barer:
        // what beds and blocks could then move it by.
        let finest = detail.steepest(detail.steepest(steep, 3_800.0, 5, wear), 118.75, 2, 0.16 * faces);
        if finest > steep {
            detail.omitted_m = 1.9 * detail.omitted_m + bare(finest) * (BEDS_M + (28.0 + crags) * BLOCKS_M);
        }
        let bare = bare(steep);
        if bare > 0.0 {
            // Beds of rock stand out as ledges, level in the plateaus and
            // tilted where mountains were pushed up. The face between them
            // is broken; the steeper it is the farther a block stands out
            // of it, measured upward.
            // Between the two there are none, so that they need not agree.
            let hard = bare * smoothstep(0.0, 0.35, walls) * smoothstep(0.3, 0.1, belt);
            if hard > 0.0 {

                (h, ledge) = detail.beds(h, land.lie_m, 230.0, 0.9 * hard);
            }
            h += bare * detail.broken(s + 19, p, 230.0, 15.0 + 13.0 * smoothstep(0.7, 1.8, steep) + crags, 7, 0.55);
        }
    }
    // How deep in a gully the place is, m; and how low in the rolling ground,
    // for what grows there.
    let gully_m = shape.v + land.ribs_m * hewn - h;
    let rolls = detail.fbm(s + 14, p, 1_300.0, lerp(16.0, 6.0, steppe.max(desert)), 9, 0.47);
    h += calm * dry * (1.0 - 0.6 * river) * (1.0 - quiet) * rolls;

    // No gully ends in a pool below the river's own banks.
    h = h.max(bank);
    // Sand seas in the dry lowlands.
    if sands > 0.0 {
        let erg = sands * calm * (1.0 - river) * land.erg * smoothstep(0.30, 0.08, length(shape.g));
        if erg > 0.0 {
            h += erg * (dunes(s + 27, p, 430.0, 40.0, detail) + dunes(s + 28, p, 90.0, 4.0, detail));
        }
    }

    // The shallows and the strand, where the sea levels the ground.
    let soft = 1.0 - hard;
    if h.abs() - detail.omitted_m < 40.0 {
        // The finest ground may be in it though this is not.
        detail.omitted_m *= 1.0 + soft;
    }
    if h.abs() < 40.0 {
        h = lerp(h, h * (h.abs() + 5.0) / 45.0, soft);
    }

    // The other sites' level ground, which may be as low as a beach.
    h = lerp(h, land.yard_m, land.yard);

    // The space centre's ground.
    let flat = smoothstep(13_000.0, 5_500.0, site);
    if flat > 0.0 {
        let inland_m = inland * 330_000.0;
        let apron = 0.30 * smoothstep(-160.0, 330.0, inland_m) + 0.70 * smoothstep(60.0, 2_300.0, inland_m);
        h = lerp(h, lerp(h.min(-6.0), KSC_HEIGHT_M, apron), flat);
    }

    let icy = if lat > 0.885 { smoothstep(0.915, 0.95, lat + 0.03 * mask(s + 14, p, 60_000.0, 3)) } else { 0.0 };
    let (line, snows) = kerbin_lines(lat, desert);
    // Going up: woods and sand give way to thin dry grass, that to bare
    // rock, and snow comes to lie in that, more of it the higher. Low ground
    // is out of reach of both whatever the masks say.
    let steep = length(slope) * ledge;
    // A ledge on a face is as bare as the face: what grows or lies there
    // needs more than its few metres.
    let face = steep.max(0.8 * length(slope));
    let mut up = h;
    if h + 1_500.0 > line - 1_700.0 {
        up += 800.0 * mask(s + 16, p, 6_000.0, 5);
        up += 700.0 * belt * land.hills;
    }
    // What grows, lies or stands bare has an edge, and a ragged one: how that
    // runs, and by how much more the gullies hold what the ribs shed.
    let mut frayed = Frayed::at(s + 110, p, 4_000.0, detail);
    // Stock's sites stand on an even mixture.
    frayed.shown *= 1.0 - land.yard;
    let gully = ((shape.v - h) / 45.0).clamp(-1.0, 1.0);
    let mut snow = 0.0;
    if h > snows - 3_500.0 {
        // It does not lie on a face, and wind strips it from the ribs
        // between gullies.
        let rib = smoothstep(0.0, 60.0, h - shape.v);
        let lies = smoothstep(0.85, 0.52, lerp(face, face.max(length(shape.g)), rib) + 0.35 * rib);
        if lies > 0.0 {
            // Some massifs catch it and others hardly any, in ragged patches;
            // and the side away from the sun and the wind keeps it. By height
            // alone it would draw a ring round every hollow.
                        let shade = -(shape.g[2] * (6.0 * dir[2]).clamp(-1.0, 1.0) + 0.6 * dot(shape.g, [0.55, -0.80, 0.2]));
            let deep = h + 2_600.0 * land.caught + 900.0 * (2.2 * shade).clamp(-1.0, 1.0) + 500.0 * (up - h) / 800.0;
            let much = smoothstep(snows - 200.0, snows + 2_300.0, deep - 350.0 * rib);
            // It thins out in drifts with rock between them, not in one sheet
            // growing paler: but for what they come to, where the ground is
            // not looked at finely enough for them.
            if much > 0.0 {
                let shown = detail.shown(1_100.0);
                let mut share = smoothstep(0.20, 0.75, much);
                if shown > 0.0 {
                    share = lerp(share, smoothstep(0.38, 0.56, much + 0.75 * mask(s + 101, p, 1_100.0, 4)), shown);
                }
                snow = 0.95 * frayed.edge(share * lies, 0.35);
            }
        }
    }
    let high = up - 260.0 * gully;
    let rock = frayed.edge(smoothstep(line - 700.0, line + 300.0, high).max(smoothstep(lerp(0.42, 0.55, belt), lerp(0.75, 0.95, belt), face)), 0.55);
    let thin = frayed.edge(smoothstep(line - 1_500.0, line - 700.0, high), 0.8);
    // Woods, with grass about the space centre, whose own lawns are, and thinner
    // where a site has them cleared.
    let mut woods = smoothstep(line - 700.0, line - 1_600.0, up) * smoothstep(5_500.0, 15_000.0, site) * (1.0 - land.cleared);
    // Water gathers in gullies and hollows and by rivers, and stays on slopes
    // turned from the Sun or toward the wind, which comes from the east. On
    // level ground it follows old swales. -1 dry to 1 damp.
    let east = [-dir[1], dir[0], 0.0];
    let turned = -(shape.g[2] * (4.0 * dir[2]).clamp(-1.0, 1.0) + 0.8 * dot(shape.g, east));
    let swale = 1.0 - 2.5 * mask(s + 130, p, 5_200.0, 4).abs();
    let damp = (0.75 * (gully_m / 28.0).clamp(-1.0, 1.0) + 0.45 * lerp(0.6 * swale, (-rolls / 9.0).clamp(-1.0, 1.0), 0.5 * calm) + 0.5 * (2.0 * turned).clamp(-1.0, 1.0) + 0.4 * land.watered - 0.1).clamp(-1.0, 1.0);
    if woods > 0.0 {
        woods *= smoothstep(-0.30, 0.25, land.wooded) * lerp(0.16, 1.0, smoothstep(-0.55, 0.40, damp).max((4.0 * land.cleared).min(1.0)));
        // They leave steep ground, and have a ragged edge.
        // They cover whole countries: hard edges from as far away as rock and
        // snow have them would make a planet in camouflage.
        let near = Frayed { shown: frayed.shown * smoothstep(8.0, 32.0, 4_000.0 / detail.spacing_m), ..frayed };
        woods = near.edge(woods * (1.0 - 0.45 * smoothstep(0.25, 0.6, face)), 1.0);
    }
    // Copses on the plain the space centre is on, off its lawns.
    woods = woods.max(0.45 * smoothstep(3_000.0, 4_800.0, site) * smoothstep(20_000.0, 12_000.0, site) * smoothstep(0.05, 0.6, damp) * (1.0 - thin));
    // Where it is dry the grass is thin and pale, and bare earth shows on the
    // steeper of it.
    let parched = smoothstep(0.15, -0.7, damp) * (1.0 - icy) * smoothstep(2_300.0, 4_500.0, site);
    // Two rocks, one over the other in thick folded sheets that come and go.
    let faced = smoothstep(0.35, 0.65, face).max(0.6 * rock) * calm * smoothstep(0.3, 0.0, isles);
    let mut dark = 0.0;
    if faced > 0.0 {
        // Where the ground is not looked at finely enough for them, what they
        // come to between them.
        let shown = detail.shown(1_450.0);
        let mut share = 0.47;
        if shown > 0.0 {
            let sheet = (shape.v + dot(p, [0.31, -0.27, 0.36])) / 620.0;
            let lies = mask(s + 90, add(scale(p, 1.0 / 2_900.0), [0.3 * sheet, 0.5 * sheet, 0.8 * sheet]), 1.0, 3);
            share = lerp(share, smoothstep(-0.02, 0.12, lies + 0.10 * frayed.by), shown);
        }
        dark = faced * share;
    }
    // Ribs weather dark, and what falls from them lies pale between.
    if belt > 0.0 {
        let stands = smoothstep(-0.9, 0.3, (h - shape.v) / 80.0) * faced;
        dark = dark.max(0.85 * stands * belt * smoothstep(0.0, 0.1, wear));
    }
    // Deserts are gravel and pale dust as much as sand, steppes greener in
    // some places than in others.
    let m = Cover::of(0).lay(1, woods).lay(2, steppe * (0.86 + 0.5 * land.bare)).lay(3, desert).lay(2, 0.38 * parched * (1.0 - steppe.max(desert)).max(0.0)).lay(3, 0.18 * parched * smoothstep(0.20, 0.45, face)).lay(4, 0.7 * desert * smoothstep(0.0, 0.35, land.bare)).lay(6, 0.5 * desert * smoothstep(0.0, -0.3, land.bare)).lay(0, 0.7 * land.watered * steppe.max(desert)).lay(1, 0.55 * land.watered * steppe.max(desert)).lay(2, thin).lay(4, rock).lay(7, lava.max(dark)).lay(6, smoothstep(9.0, 3.0, h)).lay(5, icy.max(snow)).weights();

    let zone = if h < 0.0 {
        if river > 0.5 {
            8
        } else if isles > 0.4 {
            1
        } else {
            0
        }
    } else if icy > 0.6 {
        10
    } else if lava > 0.3 {
        9
    } else if isles > 0.3 {
        1
    } else if river > 0.5 {
        8
    } else if belt > 0.35 {
        7
    } else if h < 6.0 || inland < 0.02 {
        2
    } else if land.scarp > 250.0 {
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
