//! The planets.

use std::sync::LazyLock;

use crate::landform::{away_from, cliff, craters, horn, scattered, Crater, CraterLaw, Craters, Hill, Island, Peaks, Volcano};
use crate::math::{add, cross, direction, dot, length, lerp, mask, mask_field, noise, noise_field, bent_ranges, ranges, scale, smoothstep, sub, unit, warp, warp_field, Detail, Field, Highest, V};
use crate::relief::Grid;
use crate::sample::{Planet, Surface};

pub fn all() -> Vec<Planet> {
    vec![kerbin(), mun(), duna()]
}
pub fn by_name(name: &str) -> Option<Planet> {
    all().into_iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// The part of a recipe that is wide: a shape with its slope, and numbers that
/// change about as slowly. It is most of the work, and what a relief makes
/// only here and there and fills in between ([`surfaces`]).
macro_rules! land {
    ($(#[$doc:meta])* $name:ident { $($field:ident),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy)]
        struct $name { shape: Field, $($field: f64),* }
        impl Land for $name {
            fn between(of: [&Self; 4], w: [f64; 4], height_m: f64) -> Self {
                let mix = |f: &dyn Fn(&Self) -> f64| w[0] * f(of[0]) + w[1] * f(of[1]) + w[2] * f(of[2]) + w[3] * f(of[3]);
                $name { shape: Field { v: height_m, g: [0, 1, 2].map(|k| mix(&|l| l.shape.g[k])) }, $($field: mix(&|l| l.$field)),* }
            }
            fn height_m(&self) -> f64 {
                self.shape.v
            }
        }
    };
}
trait Land: Copy {
    /// Between four, by their weights, `height_m` high.
    fn between(of: [&Self; 4], w: [f64; 4], height_m: f64) -> Self;
    fn height_m(&self) -> f64;
}

/// The ground at every place of a grid, and what each leaves out, m: what a
/// planet's `surface` gives there but for the wide part, which is worked out
/// at every `every`th place and is a smooth curve between those.
fn surfaces<L: Land>(planet: &Planet, grid: &Grid, land: fn(&Planet, V, &mut Detail) -> L, ground: fn(&Planet, V, &L, &mut Detail) -> Surface) -> Vec<(Surface, f64)> {
    let every = grid.every.max(1);
    // One before the grid, and two after its last.
    let n = (grid.side - 1) / every + 4;
    let wide: Vec<(L, f64)> = (0..n * n)
        .map(|k| {
            let at = |i: usize| (i as f64 - 1.0) * every as f64;
            let mut detail = Detail::new(grid.spacing_m);
            let l = land(planet, grid.direction(at(k % n), at(k / n)), &mut detail);
            (l, detail.omitted_m)
        })
        .collect();
    // The curve through four points a step apart, from the second to the third.
    let curve = |t: f64| [((2.0 - t) * t - 1.0) * t, (3.0 * t - 5.0) * t * t + 2.0, ((4.0 - 3.0 * t) * t + 1.0) * t, (t - 1.0) * t * t].map(|w| 0.5 * w);
    let curves: Vec<[f64; 4]> = (0..every).map(|i| curve(i as f64 / every as f64)).collect();
    let mut out = Vec::with_capacity(grid.side * grid.side);
    for j in 0..grid.side {
        for i in 0..grid.side {
            let (x, y) = (i / every, j / every);
            let (u, v) = (i % every, j % every);
            let at = |a: usize, b: usize| &wide[(y + b) * n + x + a];
            let four = [at(1, 1), at(2, 1), at(1, 2), at(2, 2)];
            let (fx, fy) = (u as f64 / every as f64, v as f64 / every as f64);
            let w = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
            let height_m = (0..4).map(|b| curves[v][b] * (0..4).map(|a| curves[u][a] * at(a, b).0.height_m()).sum::<f64>()).sum();
            let l = L::between(four.map(|l| &l.0), w, height_m);
            let mut detail = Detail::new(grid.spacing_m);
            detail.omitted_m = (0..4).map(|k| w[k] * four[k].1).sum();
            let s = ground(planet, grid.direction(i as f64, j as f64), &l, &mut detail);
            out.push((s, detail.omitted_m));
        }
    }
    out
}

/// What the ground is made of, laid down from the bottom up. The shares
/// always come to 1.
struct Cover([f64; 8]);
impl Cover {
    fn of(material: usize) -> Cover {
        let mut m = [0.0; 8];
        m[material] = 1.0;
        Cover(m)
    }
    /// Lays `material` over `share` of what is there.
    fn lay(mut self, material: usize, share: f64) -> Cover {
        let share = share.clamp(0.0, 1.0);
        self.0 = self.0.map(|m| m * (1.0 - share));
        self.0[material] += share;
        self
    }
    fn weights(self) -> [f32; 8] {
        self.0.map(|m| m as f32)
    }
}

/// How the edges run between one ground and the next.
///
/// A share that goes slowly from none to all is a wash of one colour into
/// another. From afar that is what it comes to; seen near enough, there is one
/// or the other, in patches with ragged edges, more of them the greater the
/// share.
#[derive(Clone, Copy)]
struct Frayed {
    /// From about −1 to 1.
    by: f64,
    /// How much of it can be seen at this spacing, 0 to 1.
    shown: f64,
}
impl Frayed {
    fn at(seed: u64, p: V, wavelength_m: f64, detail: &Detail) -> Frayed {
        let (mut by, mut l, mut a) = (0.0, wavelength_m, 0.85);
        for i in 0..6 {
            let w = detail.shown(l);
            if w <= 0.0 {
                break;
            }
            by += a * w * noise(seed + 7919 * i, scale(p, 1.0 / l));
            l *= 0.42;
            a *= 0.80;
        }
        // Slowly, or the first patches to show it stand out from the rest.
        Frayed { by, shown: smoothstep(2.0, 8.0, wavelength_m / detail.spacing_m) }
    }
    /// `share` (0 to 1) with an edge, frayed as `much` of its width. None
    /// stays none and all stays all.
    fn edge(&self, share: f64, much: f64) -> f64 {
        if self.shown <= 0.0 || share <= 0.0 || share >= 1.0 {
            return share;
        }
        let ragged = share + much * 3.4 * share * (1.0 - share) * self.by;
        lerp(share, smoothstep(0.42, 0.58, ragged), self.shown)
    }
}

/// Broken rock on steep ground, up to `amplitude_m` in its widest blocks.
/// `finest` is how steep the finest ground may be here
/// ([`Detail::steepest`]).
fn broken_where_steep(seed: u64, p: V, amplitude_m: f64, steep: f64, finest: f64, detail: &mut Detail) -> f64 {
    let bare = |steep: f64| smoothstep(0.35, 0.8, steep);
    if finest > steep {
        detail.omitted_m += bare(finest) * amplitude_m / (1.0 - 0.56);
    }
    if bare(steep) > 0.0 { bare(steep) * detail.broken(seed, p, 78.0, amplitude_m, 5, 0.56) } else { 0.0 }
}

// ---- Kerbin ----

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
        sea: true,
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

// ---- The Mun ----

pub fn mun() -> Planet {
    Planet {
        name: "Mun",
        radius_m: 200_000.0,
        max_level: 13,
        sea: false,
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
        if dot(dir, centre) < 1.0 - 98.0 * (radius / r) * (radius / r) {
            continue;
        }
        let away = scale(sub(dir, centre), r);
        let d = length(away);
        if d > radius * 14.0 {
            continue;
        }
        if d < radius * 2.7 {
            let up = MUN_LAW.at(p, centre, r, radius, 0.0, seed * 7919).0;
            shape = shape + up;
            h += up.v;
        }
        // Rays: narrow, of all lengths, and patchy along them.
        let round = scale(away, 1.0 / d.max(1e-6));
        let ray = |k: u64, fine: f64, least: f64| smoothstep(least, least + 0.45, noise(seed + k, scale(round, fine)));
        let x = d / radius;
        let reach = 8.0 + 6.0 * noise(seed + 52, scale(round, 3.7));
        let patchy = 0.75 + 0.5 * mask(seed + 53, p, 1.3 * radius, 3);
        let spoke = (ray(50, 9.0, 0.10) + 0.7 * ray(51, 15.0, 0.12)).min(1.0) * patchy * smoothstep(reach, 0.25 * reach, x);
        let bright = smoothstep(3.2, 0.9, x).max(0.8 * spoke);
        fresh = fresh.max(bright);
        rayed = rayed.max(smoothstep(2.5, 2.0, x));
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

// ---- Duna ----

pub fn duna() -> Planet {
    Planet {
        name: "Duna",
        radius_m: 320_000.0,
        max_level: 13,
        sea: false,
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

/// Which way the wind that makes dunes blows, on every planet: as long as 1.
const DUNE_WIND: V = [0.83, 0.31, 0.46];
/// Dunes: crests across the wind, long and gentle upwind, at the angle sand
/// lies at down it. From 0 to `tall_m`.
fn dunes(seed: u64, p: V, length_m: f64, tall_m: f64, detail: &mut Detail) -> f64 {
    let w = detail.shown(length_m * 0.5);
    detail.omitted_m += tall_m * (1.0 - w);
    if w <= 0.0 {
        return 0.0;
    }
    // Crests bend, end, and start again beside where the last one ended.
    let bent = warp(seed, p, length_m * 5.0, length_m * 0.9, 2);
    let phase = dot(bent, DUNE_WIND) / length_m;
    let row = phase.floor();
    let t = phase - row;
    const BRINK: f64 = 0.80;
    let crest = if t < BRINK { let u = t / BRINK; u * u * (1.6 - 0.6 * u) } else { 1.0 - smoothstep(BRINK, 1.0, t) };
    // The crest line sinks and rises along its length, so rows break up into
    // crescents, their horns downwind.
    let along = noise(seed + 9, scale(p, 1.0 / (length_m * 2.6)));
    w * tall_m * crest.min(1.0) * (0.35 + 0.65 * smoothstep(-0.35, 0.3, along))
}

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
        let out = libm::sqrt(dir[0] * dir[0] + dir[1] * dir[1]);
        let turn = libm::atan2(dir[1], dir[0]) / std::f64::consts::TAU;
        let phase = turn * 2.0 + out * 15.0 + 1.3 * mask(s + 17, p, 60_000.0, 4);
        // The troughs die out at the pole, where the spiral has no place.
        let trough = smoothstep(0.30, 0.0, (phase - phase.floor() - 0.5).abs()) * smoothstep(0.02, 0.07, out);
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
