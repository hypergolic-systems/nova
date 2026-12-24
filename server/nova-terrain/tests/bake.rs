//! What holds of a planet's globe maps.

use nova_terrain::bake::ROCK_SHADE;
use nova_terrain::math::{direction, dot, lerp, normalize, smoothstep, V};
use nova_terrain::{recipe, GlobeMaps, PatchKey, Terrain, CELLS, DARK_ROCK, MATERIALS, ROCK};

mod common;

const WIDTH: usize = 1024;

fn planets() -> impl Iterator<Item = (Terrain, GlobeMaps)> {
    common::planets().into_iter().map(|p| {
        let t = Terrain::new(p, Vec::new());
        let g = t.bake(WIDTH, 8);
        (t, g)
    })
}
fn srgb(c: f64) -> f64 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}
/// The map's column and row over a place, worked out here from what the maps
/// say of themselves: west to east from 180 degrees west, south to north.
fn over(g: &GlobeMaps, d: V) -> (usize, usize) {
    let (w, h) = (g.width, g.width / 2);
    let x = (d[1].atan2(d[0]) / std::f64::consts::TAU + 0.5) * w as f64;
    let y = (d[2].clamp(-1.0, 1.0).asin() / std::f64::consts::PI + 0.5) * h as f64;
    ((x as usize).min(w - 1), (y as usize).min(h - 1))
}

/// The colour the ground's shader mixes from a patch's vertices (its weights
/// and palette, and rock where its normal leans), against the pixel over it.
#[test]
fn a_globe_pixel_is_the_colour_the_ground_has() {
    for (t, g) in planets() {
        let p = t.planet();
        let level = (0..p.max_level).find(|l| t.spacing(*l) <= g.pixel_m(p.radius_m)).unwrap();
        let n = 1u32 << level;
        let mut off = Vec::new();
        for face in 0..6 {
            for (x, y) in [(0, 0), (n / 2, n / 2), (n / 3, n - 1), (n - 1, n / 4), (n / 5, n / 3)] {
                let m = t.patch(PatchKey { face, level, x, y });
                for i in (0..m.positions.len()).step_by(7) {
                    let place = normalize(std::array::from_fn(|k| m.centre[k] + m.positions[i][k] as f64));
                    // The sea is drawn over the ground beneath it.
                    if p.sea.is_some() && t.sample(place, t.spacing(level)).height_m < 0.0 {
                        continue;
                    }
                    let upright = dot(m.normals[i].map(|c| c as f64), place);
                    // A second rock stays what it is.
                    let rock = smoothstep(0.86, 0.68, upright) * if p.dark_rock { 1.0 - m.material[i][DARK_ROCK] as f64 } else { 1.0 };
                    let shade = lerp(1.0, ROCK_SHADE[2], smoothstep(ROCK_SHADE[0], ROCK_SHADE[1], upright));
                    let (u, v) = over(&g, place);
                    // The nearest of the pixels round it: an edge between two
                    // materials may lie a pixel off.
                    let mut best = f64::MAX;
                    for (a, b) in (-1i64..=1).flat_map(|a| (-1i64..=1).map(move |b| (a, b))) {
                        let (u, v) = ((u as i64 + a).rem_euclid(g.width as i64) as usize, (v as i64 + b).clamp(0, g.width as i64 / 2 - 1) as usize);
                        let pixel = g.colour[v * g.width + u];
                        let worst = (0..3)
                            .map(|c| {
                                let mixed: f64 = (0..MATERIALS).map(|k| m.material[i][k] as f64 * p.palette[k][c] as f64 * if k == ROCK { shade } else { 1.0 }).sum();
                                (srgb(mixed * (1.0 - rock) + p.palette[ROCK][c] as f64 * shade * rock) - pixel[c] as f64 / 255.0).abs()
                            })
                            .fold(0.0, f64::max);
                        best = best.min(worst);
                    }
                    off.push(best);
                }
            }
        }
        off.sort_by(f64::total_cmp);
        let (mean, most) = (off.iter().sum::<f64>() / off.len() as f64, off[off.len() * 95 / 100]);
        println!("{}: {} places, mean {mean:.4}, 95 % {most:.4}", p.name, off.len());
        assert!(off.len() > 5 * CELLS, "{}: too few places above the sea", p.name);
        assert!(mean < 0.012 && most < 0.05, "{}: mean {mean}, 95 % {most}", p.name);
    }
}

/// Ground too steep to hold anything is bare rock on the globe as it is under
/// the ground's shader. Only a map fine enough has such slopes: Duna's
/// canyon's.
#[test]
fn steep_ground_is_rock() {
    let p = recipe::by_name("Duna").unwrap();
    let palette = p.palette[ROCK];
    let g = Terrain::new(p, Vec::new()).bake(4096, 8);
    let mut steep = 0;
    for (n, colour) in g.normal.iter().zip(&g.colour) {
        let [e, u] = n.map(|c| c as f64 / 127.5 - 1.0);
        let upright = (1.0 - e * e - u * u).max(0.0).sqrt();
        if upright < 0.66 {
            steep += 1;
            // Darker the steeper it is.
            let [from, to, left] = ROCK_SHADE;
            let rock = palette.map(|c| srgb(c as f64 * lerp(1.0, left, smoothstep(from, to, upright))) * 255.0);
            assert!((0..3).all(|c| (colour[c] as f64 - rock[c]).abs() < 2.5), "{colour:?}, rock is {rock:?}");
        }
    }
    assert!(steep > 0);
}

/// Where a planet has a second, darker rock, a face of it stays that rock
/// however steep it is, as under the ground's shader.
#[test]
fn a_steep_face_of_dark_rock_is_dark() {
    for p in common::planets().into_iter().filter(|p| p.dark_rock) {
        let mut dark = 0;
        for i in 0..200_000 {
            let z = 1.0 - 2.0 * (i as f64 + 0.5) / 200_000.0;
            let (turn, across) = (2.399_963 * i as f64, (1.0 - z * z).sqrt());
            let mut detail = nova_terrain::math::Detail::new(2.0);
            let m = (p.surface)(&p, [across * turn.cos(), across * turn.sin(), z], &mut detail).material;
            if m[DARK_ROCK] < 0.95 {
                continue;
            }
            dark += 1;
            let face = p.colour(&m, 0.5);
            // What little else lies on it, but none of the other rock.
            let own = |c: usize| (0..MATERIALS).filter(|k| *k != ROCK).map(|k| m[k] * p.palette[k][c]).sum::<f32>();
            assert!((0..3).all(|c| (face[c] - own(c)).abs() < 0.06 * p.palette[ROCK][c]), "{}: {face:?}", p.name);
        }
        assert!(dark > 0, "{} has no dark rock", p.name);
    }
}

/// Places whose ground is known, found by latitude and longitude.
#[test]
fn a_globe_is_the_right_way_up_and_round() {
    for (t, g) in planets() {
        let h = |lat: f64, lon: f64| {
            let (u, v) = over(&g, direction(lat, lon));
            g.height[v * g.width + u] as f64
        };
        match t.planet().name {
            // The space centre is on an east coast.
            "Kerbin" => {
                assert!(h(recipe::KSC_LATITUDE, recipe::KSC_LONGITUDE - 0.5) > 0.0 && h(recipe::KSC_LATITUDE, recipe::KSC_LONGITUDE + 1.5) < 0.0);
            }
            // The cave is on a mare: dark ground.
            "Mun" => {
                let (u, v) = over(&g, direction(nova_terrain::MUN_CAVE_LATITUDE, nova_terrain::MUN_CAVE_LONGITUDE));
                let [r, ..] = g.colour[v * g.width + u];
                assert!((r as f64 / 255.0) < srgb(0.2), "{r}");
            }
            // The canyon runs west to east just south of the equator.
            "Duna" => assert!(h(-11.0, -60.0) < h(-3.0, -60.0) - 1_500.0 && h(-11.0, -60.0) < h(11.0, -60.0) - 1_500.0),
            _ => {}
        }
    }
}

/// Every pixel is the ground under its middle, whatever its place: no seam at
/// 180 degrees, none at the poles.
#[test]
fn heights_are_the_grounds_across_the_seam_and_the_poles() {
    for (t, g) in planets() {
        let (w, h) = (g.width, g.width / 2);
        let spacing = g.pixel_m(t.planet().radius_m);
        for v in [0, 1, 2, h / 6, h / 3, h / 2, h - 2, h - 1] {
            for u in [0, 1, w / 2, w - 2, w - 1] {
                let s = t.sample(g.direction(u, v), spacing);
                let floor = if t.planet().sea.is_some() { 0.0 } else { f64::MIN };
                let (got, want) = (g.height[v * w + u] as f64, s.height_m);
                // Near the poles pixels are mixed from their neighbours'.
                let slack = if v == h / 2 || v == h / 3 { 1.0 } else { 250.0 };
                assert!((got.max(floor) - want.max(floor)).abs() < slack, "{} {u} {v}: {got}, the ground {want}", t.planet().name);
            }
        }
        // Along the seam the maps step no more than beside it.
        let step = |a: usize, b: usize| (0..h).map(|v| (0..3).map(|c| g.colour[v * w + a][c].abs_diff(g.colour[v * w + b][c]) as u32).sum::<u32>()).sum::<u32>() as f64 / h as f64;
        let beside = (1..9).map(|k| step(k, k + 1).max(step(w - 1 - k, w - 2 - k))).fold(0.0, f64::max);
        assert!(step(w - 1, 0) <= beside * 1.5 + 1.0, "{}: {} at the seam, {beside} beside it", t.planet().name, step(w - 1, 0));
        // At a pole all longitudes meet.
        for v in [0, h - 1] {
            let row = &g.height[v * w..(v + 1) * w];
            let (low, high) = row.iter().fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(*h), b.max(*h)));
            assert!(((high - low) as f64) < spacing, "{}: {low} to {high} round a pole", t.planet().name);
        }
        // Past it the ground goes on down the meridian across it: the pole
        // itself has one height, by whatever longitude it is come to.
        for y in [0.0, 1.0] {
            for x in [0.0, 0.1, 0.3, 0.45] {
                let (here, across) = (g.height_at(x, y), g.height_at(x + 0.5, y));
                assert!((here - across).abs() < 1e-2, "{}: {here} and {across} at a pole", t.planet().name);
            }
        }
    }
}

/// A slope that rises to the east leans the normal west; to the north, south.
#[test]
fn normals_lean_away_from_rising_ground() {
    for (t, g) in planets() {
        let (w, h) = (g.width, g.width / 2);
        let (mut east, mut north) = ((0, 0), (0, 0));
        for v in h / 4..3 * h / 4 {
            for u in 1..w - 1 {
                let lat = ((v as f64 + 0.5) / h as f64 - 0.5) * std::f64::consts::PI;
                let pixel = g.pixel_m(t.planet().radius_m);
                let at = |u: usize, v: usize| (g.height[v * w + u] as f64).max(if t.planet().sea.is_some() { 0.0 } else { f64::MIN });
                let rises = [(at(u + 1, v) - at(u - 1, v)) / (2.0 * pixel * lat.cos()), (at(u, v + 1) - at(u, v - 1)) / (2.0 * pixel)];
                for (count, rise, lean) in [(&mut east, rises[0], g.normal[v * w + u][0]), (&mut north, rises[1], g.normal[v * w + u][1])] {
                    if rise.abs() > 0.02 {
                        count.0 += 1;
                        count.1 += ((lean as f64 - 127.5) * rise < 0.0) as usize;
                    }
                }
            }
        }
        for (all, right) in [east, north] {
            assert!(all > 0 && right == all, "{}: {right} of {all}", t.planet().name);
        }
    }
}

#[test]
fn the_same_bits_on_any_number_of_threads() {
    for p in common::planets() {
        let t = Terrain::new(p, Vec::new());
        assert!(t.bake(256, 1) == t.bake(256, 7));
    }
}

/// Once told to stop, each thread ends at its next row, whichever map it is
/// at: it is asked once more, and so is the whole.
#[test]
fn a_bake_stops_where_it_is_told_to() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const THREADS: usize = 4;
    let t = Terrain::new(recipe::mun(), Vec::new());
    // Rows to ask at: one a row of each of the two maps, and more.
    let asked = AtomicUsize::new(0);
    assert!(t.bake_unless(256, THREADS, &|| { asked.fetch_add(1, Ordering::Relaxed); false }).is_some());
    let whole = asked.into_inner();
    for at in [0, 1, whole / 4, whole / 2 + THREADS, whole - 1] {
        let asked = AtomicUsize::new(0);
        assert!(t.bake_unless(256, THREADS, &|| asked.fetch_add(1, Ordering::Relaxed) >= at).is_none(), "told at {at} of {whole}");
        let after = asked.into_inner() - at;
        assert!(after <= THREADS + 1, "asked {after} times more, told at {at} of {whole}");
    }
}
