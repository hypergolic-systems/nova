//! What each planet promises: its geology, and the space centre's ground.

use std::collections::HashMap;

use nova_terrain::landform::CraterLaw;
use nova_terrain::math::{Detail, add, cross, direction, length, noise, normalize, scale, sub, V};
use nova_terrain::{recipe, Terrain};

fn terrain(name: &str) -> Terrain {
    Terrain::new(recipe::by_name(name).unwrap(), Vec::new())
}
/// `n` directions spread evenly over the sphere.
fn spread(n: usize) -> impl Iterator<Item = V> {
    (0..n).map(move |i| {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
        let (s, a) = ((1.0 - z * z).sqrt(), 2.399_963 * i as f64);
        [s * a.cos(), s * a.sin(), z]
    })
}
/// The direction `east_m` and `north_m` from the space centre.
fn from_ksc(t: &Terrain, east_m: f64, north_m: f64) -> V {
    let up = direction(recipe::KSC_LATITUDE, recipe::KSC_LONGITUDE);
    let east = normalize([-up[1], up[0], 0.0]);
    let north = cross(up, east);
    normalize(add(up, scale(add(scale(east, east_m), scale(north, north_m)), 1.0 / t.planet().radius_m)))
}

#[test]
fn ksc_ground_is_flat_and_at_its_height() {
    let t = terrain("Kerbin");
    for east in (-30..=20).map(|i| i as f64 * 100.0) {
        for north in (-25..=25).map(|i| i as f64 * 100.0) {
            let h = t.height(from_ksc(&t, east, north));
            assert!((h - recipe::KSC_HEIGHT_M).abs() < 0.05, "{h} m at {east} m east, {north} m north");
        }
    }
}

#[test]
fn ksc_is_on_an_east_coast() {
    let t = terrain("Kerbin");
    let sea = (1..=300).map(|i| i as f64 * 100.0).find(|e| t.height(from_ksc(&t, *e, 0.0)) < 0.0).expect("no sea within 30 km east");
    assert!(sea > 2_500.0, "the sea is {sea} m away, in the space centre");
    for west in (0..=300).map(|i| i as f64 * 100.0) {
        assert!(t.height(from_ksc(&t, -west, 0.0)) > 0.0, "sea {west} m west");
    }
    // A launch east flies over water.
    let over = (1..=100).filter(|i| t.height(from_ksc(&t, *i as f64 * 1_000.0, 0.0)) < 0.0).count();
    assert!(over > 60, "sea under {over} of the first 100 km");
}

/// Craters a square metre from each half-diameter to the next, from their
/// rims round many places: each stands for the area it could be found from.
fn crater_density(mare: bool) -> Vec<f64> {
    let p = recipe::mun();
    let (mut bins, mut places) = (vec![0.0; 4], 0);
    for d in spread(60_000) {
        let (craters, plain) = recipe::mun_craters_round(&p, d);
        if plain != mare {
            continue;
        }
        places += 1;
        for c in craters {
            let bin = (22_000.0 / (2.0 * c.radius_m)).log2().floor() as usize;
            if bin < bins.len() {
                bins[bin] += 1.0 / (std::f64::consts::PI * c.radius_m * c.radius_m);
            }
        }
    }
    bins.into_iter().map(|b| b / places as f64).collect()
}

#[test]
fn mun_crater_counts_follow_their_size_law() {
    let (high, plain) = (crater_density(false), crater_density(true));
    // The Moon's counts fall with about the square of the diameter. The
    // first bin holds only the largest class's upper half.
    for pair in high[1..].windows(2) {
        let power = (pair[1] / pair[0]).log2();
        assert!((1.5..2.6).contains(&power), "counts fall as diameter to the -{power}: {high:?}");
    }
    let share = plain.iter().sum::<f64>() / high.iter().sum::<f64>();
    assert!(share < 0.5, "maria keep {share} of the highlands' craters");
    assert!(share > 0.02, "maria have no craters");
}

#[test]
fn crater_depth_follows_diameter() {
    let law = CraterLaw { complex_m: 9_000.0, wear: 0.8 };
    let measured = |d: f64| {
        let r = d / 2.0;
        // The deepest floor, not the peak, against the rim.
        let floor = (0..100).map(|i| law.height(i as f64 / 100.0 * r, r, 0.0)).fold(f64::MAX, f64::min);
        (law.height(r, r, 0.0) - floor) / d
    };
    for d in [50.0, 500.0, 5_000.0] {
        assert!((0.17..0.23).contains(&measured(d)), "a simple crater {d} m across is {} of that deep", measured(d));
    }
    let mut last = measured(9_000.0);
    for d in [20_000.0, 40_000.0, 80_000.0] {
        let now = measured(d);
        assert!(now < 0.8 * last, "a complex crater {d} m across is {now} of that deep, one half its size {last}");
        last = now;
    }
}

#[test]
fn every_zone_is_found_on_its_planet() {
    for p in recipe::all() {
        let t = Terrain::new(p, Vec::new());
        let mut found: HashMap<u16, usize> = HashMap::new();
        for d in spread(30_000) {
            *found.entry(t.sample(d, 0.0).zone).or_default() += 1;
        }
        for (i, name) in t.planet().zones.iter().enumerate() {
            assert!(found.remove(&(i as u16)).is_some_and(|n| n >= 5), "{} has next to no {name}", t.planet().name);
        }
        assert!(found.is_empty(), "{} has zones with no name", t.planet().name);
    }
}

/// The Moon's near side is one dark region: most of the lava seen from
/// Kerbin can be crossed without leaving it.
#[test]
fn the_muns_maria_join() {
    let t = terrain("Mun");
    const N: i32 = 90;
    let dark: Vec<bool> = (0..N * N)
        .map(|i| {
            let d = direction((i / N) as f64 * 2.0 - 89.0, (i % N) as f64 * 2.0 - 89.0);
            t.sample(d, 2_000.0).zone == 1
        })
        .collect();
    let mut seen = vec![false; dark.len()];
    let mut largest = 0;
    for start in 0..dark.len() {
        let (mut open, mut size) = (vec![start as i32], 0);
        while let Some(i) = open.pop() {
            if seen[i as usize] || !dark[i as usize] {
                continue;
            }
            seen[i as usize] = true;
            size += 1;
            let (y, x) = (i / N, i % N);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if (0..N).contains(&(x + dx)) && (0..N).contains(&(y + dy)) {
                    open.push((y + dy) * N + x + dx);
                }
            }
        }
        largest = largest.max(size);
    }
    let all = dark.iter().filter(|d| **d).count();
    assert!(largest * 2 > all, "the largest mare is {largest} of {all}");
}

/// Within a vertex or two there is no hole or spike: the ground between two
/// points two metres apart rises by no more than a sheer cliff would.
#[test]
fn ground_has_no_jumps() {
    for p in recipe::all() {
        let t = Terrain::new(p, Vec::new());
        let r = t.planet().radius_m;
        for (i, d) in spread(20_000).enumerate() {
            let side = normalize(cross(d, [noise(1, [i as f64 * 0.37, 0.2, 0.7]), 0.3, 0.9]));
            let near = normalize(add(d, scale(side, 0.01 / r)));
            let rise = (t.height(near) - t.height(d)).abs();
            let across = length(sub(near, d)) * r;
            assert!(rise < 40.0 * across, "{}: {rise} m up in {across} m at {d:?}", t.planet().name);
        }
    }
}

/// The game's shader takes the weights as shares of the ground; a sum other
/// than 1 would be drawn brighter or darker by anything that does not
/// rescale them.
#[test]
fn material_shares_come_to_one() {
    for name in ["Kerbin", "Mun", "Duna"] {
        let t = terrain(name);
        for d in spread(40_000) {
            // What the recipe says, before `sample` makes any sum come to 1.
            let m = (t.planet().surface)(t.planet(), d, &mut Detail::new(5.0)).material;
            let sum: f32 = m.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5 && m.iter().all(|&m| m >= 0.0), "{name} at {d:?}: {m:?} come to {sum}");
        }
    }
}
