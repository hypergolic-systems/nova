//! Eve: Venus, had it kept its seas.
//!
//! Its crust does not move in plates, so nothing is in lines round the world.
//! Lava has flooded most of the land into dark plains, flow over flow, with
//! blunt round domes and low shields on them. Out of the plains stand old
//! highlands: plateaus creased both ways, walled in places by belts of folded
//! mountains. A great rift is pulled open in the east. The air is so thick
//! that small bodies never reach the ground: craters are few and large, and
//! none is old. High up it is cool enough for a pale frost of metal salts, so
//! that from orbit pale ground is ground thin air lies over: the places to
//! leave from.
//!
//! Its seas, its round lake, its rift and its highest mountain lie where
//! stock's do.
//!
//! Worth the journey: Olympus, whose summit crater is level ground above most
//! of the air; and the round lake, with its island in the middle.

use std::sync::LazyLock;

use crate::landform::{away_from, scattered, CraterLaw, Craters, Volcano};
use crate::math::{cross, direction, dot, length, lerp, mask, mask_field, noise, noise_field, normalize, ranges, scale, smoothstep, sub, unit, warp, warp_field, Detail, Field, Highest, V};
use crate::recipe::{broken_where_steep, dunes, land, surfaces, Cover, Frayed, DUNE_WIND};
use crate::sample::{Air, Planet, Sea, Surface};
use crate::strokes::{folds, Belt, Strokes};

pub fn eve() -> Planet {
    Planet {
        name: "Eve",
        radius_m: 700_000.0,
        max_level: 14,
        sea: Some(Sea { deep: [0.1800, 0.1380, 0.2140], shallows: [0.2320, 0.1780, 0.2640] }),
        air: Some(Air { colour: [0.52, 0.36, 0.72], much: 1.0, rim: [0.55, 0.42, 0.90] }),
        seed: 0x4556_4500,
        max_relief_m: 11_000.0,
        dark_rock: false,
        zones: &["Explodium Sea", "Coast", "Lava Plains", "Highlands", "Folded Mountains", "Shield Volcano", "Domes", "Crater", "Great Rift", "Sand Sea"],
        palette: [
            // Dust on the plains, dark lava, sand, the highlands' weathered
            // ground, rock, frost, the strand, the youngest lava.
            [0.066, 0.036, 0.092],
            [0.041, 0.024, 0.056],
            [0.086, 0.048, 0.100],
            [0.079, 0.045, 0.090],
            [0.064, 0.042, 0.075],
            [0.500, 0.395, 0.580],
            [0.138, 0.084, 0.162],
            [0.024, 0.016, 0.036],
        ],
        surface: eve_surface,
        surfaces: |planet, grid| surfaces(planet, grid, eve_land, eve_ground),
        source: concat!(include_str!("eve.rs"), include_str!("../strokes.rs")).as_bytes(),
    }
}

/// Its seas, as stock's lie: half their width in km.
static EVE_SEAS: LazyLock<Strokes> = LazyLock::new(|| {
    Strokes::new(&[
        // The great ocean in the west, its arms and its tail to the south.
        &[(-10.0, -120.0, 130.0), (-32.0, -124.0, 250.0), (-40.0, -92.0, 260.0), (-42.0, -68.0, 180.0), (-48.0, -46.0, 80.0)],
        &[(-35.0, -128.0, 190.0), (-46.0, -148.0, 100.0)],
        &[(-48.0, -118.0, 130.0), (-68.0, -117.0, 20.0)],
        &[(-12.0, -89.0, 90.0), (-32.0, -88.0, 190.0)],
        &[(-64.0, -80.0, 45.0), (-62.0, -58.0, 45.0)],
        // Beyond the date line.
        &[(-29.0, 178.0, 95.0), (-26.0, -167.0, 60.0)],
        // Shoals and islands north of it.
        &[(11.0, -98.0, 135.0)],
        &[(11.0, -98.0, 60.0), (30.0, -112.0, 60.0), (44.0, -122.0, 110.0)],
        &[(44.0, -122.0, 120.0), (52.0, -92.0, 150.0), (47.0, -56.0, 140.0)],
        // Drowned hollows of the highlands, and the long lake north of them.
        &[(11.0, -41.0, 85.0), (8.0, -30.0, 75.0)],
        &[(41.0, -18.0, 85.0), (51.0, -15.0, 100.0)],
        // The eastern sea, open to a bay in the west.
        &[(11.0, 29.0, 45.0), (9.0, 42.0, 130.0), (6.0, 58.0, 200.0)],
        &[(6.0, 60.0, 200.0), (30.0, 62.0, 120.0), (43.0, 57.0, 60.0)],
        &[(0.0, 62.0, 180.0), (-17.0, 64.0, 55.0)],
    ])
});

/// Its old high ground.
static EVE_HIGHLANDS: LazyLock<Strokes> = LazyLock::new(|| {
    Strokes::new(&[
        // About the drowned hollows on the equator.
        &[(26.0, -52.0, 95.0), (10.0, -57.0, 85.0), (-9.0, -52.0, 130.0), (-17.0, -32.0, 175.0), (-19.0, -16.0, 135.0)],
        &[(-14.0, -14.0, 110.0), (6.0, -18.0, 75.0), (22.0, -20.0, 40.0)],
        &[(1.0, -80.0, 80.0), (-4.0, -66.0, 55.0)],
        // Under Olympus, and up to the equator.
        &[(-25.0, -157.0, 135.0), (-20.0, -146.0, 70.0)],
        &[(-4.0, -170.0, 130.0), (4.0, 168.0, 190.0), (18.0, 160.0, 120.0)],
        // Islands among the shoals.
        &[(27.0, -123.0, 60.0), (22.0, -110.0, 70.0)],
        &[(20.0, -152.0, 95.0)],
        // In the east: the peninsula, and single plateaus in the plains.
        &[(35.0, 44.0, 40.0), (37.0, 55.0, 65.0)],
        &[(36.0, 121.0, 105.0), (24.0, 112.0, 60.0)],
        &[(-42.0, 45.0, 140.0), (-36.0, 62.0, 90.0)],
        &[(-44.0, 140.0, 75.0)],
        &[(-57.0, -40.0, 60.0), (-58.0, -18.0, 55.0)],
        &[(66.0, 50.0, 120.0)],
        &[(-72.0, 120.0, 130.0)],
        &[(12.0, 88.0, 90.0)],
    ])
});

/// Shoals where drowned hills reach the air.
static EVE_ISLES: LazyLock<Strokes> = LazyLock::new(|| {
    Strokes::new(&[
        &[(-24.0, -106.0, 60.0), (-36.0, -92.0, 95.0), (-45.0, -83.0, 50.0)],
        &[(-47.0, -136.0, 70.0)],
        &[(13.0, -99.0, 70.0), (6.0, -92.0, 45.0)],
        &[(46.0, -104.0, 95.0), (52.0, -84.0, 60.0)],
        &[(48.0, -16.0, 45.0)],
        &[(20.0, 63.0, 55.0), (32.0, 61.0, 40.0)],
        &[(-12.0, 63.0, 45.0)],
    ])
});

/// Belts of folded mountains: on the plateaus' margins, where stock's highest
/// ground is, and lower ones across the plains.
static EVE_BELTS: LazyLock<Vec<Belt>> = LazyLock::new(|| {
    [
        ((-10.0, -44.0, 34.0), (-15.5, -30.5, 46.0), 2_900.0),
        ((-15.5, -30.5, 46.0), (-27.0, -17.0, 40.0), 2_500.0),
        ((27.5, -55.0, 26.0), (21.5, -43.5, 40.0), 2_800.0),
        ((13.0, -19.0, 24.0), (-3.0, -15.5, 38.0), 2_600.0),
        ((-1.0, -178.5, 34.0), (-4.5, -168.0, 42.0), 2_800.0),
        ((18.0, 156.0, 40.0), (6.0, 163.5, 44.0), 2_900.0),
        ((-2.0, 159.0, 28.0), (-3.5, 178.0, 36.0), 2_300.0),
        ((41.0, 115.0, 30.0), (32.0, 125.0, 40.0), 2_500.0),
        ((39.0, 47.0, 20.0), (35.0, 58.0, 34.0), 2_400.0),
        ((-45.0, 38.0, 36.0), (-37.0, 52.0, 42.0), 2_200.0),
        ((-57.0, -45.0, 22.0), (-58.0, -30.0, 32.0), 2_400.0),
        // Across the plains.
        ((60.0, 85.0, 26.0), (45.0, 82.0, 34.0), 900.0),
        ((45.0, 82.0, 34.0), (27.0, 88.0, 28.0), 1_100.0),
        ((-20.0, 22.0, 22.0), (-38.0, 14.0, 34.0), 1_000.0),
        ((-38.0, 14.0, 34.0), (-55.0, 16.0, 24.0), 850.0),
        ((-35.0, 150.0, 24.0), (-52.0, 162.0, 34.0), 950.0),
        ((36.0, 172.0, 24.0), (52.0, 158.0, 34.0), 1_000.0),
        ((-8.0, 88.0, 24.0), (-30.0, 84.0, 32.0), 900.0),
        ((62.0, -30.0, 24.0), (70.0, 10.0, 34.0), 1_000.0),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(from, to, height_m))| Belt::new(from, to, height_m, 0x4556_6000 + 16 * i as u64))
    .collect()
});

/// The great rift: a forked trough that opens into fingers to the south.
static EVE_RIFT: LazyLock<Strokes> = LazyLock::new(|| {
    Strokes::new(&[
        &[(5.0, 105.5, 3.0), (-4.0, 112.0, 19.0), (-12.5, 117.0, 34.0), (-20.0, 113.0, 30.0), (-28.0, 107.0, 28.0)],
        &[(-28.0, 107.0, 26.0), (-41.0, 102.0, 24.0), (-55.0, 102.5, 8.0)],
        &[(-24.0, 111.0, 18.0), (-38.0, 109.5, 21.0), (-53.0, 112.0, 6.0)],
        &[(-13.0, 118.0, 18.0), (-24.0, 117.5, 18.0), (-34.0, 116.5, 5.0)],
    ])
});

/// Its great volcanoes. Olympus is the highest ground there is.
static EVE_VOLCANOES: LazyLock<Vec<Volcano>> = LazyLock::new(|| {
    [
        (-25.0, -158.5, 150_000.0, 5_900.0, 11_500.0, 520.0, 1.15),
        (-31.0, -151.5, 70_000.0, 2_600.0, 5_000.0, 420.0, 1.05),
        (19.0, 137.0, 130_000.0, 3_100.0, 9_000.0, 600.0, 0.9),
        (57.0, -165.0, 110_000.0, 2_700.0, 7_500.0, 520.0, 0.9),
        (-56.0, 70.0, 120_000.0, 2_900.0, 8_000.0, 560.0, 0.95),
        (28.0, 21.0, 80_000.0, 2_100.0, 5_500.0, 450.0, 1.0),
        (-8.0, 24.0, 60_000.0, 1_500.0, 4_500.0, 380.0, 0.9),
        (-30.0, -101.0, 58_000.0, 3_700.0, 4_200.0, 700.0, 1.4),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius_m, height_m, caldera_m, caldera_depth_m, hollow))| Volcano { centre: direction(lat, lon), radius_m, height_m, caldera_m, caldera_depth_m, hollow, seed: 0x4556_7000 + i as u64 * 10 })
    .collect()
});

/// Craters fall in on themselves early here, and are shallow for their width.
const EVE_LAW: CraterLaw = CraterLaw { complex_m: 3_500.0, wear: 0.45 };
/// Those that stand where stock's do: place, radius in m.
static EVE_CRATERS: LazyLock<Vec<(V, f64, u64)>> = LazyLock::new(|| {
    [
        (34.0, -68.0, 42_000.0),
        (24.0, -43.0, 46_000.0),
        (27.0, -6.0, 45_000.0),
        (-31.5, -61.0, 38_000.0),
        (-37.5, -58.5, 34_000.0),
        (49.0, 99.0, 56_000.0),
        (36.0, 105.0, 42_000.0),
        (-14.5, 134.5, 17_000.0),
        (-9.5, 144.0, 20_000.0),
        (-19.0, 147.5, 23_000.0),
        (-18.0, 157.0, 21_000.0),
        (-28.0, 141.5, 19_000.0),
        (1.0, -141.0, 19_000.0),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(lat, lon, radius))| (direction(lat, lon), radius, 0x4556_8000 + i as u64 * 7))
    .collect()
});
/// The others: large ones only, since the air stops what would make small ones.
fn eve_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 60, law: EVE_LAW, largest_m: 30_000.0, smallest_m: 7_000.0, kept: (0.055, 0.055) }
}

/// The round lake: its middle, and how far it is to its shore, m.
static EVE_LAKE: LazyLock<V> = LazyLock::new(|| direction(6.0, 2.9));
const LAKE_M: f64 = 146_000.0;

fn eve_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = eve_land(planet, dir, detail);
    eve_ground(planet, dir, &land, detail)
}

land! {
    /// Eve before its gullies and all that is smaller.
    EveLand { inland, high, folded, bend, pooled, crater, fresh, floor, lava, rift, cracks, domes, erg, hard, rolling, dusty, mottled, flows, pale, lie_m, wide_v, wide_m, mid_v, mid_m, toe_v, toe_m }
}

fn eve_land(planet: &Planet, dir: V, _: &mut Detail) -> EveLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);

    // Land and sea: metres inland of the shore, about.
    let ragged = mask_field(s + 1, p, 210_000.0, 6, 0.58);
    // Outlines drawn by hand are bent, or they would look it.
    let bent = warp_field(s + 4, p, 290_000.0, 105_000.0, 2);
    let drawn = normalize(bent.at);
    let sea = bent.back(EVE_SEAS.inside(drawn, r, 60_000.0, 560_000.0));
    let inland = sea * -1.0 + ragged * 215_000.0;
    let lake = away_from(p, *EVE_LAKE, r) + ragged * 26_000.0;
    let ashore = inland.step(-30_000.0, 30_000.0);
    let mut h = if inland.v < 0.0 {
        inland.step(0.0, -9_000.0) * -60.0 + inland.step(-7_000.0, -60_000.0) * -750.0 + inland.step(-50_000.0, -220_000.0) * -750.0
    } else {
        inland.step(0.0, 9_000.0) * 110.0 + inland.step(5_000.0, 260_000.0) * 620.0
    };
    if inland.v < 0.0 {
        let isles = bent.back(EVE_ISLES.inside(drawn, r, 30_000.0, 160_000.0)) + ragged * 90_000.0;
        let isles = isles.step(-20_000.0, 45_000.0) * inland.step(0.0, -14_000.0);
        if isles.v > 0.0 {
            let top = ranges(s + 5, p, 33_000.0, 4) * 2_500.0 + mask_field(s + 6, p, 120_000.0, 4, 0.55) * 2_600.0 + -1_350.0;
            h = h.towards(top, (top - h).step(0.0, 90.0) * isles);
        }
    }
    // The plains sag and swell.
    let swell = mask_field(s + 2, p, 330_000.0, 3, 0.5);
    let basins = mask_field(s + 3, p, 64_000.0, 3, 0.5);
    let rolling = mask_field(s + 51, p, 90_000.0, 3, 0.5).step(-0.25, 0.3);
    let hills = mask_field(s + 7, p, 8_500.0, 3, 0.5);
    h = h + swell * inland.step(0.0, 120_000.0) * 750.0 + basins * (ashore * 330.0 + 110.0) + hills * (rolling * 330.0 + 70.0) * inland.step(-4_000.0, 14_000.0);

    // Old highlands: plateaus with steep sides, creased two ways, the lowest
    // of the creases filled with lava and level.
    let plateau = bent.back(EVE_HIGHLANDS.inside(drawn, r, 45_000.0, 270_000.0)) + ragged * 190_000.0 + basins * 16_000.0;
    let high = plateau.step(-6_000.0, 24_000.0);
    let (mut bend, mut folded, mut pooled) = (0.0, 0.0, 0.0);
    if high.v > 0.0 {
        let way = [0.42, -0.57, 0.705];
        let (a, bend_a) = folds(s + 10, warp(s + 12, p, 90_000.0, 16_000.0, 1), way, 0.80, 13_000.0);
        let (b, bend_b) = folds(s + 11, p, [0.67, 0.74, 0.06], 0.72, 5_600.0);
        let creased = a * 980.0 + b * (a * 0.7 + 0.3) * 640.0;
        // (How the creases bend their ground is not in the slope: gullies
        // follow the ground as it was.)
        let filled = creased.over(Field::flat(470.0) + basins * 420.0, 120.0);
        pooled = high.v * smoothstep(15.0, 90.0, filled.v - creased.v);
        h = h + high * (filled + 900.0) + plateau.step(10_000.0, 95_000.0) * 950.0;
        bend = high.v * (980.0 * bend_a + 640.0 * bend_b);
    }
    for belt in EVE_BELTS.iter() {
        if let Some((up, turns, share)) = belt.up(&bent, r, ragged) {
            h = h + up;
            bend += turns;
            folded = f64::max(folded, share);
        }
    }

    // The great rift: terraced walls between raised shoulders.
    let mut rift = 0.0;
    let trough = EVE_RIFT.inside(dir, r, 6_000.0, 150_000.0);
    const BITE_M: f64 = 17_000.0;
    if trough.v > -110_000.0 - BITE_M {
        let mut inside = trough + mask_field(s + 20, p, 52_000.0, 6, 0.58) * BITE_M;
        h = h + inside.step(-110_000.0, -8_000.0) * 900.0;
        if inside.v > 0.0 {
            // Blocks slid down into it lie as benches along its walls.
            let slid = mask_field(s + 21, p, 26_000.0, 2, 0.5) * 2_600.0;
            inside = inside + slid * inside.step(0.0, 6_000.0);
            // Its floor is not level: parts of it are dry.
            h = h + mask_field(s + 23, p, 38_000.0, 4, 0.6) * inside.step(4_000.0, 13_000.0) * 1_500.0;
            let drop = inside.step(0.0, 1_900.0) * 0.30 + inside.step(3_600.0, 6_200.0) * 0.27 + inside.step(8_200.0, 12_500.0) * 0.28 + inside.step(12_000.0, 26_000.0) * 0.15;
            h = h + drop * -3_300.0;
            rift = drop.v;
        }
    }

    // The round lake: a crater of the early days, terraced, its rim worn, an
    // island where its middle sprang back and islets on the ring round that.
    let x = lake * (1.0 / LAKE_M);
    if x.v < 1.6 {
        let bed = Field::flat(-1_300.0) + basins * 160.0;
        let rim = x.step(0.98, 1.075) * x.step(1.5, 1.09);
        h = h + rim * (ragged * 700.0 + 620.0);
        h = h.towards(bed, x.step(1.06, 1.0) * 0.45 + x.step(1.0, 0.80) * 0.55);
        let ring = (x + -0.50).abs().step(0.075, 0.0) * mask_field(s + 30, p, 46_000.0, 3, 0.5).step(-0.02, 0.35);
        let (crest, turns) = crate::math::bent_ranges(s + 31, p, 15_000.0, 3);
        let middle = x.step(0.155, 0.02);
        h = h + (ring * 1_750.0 + middle * 2_700.0) * (crest * 0.55 + 0.62);
        bend += (ring.v * 1_750.0 + middle.v * 2_700.0) * (0.55 * turns + 2e-9);
    }

    // Volcanoes. The great ones first.
    let mut lava = 0.0f64;
    for v in EVE_VOLCANOES.iter() {
        let (up, rock) = v.field(dir, r);
        h = h + up;
        lava = lava.max(rock);
    }
    // Blunt domes of stiff lava in clusters on the plains, flat on top, and
    // rings where hot rock rose and sank again.
    let plain = ashore.v * (1.0 - high.v) * (1.0 - smoothstep(0.0, 0.2, folded)) * (1.0 - smoothstep(0.0, 0.1, rift)) * smoothstep(1.12, 1.35, x.v) * (1.0 - smoothstep(0.0, 0.4, lava));
    let (mut domes, mut cracks) = (0.0f64, 0.0f64);
    if plain > 0.0 {
        let mut stands = Highest::default();
        // They come in swarms.
        let swarm = |centre: V| smoothstep(0.10, 0.28, mask(s + 42, centre, 0.40, 2));
        scattered(s + 40, dir, r, 44_000.0, |centre, k| {
            let radius_m = 5_000.0 + 9_500.0 * unit(k, 3);
            let x = away_from(p, centre, r) * ((1.0 + 0.05 * noise_field(k, scale(p, 1.0 / radius_m)).v) / radius_m);
            if x.v < 1.25 && unit(k, 2) < 0.85 * swarm(centre) {
                let tall = 260.0 + 420.0 * unit(k, 4);
                stands.add((x.step(1.0, 0.80) * 0.86 + x.step(0.85, 0.0) * 0.14) * tall);
                domes = domes.max(smoothstep(1.02, 0.97, x.v));
                // Cracked in rings and spokes as it cooled.
                cracks = cracks.max(smoothstep(0.94, 0.86, x.v));
            }
        });
        scattered(s + 41, dir, r, 330_000.0, |centre, k| {
            if unit(k, 2) > 0.5 {
                return;
            }
            let radius_m = 36_000.0 + 46_000.0 * unit(k, 3);
            let x = (away_from(p, centre, r) + ragged * 22_000.0) * (1.0 / radius_m);
            if x.v < 1.7 {
                // A ring of ridges, a moat before it, and a sunk middle.
                let ring = (x + -1.0).abs().step(0.17, 0.0);
                h = h + (ring * 620.0 + (x + -1.33).abs().step(0.2, 0.0) * -210.0 + x.step(0.9, 0.3) * -150.0) * plain;
            }
        });
        h = h + stands.get() * plain;
        domes *= plain;
        cracks *= plain;
    }

    // Craters: few, and none worn away.
    let (mut crater, mut fresh, mut floor) = (0.0f64, 0.0f64, 0.0f64);
    let mut hit = |centre: V, radius_m: f64, age: f64, hash: u64| {
        let d = dot(dir, centre);
        if d < 1.0 - 4.9 * (radius_m / r) * (radius_m / r) {
            return;
        }
        let (up, x) = EVE_LAW.at(p, centre, r, radius_m, age, hash);
        if x < 2.5 {
            // What stood there is gone, but for its lie.
            h = h + up;
            crater = crater.max(smoothstep(1.35, 1.1, x));
            floor = floor.max(smoothstep(0.80, 0.66, x));
            fresh = fresh.max((1.0 - 0.6 * age) * smoothstep(2.4, 1.0, x));
        }
    };
    for &(centre, radius_m, k) in EVE_CRATERS.iter() {
        hit(centre, radius_m, unit(k, 7), k);
    }
    eve_craters(planet).reaching(dir, r, |_| true, |_, _| 0.055, |c| hit(c.centre, c.radius_m, c.age(), c.hash));

    // Slowly changing numbers for what is laid on it.
    let hard = smoothstep(0.02, 0.20, mask(s + 50, p, 120_000.0, 3)) * (1.0 - floor);
    let bent_way = warp(s + 53, p, 170_000.0, 55_000.0, 1);
    let dusty = mask(s + 52, bent_way, 620_000.0, 4);
    let mottled = mask(s + 54, p, 24_000.0, 4);
    let erg = if plain > 0.0 { smoothstep(0.12, 0.22, mask(s + 55, bent_way, 380_000.0, 5)) * smoothstep(1_700.0, 900.0, h.v) * plain * smoothstep(3_000.0, 16_000.0, inland.v) * (1.0 - domes) } else { 0.0 };
    let flows = if ashore.v > 0.0 { mask(s + 57, bent_way, 640_000.0, 5) } else { 0.0 };
    let pale = if h.v > 2_500.0 { mask(s + 59, p, 34_000.0, 4) } else { 0.0 };
    let lie_m = if rift > 0.0 { 120.0 * mask(s + 22, p, 8_000.0, 3) } else { 0.0 };
    // Where the flows' fronts are: how high in its mask a place is, and how far
    // behind the front.
    let mut flow = [(0.0, 0.0); 3];
    if ashore.v > 0.0 {
        for (i, &(wide_m, _, octaves)) in FLOWS.iter().enumerate() {
            let f = mask_field(s + 80 + 3 * i as u64, p, wide_m, octaves, 0.55);
            flow[i] = (f.v, f.distance(0.25 / wide_m).v);
        }
    }
    let [(wide_v, wide_m), (mid_v, mid_m), (toe_v, toe_m)] = flow;
    EveLand { shape: h, inland: inland.v, high: high.v, folded, bend, pooled, crater, fresh, floor, lava, rift, cracks, domes, erg, hard, rolling: rolling.v, dusty, mottled, flows, pale, lie_m, wide_v, wide_m, mid_v, mid_m, toe_v, toe_m }
}

/// How many sizes of lava flow lie over each other on the plains: how far
/// across, m, how high their fronts stand, and how ragged they are.
const FLOWS: [(f64, f64, u32); 3] = [(15_000.0, 46.0, 4), (5_200.0, 22.0, 4), (1_100.0, 6.5, 3)];

/// The crust of a lava plain near by, m high, and how much of it is bare rock.
/// Sheets that stayed smooth lie between ground that broke while it set:
/// ridges pushed up and split along their crests, slabs that settled apart
/// with cracks between, and blocks carried on the flow. `lava` is how much of
/// the place is a plain.
fn crust(s: u64, dir: V, r: f64, p: V, lava: f64, detail: &mut Detail) -> (f64, f64) {
    const RIDGE_M: f64 = 4.5;
    const SLAB_M: f64 = 1.5;
    const BLOCK_M: f64 = 6.0;
    let w = detail.shown(12.0);
    detail.omitted_m += lava * (RIDGE_M + 2.0 * SLAB_M + BLOCK_M) * (1.0 - w);
    if w <= 0.0 {
        return (0.0, 0.0);
    }
    let broken = |p: V| noise(s, scale(p, 1.0 / 460.0));
    let there = broken(p);
    let rough = smoothstep(-0.02, 0.28, there);
    // About how far the nearest line is on which a noise is zero, m, and on
    // which side.
    let line = |k: u64, wide_m: f64| {
        let n = noise_field(s + k, scale(p, 1.0 / wide_m));
        n.map(n.v, 1.0 / wide_m).distance(0.35 / wide_m).v
    };
    // A ridge runs along such a line for some way and dies out.
    let uneven = noise(s + 6, scale(p, 1.0 / 37.0));
    let ridge = (line(1, 170.0) + 13.0 * uneven).abs();
    let runs = smoothstep(-0.05, 0.22, noise(s + 2, scale(p, 1.0 / 390.0)));
    let up = smoothstep(15.0, 2.5, ridge) * smoothstep(-0.55, 0.35, uneven);
    let mut h = RIDGE_M * runs * up * (1.0 - 0.45 * smoothstep(4.0, 0.0, ridge));
    let mut bare = 0.8 * runs * up;
    if rough > 0.0 {
        for (k, wide_m) in [(3, 58.0), (4, 31.0)] {
            let d = line(k, wide_m);
            h += rough * SLAB_M * (smoothstep(-2.0, 2.0, d) - 0.5 - 0.5 * smoothstep(3.0, 0.0, d.abs()));
            bare = bare.max(0.7 * rough * smoothstep(5.0, 1.0, d.abs()));
        }
    }
    let mut block = 0.0f64;
    // (One reaches some way out of the ground it belongs to.)
    if there > -0.12 {
        scattered(s + 5, dir, r, 27.0, |centre, k| {
            if unit(k, 2) > 0.40 || unit(k, 2) > 0.40 * smoothstep(-0.02, 0.28, broken(scale(centre, r))) {
                return;
            }
            // Boxes with worn corners, sunk a little and leaning.
            let wide_m = 3.6 + 5.4 * unit(k, 3) * unit(k, 4);
            let off = sub(p, scale(centre, r));
            let east = normalize(cross(centre, [0.36, 0.48, 0.8]));
            let north = cross(centre, east);
            let (sin, cos) = libm::sincos(std::f64::consts::TAU * unit(k, 5));
            let (x, y) = (dot(off, east), dot(off, north));
            let (x, y) = ((x * cos + y * sin) / wide_m, (y * cos - x * sin) / (wide_m * (0.6 + 0.4 * unit(k, 6))));
            let out = (x * x * x * x + y * y * y * y).sqrt().sqrt();
            block = block.max(smoothstep(1.12, 0.78, out) * (0.45 + 0.35 * unit(k, 7)) * wide_m * (1.0 + 0.25 * x));
        });
    }
    h += block.min(BLOCK_M);
    (w * lava * h, w * lava * bare.max(smoothstep(0.3, 1.2, block)))
}

fn eve_ground(planet: &Planet, dir: V, land: &EveLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let EveLand { shape, inland, high, folded, bend, pooled, crater, fresh, floor, lava, rift, cracks, domes, erg, hard, rolling, dusty, mottled, flows, pale, wide_v, wide_m, mid_v, mid_m, toe_v, toe_m, .. } = *land;
    let mut h = shape.v;
    let dry = smoothstep(-90.0, 5.0, shape.v);
    let lies = smoothstep(0.30, 0.10, length(shape.g));

    // Rain of its own kind has cut the slopes, the harder the higher.
    let wear = dry * (0.06 + 0.07 * folded.max(rift.min(1.0)).max(0.75 * high).max(0.5 * lava)) * (1.0 - 0.7 * erg);
    let (cut, slope) = detail.erode(s + 70, p, dir, shape.g, bend, 3_400.0, 5, wear);
    h += cut;
    let steep = length(slope);
    let finest = detail.steepest(steep, 3_400.0, 5, wear);
    h += broken_where_steep(s + 71, p, 12.0 + 9.0 * folded, steep, finest, detail);
    // Beds of old flows laid bare in the rift.
    let beds = dry * smoothstep(0.02, 0.10, rift) * smoothstep(0.12, 0.4, length(shape.g));
    let mut ledge = 1.0;
    if beds > 0.0 {
        if detail.shown(110.0) < 1.0 {
            detail.omitted_m += beds * 0.8 * 210.0 / std::f64::consts::TAU * 0.77;
        }
        (h, ledge) = detail.beds(h, land.lie_m, 210.0, 0.8 * beds);
    }

    // Lava plains: flow over flow, each with a blunt front.
    let runny = dry * (1.0 - 0.75 * high) * (1.0 - folded) * (1.0 - erg) * lies * (1.0 - smoothstep(0.0, 0.3, rift)) * (1.0 - 0.8 * domes) * smoothstep(0.0, 6_000.0, inland);
    let (mut young, mut bare) = (0.0, 0.0);
    if runny > 0.0 {
        let flow = [(wide_v, wide_m), (mid_v, mid_m), (toe_v, toe_m)];
        for (i, (&(_, tall_m, _), (v, behind_m))) in FLOWS.iter().zip(flow).enumerate() {
            // A front half as deep again as it is high, and behind it the flow
            // sags a little.
            let deep_m = 1.5 * tall_m;
            let w = detail.shown(2.2 * deep_m);
            detail.omitted_m += runny * tall_m * (1.0 - w);
            // Toes of lava, where the front is low.
            let behind_m = if i == 2 && w > 0.0 { behind_m + 22.0 * noise(s + 89, scale(p, 1.0 / 64.0)) } else { behind_m };
            let on = lerp(smoothstep(-0.02, 0.02, v), smoothstep(-deep_m, 0.0, behind_m), w);
            h += runny * tall_m * (on * (1.0 - 0.25 * smoothstep(0.0, 13.0 * deep_m, behind_m)) - 0.4);
            // Which flows are young enough to be dark is the wide mask's to say.
            let dark = smoothstep(-0.10, 0.14, flows + 0.45 * v);
            young = lerp(young, 0.25 + 0.75 * dark, on * [0.85, 0.7, 0.25][i]);
        }
        let (up, rock) = crust(s + 110, dir, r, p, runny, detail);
        h += up;
        bare = rock;
    }
    // Cracks round and across a dome's flat top.
    if cracks > 0.0 {
        let crack = noise_field(s + 90, scale(p, 1.0 / 1_300.0));
        let crack = crack.map(crack.v, 1.0 / 1_300.0).distance(4e-4).v.abs();
        let w = detail.shown(120.0);
        detail.omitted_m += cracks * 16.0 * (1.0 - w);
        h -= w * cracks * 16.0 * smoothstep(60.0, 8.0, crack);
    }

    // Sand seas. The air is thick: its dunes are close together and low.
    let sand = erg * lies;
    if sand > 0.0 {
        h += sand * (dunes(s + 91, p, 360.0, 30.0, detail) + dunes(s + 92, p, 74.0, 3.6, detail));
    }
    let rolls = detail.fbm(s + 93, p, 1_500.0, 13.0, 10, 0.50);
    h += dry * (1.0 - 0.8 * sand) * lerp(0.6, 1.1, rolling) * rolls;

    // Where the coast is hard it is a wall; where it is soft the sea has made
    // a strand and a shelf of it.
    let near = smoothstep(9_000.0, 2_000.0, inland.abs());
    let hard = hard * (1.0 - crater);
    let soft = 1.0 - hard * near;
    if h.abs() - detail.omitted_m < 40.0 {
        detail.omitted_m *= 1.0 + soft + 2.0 * (1.0 - soft);
    }
    if h.abs() < 40.0 {
        h = lerp(h, h * (h.abs() + 5.0) / 45.0, soft);
    }

    // What it is made of.
    let frayed = Frayed::at(s + 100, p, 4_600.0, detail);
    let face = steep.max(steep * ledge * 0.9);
    // Dust lies thick here and thin there; lava flows are dark while young.
    let old = smoothstep(-0.30, 0.30, dusty + 0.35 * mottled);
    let dark = (1.0 - high) * lerp(0.95, 0.35, old) * lerp(smoothstep(-0.16, 0.22, flows), young, runny);
    let youngest = runny * smoothstep(0.17, 0.30, flows + 0.10 * mottled);
    // Highlands are weathered pale, dust in their creases.
    let weathered = high.max(0.8 * folded) * (1.0 - 0.8 * pooled * (1.0 - folded)) * lerp(0.97, 0.30, old * smoothstep(-0.2, 0.25, mottled));
    // Frost on the highest ground, not on faces, in ragged patches.
    let mut frost = 0.0;
    if h > 2_600.0 {
        // More of it on the side away from the wind and off the ribs, whatever
        // the height, or it would draw a ring round every mountain.
        let line = h + 1_500.0 * pale + 500.0 * mottled + 1_500.0 * dot(shape.g, DUNE_WIND).clamp(-0.5, 0.5) + 9.0 * (shape.v - h).clamp(-60.0, 60.0);
        let much = smoothstep(5_900.0, 9_300.0, line);
        frost = 0.88 * frayed.edge(much * smoothstep(0.75, 0.35, face), 0.8);
    }
    let rock = frayed.edge(smoothstep(0.38, 0.72, face).max(0.5 * smoothstep(0.03, 0.25, rift) * smoothstep(0.10, 0.30, length(shape.g))), 0.6);
    let shore = smoothstep(11.0, 4.0, h);
    let m = Cover::of(0)
        .lay(1, frayed.edge(0.92 * dark, 0.7))
        .lay(3, frayed.edge(weathered, 0.7))
        .lay(1, 0.85 * frayed.edge(pooled * lies * (1.0 - folded) * smoothstep(-0.25, 0.10, flows + 0.4 * mottled), 0.8))
        .lay(1, 0.6 * domes)
        .lay(1, 0.75 * lava * smoothstep(-0.2, 0.2, flows + 0.5 * mottled))
        .lay(7, 0.85 * frayed.edge(youngest, 0.9))
        .lay(3, 0.55 * fresh * (1.0 - floor))
        .lay(1, 0.8 * floor)
        .lay(2, 0.92 * sand)
        .lay(4, rock.max(0.85 * bare))
        .lay(5, frost)
        .lay(6, shore)
        .weights();
    let zone = if h < 0.0 {
        if rift > 0.05 { 8 } else { 0 }
    } else if rift > 0.05 {
        8
    } else if crater > 0.5 {
        7
    } else if lava > 0.3 {
        5
    } else if folded > 0.35 {
        4
    } else if h < 8.0 || inland < 2_500.0 {
        1
    } else if domes > 0.5 {
        6
    } else if high > 0.5 {
        3
    } else if sand > 0.5 {
        9
    } else {
        2
    };
    Surface { height_m: h, material: m, zone }
}
