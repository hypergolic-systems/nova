//! Minmus: a ball of mint-green ice. Brine rose into its low ground and froze,
//! all of it to one level: the flats. Between them the old crust is melted into
//! domes (as on Triton), and where it is thick it stands in tables with sharp
//! brinks, rimed with frost and a little yellowed on top. Here and there a horn of
//! ice sticks out of a flat.

use std::sync::LazyLock;

use crate::landform::{away_from, cliff, craters, horn, CraterLaw, Craters, Peaks};
use crate::math::{direction, dot, hash, length, mask, mask_field, noise, scale, smoothstep, sub, Detail, Field, Highest, V};
use crate::recipe::{self, broken_where_steep, dunes, land, surfaces, Cover, Frayed};
use crate::sample::{Planet, Surface};

pub fn minmus() -> Planet {
    Planet {
        name: "Minmus",
        radius_m: 60_000.0,
        max_level: 11,
        sea: None,
        air: None,
        seed: 0x4d49_4e4d,
        max_relief_m: 9_000.0,
        dark_rock: false,
        zones: &["Domes", "Tables", "Flats", "Great Flats", "Greater Flats", "Lesser Flats", "Polar Frost", "Ice Horns", "White Crater"],
        palette: [
            // Mint ice, a flat's ice, new ice, old ice of a flat, bare cliffs,
            // frost, the stain on the high tables, the seams of the flats.
            [0.235, 0.345, 0.265],
            [0.098, 0.200, 0.158],
            [0.520, 0.620, 0.560],
            [0.165, 0.290, 0.226],
            [0.195, 0.285, 0.225],
            [0.375, 0.475, 0.405],
            [0.270, 0.350, 0.262],
            [0.290, 0.410, 0.345],
        ],
        surface: minmus_surface,
        surfaces: |planet, grid| surfaces(planet, grid, minmus_land, minmus_ground),
        source: include_bytes!("minmus.rs"),
    }
}

/// Round places that together make the flats' beds: latitude, longitude,
/// radius in km, and the zone.
static BEDS: LazyLock<Vec<(V, f64, u16)>> = LazyLock::new(|| {
    [
        // The Greater Flats.
        (-9.0, -9.0, 13.0, 4),
        (-3.0, 3.0, 9.5, 4),
        (5.0, 14.0, 6.5, 4),
        (12.0, 23.0, 4.0, 4),
        (-15.0, 8.0, 8.0, 4),
        (-23.0, 15.0, 7.5, 4),
        (-29.0, 23.0, 6.5, 4),
        (-20.0, -17.0, 5.0, 4),
        (-16.0, -31.0, 4.0, 4),
        (-26.0, -34.0, 4.5, 4),
        // The Great Flats.
        (-12.0, -95.0, 9.5, 3),
        (-14.0, -82.0, 7.0, 3),
        (-2.0, -101.0, 6.0, 3),
        (9.0, -103.0, 8.0, 3),
        (19.0, -96.0, 6.5, 3),
        (28.0, -92.0, 4.5, 3),
        // The Lesser Flats, over the edge of the map.
        (12.0, -174.0, 9.0, 5),
        (22.0, 178.0, 9.0, 5),
        (34.0, 172.0, 8.0, 5),
        (8.0, -164.0, 5.0, 5),
        (28.0, 148.0, 9.0, 5),
        (36.0, 158.0, 5.5, 5),
        // And small ones.
        (13.0, -45.0, 8.0, 2),
        (3.0, -41.0, 3.5, 2),
        (-23.6, 172.0, 4.8, 2),
        (13.2, 127.0, 4.5, 2),
        (-32.9, 42.0, 3.4, 2),
        (-52.0, -8.0, 4.0, 2),
        (52.0, 62.0, 4.2, 2),
    ]
    .iter()
    .map(|&(lat, lon, km, zone)| (direction(lat, lon), km * 1_000.0, zone))
    .collect()
});
/// Where the crust is thick: latitude, longitude, how far it reaches in km,
/// and how much of the greatest.
static THICK: LazyLock<Vec<(V, f64, f64)>> = LazyLock::new(|| {
    [
        (-63.0, 74.0, 33.0, 1.0),
        (16.0, 60.0, 24.0, 0.95),
        (-3.0, 47.0, 14.0, 0.8),
        (2.0, 81.0, 17.0, 0.85),
        (64.0, -108.0, 31.0, 0.9),
        (56.0, -38.0, 24.0, 0.85),
        (-49.0, -114.0, 27.0, 0.9),
        (-51.0, 122.0, 21.0, 0.85),
        (-63.0, 156.0, 25.0, 0.9),
        (4.0, -66.0, 10.0, 0.9),
        (14.0, 104.0, 14.0, 0.7),
        (4.0, 157.0, 14.0, 0.75),
        (-46.0, 8.0, 14.0, 0.65),
        (31.0, -150.0, 17.0, 0.7),
        (-20.0, -117.0, 9.0, 0.75),
    ]
    .iter()
    .map(|&(lat, lon, km, much)| (direction(lat, lon), km * 1_000.0, much))
    .collect()
});
/// Horns of ice that stand in the flats: direction, radius, height.
static HORNS: LazyLock<Vec<(V, f64, f64)>> = LazyLock::new(|| {
    [(-11.5, -4.5, 3_300.0, 1_900.0), (-24.5, 18.5, 2_300.0, 1_200.0), (-12.0, -90.5, 2_900.0, 1_600.0), (13.5, -101.0, 2_000.0, 1_000.0), (20.5, -178.0, 3_100.0, 1_800.0), (14.0, -46.5, 2_100.0, 1_150.0)]
        .iter()
        .map(|&(lat, lon, radius, tall)| (direction(lat, lon), radius, tall))
        .collect()
});
/// The young crater whose rays are seen from Kerbin's side.
static WHITE: LazyLock<V> = LazyLock::new(|| direction(-37.0, -62.0));
const WHITE_M: f64 = 2_600.0;
/// Where stock's monolith stands: on a spur of a table, kept level round it.
static MONOLITH: LazyLock<V> = LazyLock::new(|| direction(23.777, 60.047));
static MONOLITH_M: LazyLock<f64> = LazyLock::new(|| minmus_land(&minmus(), *MONOLITH, &mut Detail::new(1.0)).shape.v);
const LAW: CraterLaw = CraterLaw { complex_m: 14_000.0, wear: 0.85 };
pub fn minmus_craters(planet: &Planet) -> Craters {
    Craters { seed: planet.seed + 20, law: LAW, largest_m: 7_000.0, smallest_m: 900.0, kept: (0.16, 0.16) }
}

/// How far from the shore of the nearest bed, m, and never more than `FAR_M`:
/// below 0 over one.
fn from_beds(p: V, r: f64) -> Field {
    const FAR_M: f64 = 18_000.0;
    let mut near = Highest::default();
    for &(centre, radius_m, _) in BEDS.iter() {
        let off = sub(p, scale(centre, r));
        if dot(off, off) < (radius_m + FAR_M) * (radius_m + FAR_M) {
            near.add(away_from(p, centre, r) * -1.0 + radius_m + FAR_M);
        }
    }
    near.get() * -1.0 + FAR_M
}

fn minmus_surface(planet: &Planet, dir: V, detail: &mut Detail) -> Surface {
    let land = minmus_land(planet, dir, detail);
    minmus_ground(planet, dir, &land, detail)
}

land! {
    /// Minmus as if no flat had filled. `bend` is how fast its slope turns.
    MinmusLand { bend, table, horned, thick, fresh, rayed, stain, ribs, lead }
}

fn minmus_land(planet: &Planet, dir: V, detail: &mut Detail) -> MinmusLand {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let inland = from_beds(p, r) + mask_field(s + 1, p, 17_000.0, 6, 0.62) * 11_000.0;
    let dry = inland.step(-500.0, 4_500.0);

    let mut thick = Highest::default();
    for &(centre, reach_m, much) in THICK.iter() {
        if dot(dir, centre) > 0.0 {
            thick.add(away_from(p, centre, r).step(reach_m, 0.15 * reach_m) * much);
        }
    }
    let thick = thick.get();
    // The beds, their banks, and the crust behind them.
    let mut shape = inland.step(-5_000.0, 13_000.0) * 1_500.0 + inland.step(-700.0, 1_100.0) * 420.0 + -650.0;
    // Great swells of it, that stand clear on the horizon.
    let swell = mask_field(s + 2, p, 30_000.0, 3, 0.42);
    shape = shape + thick * dry * 2_300.0 + swell.step(-0.30, 0.42) * dry * 2_600.0;

    // Tables, in two steps, with bays and outliers.
    let edge = mask_field(s + 3, p, 18_000.0, 5, 0.47) * 1.2 + thick * 0.55 + -0.33;
    let edge = edge + away_from(p, *MONOLITH, r).step(4_500.0, 700.0) * 0.32;
    // Here a brink, there no more than a slope.
    let broken = smoothstep(-0.25, 0.30, mask(s + 8, p, 11_000.0, 2));
    let low = cliff(edge.distance(1.0e-5), 500.0 + 1_900.0 * broken, 2_600.0 + 2_600.0 * broken);
    let high = cliff((edge + -0.21).distance(1.0e-5), 420.0 + 1_600.0 * (1.0 - broken), 2_200.0 + 2_000.0 * (1.0 - broken));
    let table = low * dry;
    shape = shape + table * 700.0 + high * dry * 600.0;

    // Domes with creases between: what melted from below and sank back.
    // A crease is rounded, but turns fast.
    const CREASE: f64 = 0.08;
    let mut bend = 0.0;
    let mut domes = Field::flat(0.0);
    // Large ones everywhere, the smaller in some places only.
    let many = mask_field(s + 7, p, 16_000.0, 2, 0.5).step(-0.15, 0.35);
    for (k, wide, tall) in [(0, 14_000.0, 2_000.0), (1, 5_600.0, 1_000.0), (2, 1_700.0, 170.0)] {
        // From afar the smallest are only noise.
        let w = detail.shown(0.2 * wide);
        detail.omitted_m += 1.1 * tall * (1.0 - w);
        // What is left is as high on the whole.
        domes = domes + 0.25 * tall * (1.0 - w);
        if w <= 0.0 {
            continue;
        }
        let tall = tall * w;
        let n = mask_field(s + 4 + k, p, wide, 1, 0.5);
        let d = n.rounded(CREASE);
        bend += tall * dot(n.g, n.g) * CREASE * CREASE / (d.v * d.v * d.v);
        domes = domes + if k == 0 { d * tall } else { d * (many * 0.75 + 0.25) * tall };
    }
    let here = low * -0.82 + 1.0;
    let bend = bend * here.v * inland.step(-3_000.0, 1_200.0).v;
    let domes = domes * here;
    shape = shape + (domes + -480.0) * inland.step(-3_000.0, 1_200.0);

    let (some, _, _) = minmus_craters(planet).at(dir, r, detail, |_, _| 0.16);
    shape = shape + some;
    let (mut fresh, mut rayed) = (0.0, 0.0);
    if let Some(c) = recipe::rayed(s + 900, dir, r, *WHITE, WHITE_M, LAW) {
        if let Some(up) = c.up {
            shape = shape + up;
        }
        (fresh, rayed) = (c.bright, c.near);
    }

    // The horns stand on the beds.
    let (mut bend, mut horned, mut ribs) = (bend, 0.0, 0.0);
    for &(centre, radius_m, tall) in HORNS.iter() {
        if dot(dir, centre) < 0.9 || away_from(p, centre, r).v > radius_m {
            continue;
        }
        let mut peaks = Peaks::default();
        peaks.add(horn(p, centre, r, radius_m, tall, hash(s, radius_m as i64, tall as i64, 0)), 0.15 * mask(s + 9, p, 1_700.0, 2), detail);
        let (up, turns) = peaks.get();
        let (out, omitted) = peaks.ribs();
        shape = shape + up;
        ribs = out;
        detail.omitted_m += omitted;
        bend += turns;
        horned = smoothstep(0.02 * tall, 0.10 * tall, up.v);
    }
    let stain = mask(s + 30, p, 24_000.0, 5);
    // Long cracks that opened across a whole flat and froze again, pale: some
    // wide, some narrow, and not all the way.
    let mut lead = 0.0f64;
    if inland.v < 3_000.0 {
        for (k, wide_m, half_m) in [(0, 21_000.0, 130f64), (1, 12_000.0, 55.0)] {
            let line = mask_field(s + 31 + k, p, wide_m, 3, 0.35).distance(5e-6).v.abs();
            let open = smoothstep(-0.05, 0.25, mask(s + 34 + k, p, 13_000.0, 2));
            // From afar wider and fainter: a line, not dots.
            let half = half_m.max(1.3 * detail.spacing_m);
            lead = lead.max(open * smoothstep(half, 0.5 * half, line) * half_m / half);
        }
    }
    MinmusLand { shape, bend, table: table.v * (0.6 + 0.4 * high.v), horned, thick: thick.v, fresh, rayed, stain, ribs, lead }
}

/// How far from the nearest seam between the polygons a flat is cracked into,
/// m, and a number for the polygon.
fn polygons(seed: u64, p: V, wide_m: f64) -> (f64, f64) {
    let q = scale(p, 1.0 / wide_m);
    let base = q.map(|v| v.floor());
    let mut near = (f64::MAX, [0.0; 3], 0u64);
    let mut all = [([0.0; 3], 0u64); 27];
    for (k, one) in all.iter_mut().enumerate() {
        let c = [base[0] + (k % 3) as f64 - 1.0, base[1] + (k / 3 % 3) as f64 - 1.0, base[2] + (k / 9) as f64 - 1.0];
        let h = hash(seed, c[0] as i64, c[1] as i64, c[2] as i64);
        // Not too near each other, so that no polygon beyond these can matter.
        let at: V = std::array::from_fn(|i| c[i] + 0.5 + 0.75 * ((h >> (21 * i) & 0x1f_ffff) as f64 / 2_097_152.0 - 0.5));
        let off = sub(at, q);
        *one = (off, h);
        let d = dot(off, off);
        if d < near.0 {
            near = (d, off, h);
        }
    }
    let mut edge = f64::MAX;
    for (off, h) in all {
        if h != near.2 {
            let between = sub(off, near.1);
            edge = edge.min(0.5 * (dot(off, off) - near.0) / length(between).max(1e-9));
        }
    }
    (edge.min(0.6) * wide_m, (near.2 >> 40 & 0xff) as f64 / 255.0)
}

fn minmus_ground(planet: &Planet, dir: V, land: &MinmusLand, detail: &mut Detail) -> Surface {
    let (s, r) = (planet.seed, planet.radius_m);
    let p = scale(dir, r);
    let MinmusLand { shape, bend, table, horned, thick, fresh, rayed, stain, ribs, lead } = *land;
    let steep = length(shape.g);
    let mut h = shape.v + ribs;

    let level = smoothstep(260.0, 60.0, length(sub(p, scale(*MONOLITH, r))));
    // Chutes down the brinks, and broken ice in them.
    let wear = 0.13 * smoothstep(0.10, 0.45, steep);
    let (cut, slope) = detail.erode(s + 40, p, dir, shape.g, bend, 520.0, 4, wear);
    h += cut + broken_where_steep(s + 41, p, 6.0, length(slope), detail.steepest(length(slope), 520.0, 4, wear), detail);
    // Snow lies in hummocks, finer on the tables, where the wind of the Sun
    // has eaten it into hollows.
    h += detail.fbm(s + 12, p, 420.0, 6.5, 8, 0.5);
    let cups = 9.0 * table;
    h += detail.octaves(s + 13, p, 85.0, cups, 3, 0.5, |n| 1.6 * n.abs() - 0.4);
    let (small, new) = craters(s + 11, dir, r, LAW, 800.0, 12.0, detail, |_, _| 0.10);
    h += small;
    if level > 0.0 {
        h += (*MONOLITH_M - h) * level;
    }
    let lat = dir[2].abs();
    let frost = smoothstep(0.960, 0.975, lat + 0.070 * mask(s + 15, p, 16_000.0, 6));
    if frost > 0.0 {
        h += frost * smoothstep(0.35, 0.12, steep) * dunes(s + 16, p, 120.0, 5.0, detail);
    }

    // The flats: whatever lay lower is under ice, level to the foot of the
    // hills.
    const LIP_M: f64 = 9.0;
    let k = (0.5 + 0.5 * h / LIP_M).clamp(0.0, 1.0);
    let flat = 1.0 - k;
    h = h * k + LIP_M * k * (1.0 - k);
    // Its colour, a little up the shore.
    let rime = smoothstep(-160.0, -20.0, shape.v + 40.0 * stain);
    let (mut seam, mut old) = (0.0, 0.0);
    let floe = if flat > 0.0 { smoothstep(-0.08, 0.16, mask(s + 61, p, 5_200.0, 4)) } else { 0.0 };
    let shows = detail.shown(130.0);
    if flat > 0.0 && shows <= 0.0 {
        old = 0.35;
    } else if flat > 0.0 {
        let (off, which) = polygons(s + 50, [0, 1, 2].map(|i| p[i] + 60.0 * noise(s + 51 + i as u64, scale(p, 1.0 / 260.0))), 640.0);
        let half = 17f64.max(1.2 * detail.spacing_m);
        seam = smoothstep(1.5 * half, 0.4 * half, off) * (17.0 / half);
        old = 0.7 * which * shows + 0.35 * (1.0 - shows);
        // A hand deep.
        h -= 0.35 * flat * smoothstep(30.0, 5.0, off) * detail.shown(60.0);
    }
    detail.omitted_m += 0.35 * (1.0 - detail.shown(60.0));

    let frayed = Frayed::at(s + 60, p, 900.0, detail);
    let stained = frayed.edge(smoothstep(0.32, 0.72, 0.45 * table + 0.35 * thick + 1.3 * stain), 0.6) * smoothstep(0.45, 0.2, steep);
    let frosted = frayed.edge(smoothstep(-0.10, 0.35, 0.35 * table - stain - 0.05), 0.6);
    let white = frayed.edge((0.9 * fresh).max(0.85 * frost), 0.12).max(0.7 * new * k);
    let m = Cover::of(0)
        .lay(5, 0.80 * frosted)
        .lay(6, 0.80 * stained)
        .lay(5, 0.6 * horned)
        .lay(1, flat)
        .lay(3, flat * (0.6 * old + 0.55 * floe))
        .lay(7, flat * (0.7 * seam).max(0.65 * rime).max(0.75 * lead))
        .lay(2, white * (1.0 - 0.45 * flat))
        .weights();
    let zone = if rayed > 0.5 {
        8
    } else if horned > 0.5 {
        7
    } else if flat > 0.9 {
        // Whichever bed is nearest.
        BEDS.iter().min_by(|a, b| (length(sub(p, scale(a.0, r))) - a.1).total_cmp(&(length(sub(p, scale(b.0, r))) - b.1))).map_or(2, |b| b.2)
    } else if frost > 0.5 {
        6
    } else if table > 0.35 {
        1
    } else {
        0
    };
    Surface { height_m: h, material: m, zone }
}
