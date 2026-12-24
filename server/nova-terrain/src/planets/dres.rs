//! Dres: a small world of clay and ice that was once wet inside, and that
//! hardly anybody goes to see.
//!
//! Soft ground does not hold a sharp shape: its craters have sunk to shallow
//! pans with level floors, and as the crust is split two ways they are not
//! round but six-sided. Pale country round the poles and across the prime
//! meridian stands over dark flats of dried mud, with low domes where the mud
//! pushed up. The reason to go is the canyon: a blow to the south pulled the
//! crust apart, in long troughs there and in one great cleft at the equator,
//! its beds of ice laid bare. Two more: a crater whose floor is white with the
//! salt of the last brine that came up, and one lone mountain of it.

use std::sync::LazyLock;

use crate::landform::{away_from, craters, scattered, CraterLaw, Craters};
use crate::math::{cross, direction, dot, length, lerp, mask, mask_field, noise, normalize, ranges, scale, smoothstep, sub, turn, unit, warp, Detail, Field, Highest, V};
use crate::planets::path::{far_rays, Path};
use crate::recipe::{broken_where_steep, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn dres() -> Planet {
    Planet {
        name: "Dres",
        radius_m: 138_000.0,
        max_level: 12,
        sea: None,
        air: None,
        seed: 0x4452_4553,
        max_relief_m: 12_000.0,
        dark_rock: false,
        zones: &["Midlands", "Lowlands", "Polar Uplands", "Great Canyon", "Southern Troughs", "Salt Crater", "Lone Mountain"],
        palette: [
            // Pale ground, dried mud, salt, middling ground, rock, beds of
            // ice, the palest uplands, what new craters threw out.
            [0.176, 0.174, 0.168],
            [0.040, 0.039, 0.040],
            [0.780, 0.775, 0.750],
            [0.080, 0.078, 0.077],
            [0.150, 0.146, 0.139],
            [0.290, 0.296, 0.300],
            [0.300, 0.297, 0.286],
            [0.232, 0.242, 0.252],
        ],
        surface: dres_surface,
        surfaces: |planet, grid| surfaces(planet, grid, dres_land, dres_ground),
        source: concat!(include_str!("dres.rs"), include_str!("path.rs")).as_bytes(),
    }
}

/// The great canyon: the cleft itself, and those that run into it.
static CANYON: LazyLock<[Path; 4]> = LazyLock::new(|| {
    [
        Path::new(&[(6.0, -8.0, 0.4), (2.5, -1.0, 1.8), (-2.6, 6.5, 3.2), (-2.2, 12.5, 4.2), (-5.4, 18.5, 5.0), (-5.6, 25.5, 4.0), (-10.4, 31.0, 3.0), (-10.8, 38.5, 1.6), (-14.0, 43.0, 0.4)]),
        Path::new(&[(-4.4, 17.0, 2.6), (0.4, 22.0, 1.7), (2.6, 28.0, 1.2), (7.0, 31.0, 0.3)]),
        Path::new(&[(-2.4, 8.5, 2.0), (-7.4, 10.5, 1.4), (-10.0, 7.0, 0.9), (-14.0, 8.0, 0.3)]),
        Path::new(&[(-8.6, 29.0, 1.8), (-12.0, 25.0, 0.8), (-12.4, 21.5, 0.3)]),
    ]
});
const CANYON_M: f64 = 3_900.0;
/// The southern troughs, side by side about where the blow fell, and a short
/// one in the far north: each with how deep it is.
static TROUGHS: LazyLock<[(Path, f64); 5]> = LazyLock::new(|| {
    [
        (Path::new(&[(-33.0, -121.0, 1.0), (-45.0, -119.0, 3.6), (-55.0, -109.0, 4.6), (-60.0, -88.0, 5.2), (-60.0, -58.0, 5.4), (-61.0, -30.0, 4.2), (-62.0, -8.0, 1.0)]), 2_100.0),
        (Path::new(&[(-47.0, -98.0, 0.8), (-52.0, -82.0, 2.4), (-53.0, -55.0, 2.8), (-53.5, -32.0, 0.8)]), 1_100.0),
        (Path::new(&[(-60.0, -128.0, 0.8), (-67.0, -100.0, 2.6), (-68.0, -62.0, 2.8), (-68.0, -20.0, 0.8)]), 1_200.0),
        (Path::new(&[(-43.0, -76.0, 0.6), (-46.0, -60.0, 1.7), (-46.5, -42.0, 0.6)]), 700.0),
        (Path::new(&[(78.0, -36.0, 0.6), (75.0, -25.0, 2.2), (70.5, -17.0, 0.6)]), 1_900.0),
    ]
});
/// The salt crater, in the west, and the lone mountain, in the east.
static SALT: LazyLock<V> = LazyLock::new(|| direction(0.9, -75.7));
const SALT_M: f64 = 13_500.0;
static MOUNTAIN: LazyLock<V> = LazyLock::new(|| direction(-19.0, 71.0));
const MOUNTAIN_M: f64 = 9_500.0;

/// High country across the equator, and the dark gulf in the north.
static BRIDGE: LazyLock<[(V, f64); 3]> = LazyLock::new(|| [(direction(12.0, 26.0), 48_000.0), (direction(-14.0, 14.0), 50_000.0), (direction(-34.0, -4.0), 44_000.0)]);
static GULF: LazyLock<V> = LazyLock::new(|| direction(68.0, -16.0));

/// For the small ones, which are bowls.
const DRES_LAW: CraterLaw = CraterLaw { complex_m: 9_000.0, wear: 0.92 };
/// Its pans, but for the salt crater.
pub fn dres_craters(planet: &Planet) -> [Craters; 2] {
    let all = Craters { seed: planet.seed + 10, law: DRES_LAW, largest_m: 36_000.0, smallest_m: 2_000.0, kept: (0.62, 0.62) };
    [all, Craters { seed: planet.seed + 60, largest_m: 15_000.0, smallest_m: 3_500.0, ..all }]
}

/// How far out `p` is in a six-sided crater, of its radius: level in the
/// middle, with corners a little rounded.
fn six_sided(p: V, centre: V, r: f64, radius_m: f64, h: u64) -> Field {
    let l = (centre[0] * centre[0] + centre[1] * centre[1]).sqrt().max(1e-6);
    let east = [-centre[1] / l, centre[0] / l, 0.0];
    let north = cross(centre, east);
    let d = scale(sub(p, scale(centre, r)), 1.0 / radius_m);
    let (x, y) = (dot(d, east), dot(d, north));
    // The crust is split the same ways all over, or nearly.
    let from = 0.03 + 0.035 * (unit(h, 21) - 0.5);
    let (mut sum, mut gx, mut gy) = (1e-12, 0.0, 0.0);
    for i in 0..6 {
        let (c, s) = turn(from + i as f64 / 6.0);
        let v = (x * c + y * s) * (0.90 + 0.17 * unit(h, 22 + i));
        if v > 0.0 {
            let v2 = v * v;
            let v7 = v2 * v2 * v2 * v;
            sum += v7 * v;
            gx += v7 * c;
            gy += v7 * s;
        }
    }
    let far: f64 = sum.sqrt().sqrt().sqrt();
    let k = far / sum / radius_m;
    Field { v: far, g: std::array::from_fn(|a| k * (gx * east[a] + gy * north[a])) }
}
/// A pan's height: a level floor, a wall, and a low rim that runs out to 1.7
/// radii. With no slope but between 0.6 and that.
fn pan(far: Field, depth_m: f64, rim_m: f64) -> Field {
    far.step(1.03, 0.66) * -(depth_m + rim_m) + far.step(1.70, 1.0) * rim_m
}

fn dres_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = dres_land(planet, dir, detail);
    dres_ground(planet, dir, &land, detail)
}

land! {
    /// Dres but for its domes, its cracks and its small craters.
    DresLand { high, polar, mud, canyon, lie_m, trough, floors, fresh, salt, lone, broad, patchy, tone }
}

fn dres_land(planet: &Planet, dir: V, detail: &mut Detail) -> DresLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let ragged = mask_field(s + 40, p, 40_000.0, 5, 0.52);
    let swell = mask_field(s + 1, p, 64_000.0, 4, 0.55);

    // Where the ground is high: the poles, a bridge between them, and here and
    // there.
    let z = Field { v: dir[2] * dir[2], g: [0.0, 0.0, 2.0 * dir[2] / r] };
    let polar = (z + ragged * 0.62 + swell * 0.20).step(0.42, 0.74);
    let mut bridge = Highest::default();
    for &(centre, wide) in BRIDGE.iter() {
        bridge.add((away_from(p, centre, r) + ragged * 24_000.0).step(1.15 * wide, 0.55 * wide));
    }
    let bridge = bridge.get();
    let gulf = (away_from(p, *GULF, r) + ragged * 16_000.0).step(38_000.0, 20_000.0);
    let high = polar.over(bridge, 0.3).towards(Field::flat(0.0), gulf);
    let mut shape = high * 2_700.0 + swell * 2_300.0 + 560.0;
    // Worn ridges where it is high, none on the flats.
    let rough = (high + swell * 0.8).step(0.05, 0.75);
    shape = shape + ranges(s + 2, p, 13_000.0, 4) * rough * 1_150.0;

    let (mut fresh, mut floors) = (0.0f64, 0.0f64);
    for all in dres_craters(planet) {
        let look = *detail;
        let mut omitted = 0.0;
        let mut pans = Field::flat(0.0);
        let shown = |d: f64| {
            let w = look.shown(d);
            omitted += (1.0 - w) * 0.10 * d;
            w > 0.0
        };
        all.reaching(dir, r, shown, |_, _| 0.62, |c| {
            let w = look.shown(c.class_m);
            // Ragged by as much at the brink only.
            let far = six_sided(p, c.centre, r, c.radius_m, c.hash);
            if far.v >= 1.7 {
                return;
            }
            // The wider, the more it has sunk; and the older.
            let age = c.age();
            let wide_m = 2.0 * c.radius_m;
            let deep = 0.115 * wide_m / (1.0 + wide_m / 14_000.0) * (1.0 - 0.72 * age);
            pans = pans + pan(far, deep, 0.22 * deep) * w;
            floors = floors.max(smoothstep(0.85, 0.66, far.v) * w * (1.0 - 0.6 * age));
            if age < 0.09 {
                fresh = fresh.max((1.0 - age / 0.09) * smoothstep(1.6, 0.9, far.v) * w);
            }
        });
        detail.omitted_m += omitted;
        shape = shape + pans;
    }
    let mut h = shape.v + detail.fbm(s + 15, p, 8_000.0, 85.0, 4, 0.5);

    // Mud that filled the lowest ground, and dried.
    let mut mud = 0.0;
    let level = 260.0 + 60.0 * swell.v;
    if h < level + 900.0 {
        let uneven = smoothstep(level + 900.0, level + 250.0, h) * 420.0 * mask(s + 18, p, 10_000.0, 4);
        let flat = level + detail.fbm(s + 4, p, 16_000.0, 26.0, 4, 0.5);
        h += uneven;
        let k = (0.5 + (flat - h) / 300.0).clamp(0.0, 1.0);
        h = lerp(h, flat, k) + 150.0 * k * (1.0 - k);
        shape = shape * (1.0 - k);
        mud = smoothstep(0.30, 0.80, k);
    }

    // Troughs with scalloped sides.
    let mut trough = 0.0f64;
    for (path, deep_m) in TROUGHS.iter() {
        let Some(inside) = path.inside(p, r, 3_000.0, 5_000.0) else { continue };
        let inside = inside + mask_field(s + 61, p, 9_500.0, 4, 0.5) * 3_600.0;
        let drop = inside.step(-900.0, 2_700.0);
        shape = shape + drop * -*deep_m;
        h -= deep_m * drop.v;
        trough = trough.max(drop.v);
    }

    // The great canyon.
    let mut inside: Option<Field> = None;
    const FAR_M: f64 = 15_000.0;
    for path in CANYON.iter() {
        if let Some(i) = path.inside(p, r, 2_500.0, FAR_M) {
            // Held down where it is far outside, so that it can come and go.
            inside = Some(inside.map_or(i, |o| o.over(i, 1_500.0)));
        }
    }
    let (mut canyon, mut lie_m) = (0.0, 0.0);
    if let Some(inside) = inside {
        let inside = inside + mask_field(s + 60, p, 17_000.0, 6, 0.60) * 5_600.0;
        // A wall above, a long slope of what fell from it below, and slides in
        // places.
        let slid = mask_field(s + 62, p, 12_000.0, 3, 0.5).step(0.0, 0.3);
        let sheer = inside.step(-300.0, 950.0) * 0.62 + inside.step(700.0, 3_000.0) * 0.38;
        let slope = inside.step(-1_100.0, 3_400.0);
        let drop = sheer.towards(slope, slid);
        shape = shape + drop * -CANYON_M;
        h -= CANYON_M * drop.v;
        canyon = drop.v;
        lie_m = 240.0 * mask(s + 63, p, 26_000.0, 2);
    }

    // The salt crater, deeper than the rest because it is young, with a pit in
    // its middle that the salt has domed up.
    let mut salt = 0.0;
    let far = six_sided(p, *SALT, r, SALT_M, 77) + mask_field(s + 64, p, 7_000.0, 4, 0.5) * 0.10;
    if far.v < 1.9 && dot(dir, *SALT) > 0.0 {
        let near = far.step(1.9, 1.2);
        // Whatever was there before it is gone.
        let bed = 1_450.0;
        h = lerp(h, bed, near.v);
        shape = shape * (Field::flat(1.0) - near);
        // Its wall came down in two steps.
        let wall = far.step(1.03, 0.86) * 0.6 + far.step(0.84, 0.68) * 0.4;
        let up = wall * -2_050.0 + far.step(1.8, 1.0) * 480.0;
        let middle = away_from(p, *SALT, r);
        let pit = middle.step(3_300.0, 1_900.0) * -330.0 + (middle * middle).step(1_500.0 * 1_500.0, 0.0) * 260.0;
        shape = shape + up + pit;
        h += up.v + pit.v;
        fresh = fresh.max(0.75 * smoothstep(1.9, 0.95, far.v) * smoothstep(0.62, 0.9, far.v));
        mud = mud * (1.0 - near.v);
        salt = smoothstep(1.0, 0.7, far.v);
    }

    // The lone mountain: brine and clay squeezed up through a vent, stiff as
    // it came. Steep all round, with a broad top.
    let mut lone = 0.0;
    let away = away_from(p, *MOUNTAIN, r);
    if away.v < 1.35 * MOUNTAIN_M {
        let out = away * (1.0 / MOUNTAIN_M) + mask_field(s + 65, p, 8_000.0, 3, 0.5) * 0.24;
        let up = out.step(1.0, 0.40) * 0.80 + (out * out).step(1.0, 0.0) * 0.20;
        shape = shape + up * 4_100.0 + out.step(1.12, 0.98) * out.step(0.88, 0.98) * -180.0;
        h += 4_100.0 * up.v - 180.0 * smoothstep(1.12, 0.98, out.v) * smoothstep(0.88, 0.98, out.v);
        lone = smoothstep(1.02, 0.90, out.v);
    }

    let broad = mask(s + 13, warp(s + 14, p, 44_000.0, 16_000.0, 1), 70_000.0, 4);
    let patchy = mask(s + 17, p, 17_000.0, 5);
    let tone = mask(s + 19, warp(s + 14, p, 44_000.0, 16_000.0, 1), 30_000.0, 5);
    DresLand { shape: Field { v: h, g: shape.g }, high: high.v, polar: polar.v, mud, canyon, lie_m, trough, floors, fresh, salt, lone, broad, patchy, tone }
}

/// The ways across the two sets of clefts, about as long as 1.
const SPLITS: [V; 2] = [[0.36, 0.21, 0.909], [0.61, -0.74, 0.285]];

/// Patches of salt on the crater's floor: how far each is from its middle
/// (east and north), and how wide, m.
const PATCHES: [(f64, f64, f64); 7] = [(0.0, 0.0, 3_300.0), (5_400.0, 1_900.0, 1_500.0), (6_700.0, 300.0, 1_000.0), (4_300.0, 3_900.0, 900.0), (-3_900.0, -4_600.0, 1_000.0), (7_300.0, 2_900.0, 700.0), (-5_600.0, 2_800.0, 600.0)];

fn dres_ground(planet: &Planet, dir: V, land: &DresLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let DresLand { shape, high, polar, mud, canyon, lie_m, trough, floors, fresh, salt, lone, broad, patchy, tone } = *land;
    let mut h = shape.v;
    let steep = length(shape.g);

    let wear = (0.07 + 0.05 * canyon + 0.05 * lone) * smoothstep(0.12, 0.45, steep);
    let (cut, slope) = detail.erode(s + 41, p, dir, shape.g, 0.0, 900.0, 4, wear);
    h += cut + broken_where_steep(s + 42, p, 6.0, length(slope), detail.steepest(length(slope), 900.0, 4, wear), detail);
    // Beds of ice and clay in the canyon's walls.
    let beds = smoothstep(0.02, 0.10, canyon) * smoothstep(0.25, 0.55, steep);
    if beds > 0.0 {
        if detail.shown(110.0) < 1.0 {
            detail.omitted_m += beds * 0.8 * 240.0 / std::f64::consts::TAU * 0.77;
        }
        (h, _) = detail.beds(h, lie_m, 240.0, 0.8 * beds * smoothstep(-50.0, 30.0, cut));
    }

    let level = mud.max(0.8 * floors * smoothstep(0.2, 0.08, steep)) * (1.0 - canyon) * (1.0 - lone);
    // Domes the mud pushed up, some split on top, with a crust of salt.
    let mut white = 0.0f64;
    if mud > 0.0 {
        let look = *detail;
        let w = look.shown(700.0);
        detail.omitted_m += 190.0 * mud * (1.0 - w);
        if w > 0.0 {
            scattered(s + 35, dir, r, 4_800.0, |centre, k| {
                if unit(k, 3) < 0.55 {
                    let wide = 450.0 + 1_100.0 * unit(k, 4) * unit(k, 4);
                    let x = length(sub(centre, dir)) * r / wide * (1.0 + 0.14 * noise(k, scale(p, 1.6 / wide)));
                    if x < 1.0 {
                        let dome = 1.0 - x * x;
                        let split = if unit(k, 5) < 0.5 { 0.42 * smoothstep(0.34, 0.12, x) } else { 0.0 };
                        h += mud * w * 0.13 * wide * (dome * (1.6 - 0.6 * dome) - split);
                        if unit(k, 5) < 0.28 {
                            white = white.max(mud * smoothstep(0.42, 0.16, x + 0.25 * patchy));
                        }
                    }
                }
            });
        }
    }

    // The crust is split two ways: straight clefts, in rows, half filled.
    let whole = (1.0 - mud) * (1.0 - canyon) * (1.0 - salt) * (1.0 - lone) * smoothstep(0.45, 0.25, steep);
    let split = whole * smoothstep(-0.30, -0.08, broad + 0.5 * patchy);
    if split > 0.0 {
        let w = detail.shown(600.0);
        detail.omitted_m += 120.0 * split * (1.0 - w);
        if w > 0.0 {
            let bent = 1_300.0 * mask(s + 50, p, 26_000.0, 2);
            let mut deep = 0.0f64;
            for (k, across, apart) in [(51, SPLITS[0], 5_200.0), (52, SPLITS[1], 6_900.0)] {
                let at = (dot(p, across) + bent) / apart;
                let row = libm::floor(at);
                let off = (at - row - 0.5 - 0.22 * noise(s + k, [row * 0.61, 0.3, 0.7])).abs() * apart;
                let q = scale(sub(p, scale(across, dot(p, across))), 1.0 / 9_000.0);
                let there = smoothstep(-0.16, 0.08, noise(s + k + 2, [q[0] + row * 7.3, q[1], q[2]]));
                deep = deep.max(there * smoothstep(430.0, 140.0, off));
            }
            h -= 120.0 * split * w * deep;
        }
    }

    // The salt lies where brine came up through cracks.
    if salt > 0.0 {
        let centre = *SALT;
        let east = normalize([-centre[1], centre[0], 0.0]);
        let north = cross(centre, east);
        let off = sub(p, scale(centre, r));
        let (x, y) = (dot(off, east), dot(off, north));
        let edge = 1.25 * mask(s + 71, p, 1_900.0, 6);
        for (e, n, wide) in PATCHES {
            let d = ((x - e) * (x - e) + (y - n) * (y - n)).sqrt() / wide;
            white = white.max(smoothstep(1.0, 0.70, d + edge) * salt);
        }
        // Rings of cracks round the middle.
        let w = detail.shown(260.0);
        let out = (x * x + y * y).sqrt() + 900.0 * mask(s + 72, p, 5_000.0, 3);
        let ring = ((out / 1_350.0 - 0.5).fract() - 0.5).abs() * 1_350.0;
        let there = salt * smoothstep(3_300.0, 4_200.0, out) * smoothstep(0.05, 0.2, patchy + 0.25);
        detail.omitted_m += 26.0 * there * (1.0 - w);
        h -= 26.0 * w * there * smoothstep(110.0, 25.0, ring);
        // A crust, heaved up a little.
        h += white * (3.0 + detail.ridged(s + 73, p, 190.0, 4.0, 4, 0.5));
    }

    let (small, small_fresh) = craters(s + 11, dir, r, DRES_LAW, 1_100.0, 9.0, detail, |_, _| 0.30);
    let kept = (1.0 - 0.8 * white) * (1.0 - 0.7 * lone) * (1.0 - 0.6 * salt) * (1.0 - 0.45 * mud);
    h += small * kept;
    h += detail.fbm(s + 12, p, 650.0, 8.0, 9, 0.5) * lerp(1.0, 0.45, level);

    let fray = Frayed::at(s + 90, p, 3_000.0, detail);
    // Dust on dust has no hard edge: that is for mud and lava.
    let soft = |share: f64, much: f64| lerp(share, fray.edge(share, much), 0.35);
    let thrown = soft(fresh.max(0.5 * small_fresh) * smoothstep(-0.45, 0.15, patchy), 0.5);
    // The pale country lies on the dark plain like a torn sheet: a sharp brink
    // here, thinning out there, and scraps of it farther out.
    // It comes farther down from the poles than the heights do.
    let sheet = high + 0.45 * smoothstep(0.24, 0.55, dir[2] * dir[2]) + 0.95 * tone + 0.60 * patchy + 0.30 * broad;
    let thin = lerp(0.05, 0.30, smoothstep(-0.12, 0.22, broad));
    // None on the floor of the salt crater, which is younger.
    let upland = fray.edge(smoothstep(0.33 - thin, 0.33 + thin, sheet), 0.6) * (1.0 - salt);
    let palest = soft(smoothstep(-0.10, 0.30, tone + 0.4 * broad + 0.25 * polar), 0.5);
    // The plain is no one shade either.
    let dusty = soft(smoothstep(0.02, 0.36, 0.7 * broad + 0.6 * tone + 0.3 * patchy), 0.5);
    let dark = fray.edge(mud * lerp(1.0, 0.45, smoothstep(-0.15, 0.25, tone + 0.5 * patchy)), 0.7);
    let rays = far_rays(s + 75, dir, r, *SALT, 105_000.0);
    let bared = smoothstep(0.30, 0.62, length(slope));
    // Ice shows in one bed and not in the next, and is dusty lower down.
    let icy = beds * smoothstep(0.1, 0.7, libm::sin((h - lie_m) / 240.0 * std::f64::consts::TAU + 0.8)) * smoothstep(0.95, 0.35, canyon);
    // Bright streaks down the mountain's sides.
    let streaks = if lone > 0.0 {
        let round = scale(sub(dir, *MOUNTAIN), r / (length(sub(dir, *MOUNTAIN)) * r).max(60.0));
        lone * bared * smoothstep(-0.08, 0.22, noise(s + 80, scale(round, 7.0)) + 0.6 * noise(s + 81, scale(round, 19.0)))
    } else {
        0.0
    };
    let m = Cover::of(3)
        .lay(0, 0.45 * dusty)
        .lay(0, 0.95 * upland)
        .lay(6, 0.85 * upland * palest)
        .lay(3, 0.45 * floors)
        .lay(1, 0.92 * dark)
        .lay(3, 0.55 * trough.max(canyon) * (1.0 - bared))
        .lay(7, (0.60 * thrown).max(0.45 * rays))
        .lay(3, 0.7 * lone)
        .lay(5, (0.75 * icy).max(0.8 * streaks))
        .lay(2, (0.95 * white).max(0.45 * streaks))
        .weights();
    let zone = if canyon > 0.35 {
        3
    } else if lone > 0.5 {
        6
    } else if salt > 0.5 {
        5
    } else if trough > 0.4 {
        4
    } else if mud > 0.5 {
        1
    } else if polar > 0.5 {
        2
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
