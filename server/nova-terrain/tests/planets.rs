//! What each planet promises: its geology, and the space centre's ground.

use std::collections::HashMap;

use nova_terrain::landform::{piece, scattered, CraterLaw, Craters, Volcano};
use nova_terrain::math::{add, cross, direction, dot, hash, length, lerp, normalize, scale, unit, Detail, V};
use nova_terrain::planets::{dres, ike, moho};
use nova_terrain::{planets, recipe, PatchKey, Terrain, CELLS};

mod common;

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
    // From 3 km out the bank down to the shore begins.
    for east in (-30..=29).map(|i| i as f64 * 100.0) {
        for north in (-25..=25).map(|i| i as f64 * 100.0).filter(|n| n.hypot(east) < 3_000.0) {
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

/// From the pads a range stands in the west, clear of the horizon, and the sea
/// comes in behind the cape as well as lying before it.
#[test]
fn the_space_centre_is_between_mountains_and_the_sea() {
    let t = terrain("Kerbin");
    let r = t.planet().radius_m;
    let round = |bearing: f64, far: f64| {
        let b = bearing.to_radians();
        t.height(from_ksc(&t, far * b.sin(), far * b.cos()))
    };
    // How far above level its highest ground stands, seen over the planet's
    // curve.
    let stands = |bearing: f64| {
        (30..110)
            .map(|k| k as f64 * 1_000.0)
            .map(|far| ((round(bearing, far) - recipe::KSC_HEIGHT_M - far * far / (2.0 * r)) / far).atan().to_degrees())
            .fold(f64::MIN, f64::max)
    };
    let west: Vec<f64> = (0..=30).map(|k| stands(240.0 + 2.0 * k as f64)).collect();
    assert!(west.iter().any(|a| *a > 2.0), "nothing tall in the west: {west:.1?}");
    assert!(west.iter().filter(|a| **a > 0.6).count() * 2 > west.len(), "no range, only a peak or two: {west:.1?}");
    let sound = (0..=30).any(|k| (60..200).any(|f| round(280.0 + 2.0 * k as f64, f as f64 * 100.0) < 0.0));
    assert!(sound, "no water within 20 km in the north-west");
}

/// The shore the space centre looks out on has coves and points, and a bank
/// at the water rather than a flat.
#[test]
fn the_space_centres_shore_is_not_a_line() {
    let t = terrain("Kerbin");
    let height = |east: f64, north: f64| t.height(from_ksc(&t, east, north));
    let shore: Vec<f64> = (-40..=20)
        .map(|k| k as f64 * 200.0)
        .map(|north| {
            let e = (100..1_200).map(|i| i as f64 * 10.0).find(|e| height(*e, north) < 0.0).expect("a shore in the east");
            let bank = height(e - 500.0, north);
            assert!(bank > 6.0, "only {bank} m high 500 m from the water, {north} m north");
            e
        })
        .collect();
    // How far it strays from a line drawn along any 4 km of it.
    for part in shore.windows(21).step_by(10) {
        let line = |k: usize| lerp(part[0], part[20], k as f64 / 20.0);
        let strays = (0..=20).map(|k| (part[k] - line(k)).abs()).fold(0.0, f64::max);
        assert!(strays > 100.0, "4 km of it stray {strays} m from a line: {part:.0?}");
    }
}

/// Beyond the space centre's own ground too, the land by the water stands on a
/// bank: 500 m inland a player is well above it, not on a flat.
#[test]
fn the_shore_by_the_space_centre_is_a_bank() {
    let t = terrain("Kerbin");
    let height = |east: f64, north: f64| t.height(from_ksc(&t, east, north));
    let mut banks: Vec<f64> = (0..60)
        .map(|k| -14_000.0 - 400.0 * k as f64)
        .filter_map(|north| {
            // The outermost shore: looked for from the sea.
            let e = (0..1_200).map(|i| 25_000.0 - i as f64 * 25.0).find(|e| height(*e, north) > 0.0)?;
            Some(height(e - 500.0, north))
        })
        .collect();
    banks.sort_by(f64::total_cmp);
    println!("banks {banks:.0?}");
    assert!(banks.len() > 40, "a shore at only {} of 60", banks.len());
    assert!(banks[banks.len() / 2] > 8.0, "half of the shore is lower than {} m 500 m from the water", banks[banks.len() / 2]);
}

/// In the mountains there are peaks: summits the ground falls away from all
/// round, not only to the two sides of a crest. And in hollows between them,
/// off the rivers' ways, there is water.
#[test]
fn kerbins_mountains_have_summits_and_tarns() {
    let t = terrain("Kerbin");
    let planet = t.planet();
    let round = |d: V, far_m: f64, turns: f64| {
        let (a, b) = (normalize([-d[1], d[0], 0.0]), cross(d, normalize([-d[1], d[0], 0.0])));
        let (s, c) = (turns * std::f64::consts::TAU).sin_cos();
        normalize(add(d, scale(add(scale(a, c), scale(b, s)), far_m / planet.radius_m)))
    };
    let (mut places, mut summits, mut tarns) = (0, 0, 0);
    for (i, d) in spread(12_000).enumerate() {
        if planet.zones[t.sample(d, 100.0).zone as usize] != "Mountains" {
            continue;
        }
        places += 1;
        let (top, high) = climb(planet.radius_m, d, 3_000.0, i as u64, |d| t.sample(d, 100.0).height_m);
        let ring = (0..24).map(|k| t.sample(round(top, 2_000.0, k as f64 / 24.0), 100.0).height_m).fold(f64::MIN, f64::max);
        summits += (high - ring > 550.0) as usize;
        tarns += (1..=8).any(|k| (0..12).any(|j| {
            let s = t.sample(round(d, 2_000.0 * k as f64, j as f64 / 12.0), 100.0);
            s.height_m < 0.0 && planet.zones[s.zone as usize] != "River Valley"
        })) as usize;
    }
    println!("{places} places in mountains: {summits} below a summit, {tarns} near a tarn");
    assert!(summits * 4 > places, "summits by only {summits} of {places}");
    assert!(tarns * 30 > places, "still water by only {tarns} of {places}");
}

/// Mountains stand well above their valleys, and here and there the valleys
/// are deep enough to hold the sea.
#[test]
fn kerbins_mountains_have_relief_and_water() {
    let t = terrain("Kerbin");
    let r = t.planet().radius_m;
    let (mut places, mut tall, mut wet) = (0, 0, 0);
    for d in spread(12_000) {
        if t.planet().zones[t.sample(d, 100.0).zone as usize] != "Mountains" {
            continue;
        }
        places += 1;
        let (a, b) = (normalize([-d[1], d[0], 0.0]), cross(d, normalize([-d[1], d[0], 0.0])));
        let round = (-10..=10).flat_map(|i| (-10..=10).map(move |j| (i as f64 * 2_000.0, j as f64 * 2_000.0)));
        let (low, high) = round
            .map(|(x, y)| t.sample(normalize(add(d, scale(add(scale(a, x), scale(b, y)), 1.0 / r))), 100.0).height_m)
            .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
        tall += (high - low > 2_000.0) as usize;
        wet += (low < 0.0) as usize;
    }
    println!("{places} places in mountains: {tall} with 2 km of relief within 20 km, {wet} with water");
    assert!(tall * 4 > places * 3, "relief of 2 km by only {tall} of {places}");
    assert!(wet * 8 > places, "water by only {wet} of {places}");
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
    for t in common::terrains() {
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

/// Its finest cells are small enough to stand on and no smaller than they need
/// be, its ground stays well clear of its centre, and a globe kept on disk is
/// made again when its own file changes.
#[test]
fn every_planet_is_one_the_game_can_hold() {
    for p in common::planets() {
        let cell_m = PatchKey::side(p.max_level) * p.radius_m / CELLS as f64;
        assert!((1.2..3.0).contains(&cell_m), "{}'s finest cells are {cell_m:.2} m", p.name);
        assert!(p.max_relief_m < 0.6 * p.radius_m, "{}: relief of {} m on a radius of {} m", p.name, p.max_relief_m, p.radius_m);
        let own = format!("name: \"{}\"", p.name);
        assert!(std::str::from_utf8(p.source).unwrap().contains(&own), "{}'s `source` is another planet's file", p.name);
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

/// Walks `steps` steps of `step_m` through `middle`, on a bearing, and halves
/// every steep step down to a hundredth of a millimetre. What still rises
/// `TEAR_M` there is no slope, however steep: the ground is torn.
fn tear(t: &Terrain, middle: V, bearing_deg: f64, step_m: f64, steps: usize) -> Option<String> {
    const TEAR_M: f64 = 0.05;
    let r = t.planet().radius_m;
    let east = normalize(cross([0.0, 0.0, 1.0], middle));
    let north = cross(middle, east);
    let (s, c) = bearing_deg.to_radians().sin_cos();
    let along = add(scale(east, s), scale(north, c));
    let at = |m: f64| add(scale(middle, (m / r).cos()), scale(along, (m / r).sin()));
    let start = -0.5 * step_m * steps as f64;
    let (mut x, mut h) = (start, t.height(at(start)));
    for i in 1..=steps {
        let (y, k) = (start + step_m * i as f64, t.height(at(start + step_m * i as f64)));
        if (k - h).abs() > 0.15 * step_m {
            let (mut a, mut ha, mut b, mut hb) = (x, h, y, k);
            while b - a > 1e-5 && (hb - ha).abs() > TEAR_M {
                let m = 0.5 * (a + b);
                let hm = t.height(at(m));
                if (hm - ha).abs() > (hb - hm).abs() { (b, hb) = (m, hm) } else { (a, ha) = (m, hm) }
            }
            // A cave's opening has a brink: this height is the pit's in it,
            // and the finest ground a hole (tests/volume.rs).
            if (hb - ha).abs() > TEAR_M && !t.is_opening(at(a)) && !t.is_opening(at(b)) {
                let d = at(a);
                let (lat, lon) = (d[2].asin().to_degrees(), d[1].atan2(d[0]).to_degrees());
                return Some(format!("{}: torn by {:.2} m at ({lat:.4}, {lon:.4}), {}", t.planet().name, (hb - ha).abs(), t.planet().zones[t.sample(d, 0.0).zone as usize]));
            }
        }
        (x, h) = (y, k);
    }
    None
}
/// Every tear found on these walks: a middle, a bearing, a step and how many.
fn no_tears(name: &str, walks: &[(V, f64, f64, usize)]) {
    let t = terrain(name);
    let hands = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut found: Vec<String> = std::thread::scope(|scope| {
        let work = || {
            let mut mine = Vec::new();
            while let Some(&(d, bearing, step, n)) = walks.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                mine.extend(tear(&t, d, bearing, step, n));
            }
            mine
        };
        let hands: Vec<_> = (0..hands).map(|_| scope.spawn(work)).collect();
        hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    found.sort();
    assert!(!walks.is_empty());
    assert!(found.is_empty(), "{} of {} walks cross a tear:\n{}", found.len(), walks.len(), found.join("\n"));
}
/// Walks of 400 m at places of one zone.
fn in_zone(name: &str, zone: &str, most: usize) -> Vec<(V, f64, f64, usize)> {
    let t = terrain(name);
    let zone = t.planet().zones.iter().position(|z| *z == zone).unwrap() as u16;
    spread(60_000).filter(|d| t.sample(*d, 500.0).zone == zone).step_by(3).take(most).enumerate().map(|(i, d)| (d, i as f64 * 77.0, 2.0, 200)).collect()
}

/// Stock sets one model down at each: a ring of stones, and a rock with a
/// cave in it. Neither may hang over a slope.
#[test]
fn vallhenge_and_tylos_cave_have_level_ground() {
    for (name, lat, lon) in [("Vall", -60.089, 83.780), ("Tylo", 40.204, 173.998)] {
        let t = terrain(name);
        let middle = t.height(direction(lat, lon));
        for (east, north) in (-6..=6).flat_map(|e| (-6..=6).map(move |n| (e as f64 * 50.0, n as f64 * 50.0))) {
            let off = t.height(beside(&t, lat, lon, east, north)) - middle;
            assert!(off.abs() < 1.0, "{name}: {off:.2} m at {east}, {north}");
        }
    }
}

/// Eeloo's soft ice lies level: whatever stands on it is adrift there, and
/// between its cells a craft can land.
#[test]
fn eeloos_soft_ice_is_level() {
    let t = terrain("Eeloo");
    let patch = t.planet().zones.iter().position(|z| *z == "Soft Ice").unwrap() as u16;
    let mut heights: Vec<f64> = spread(60_000).map(|d| t.sample(d, 100.0)).filter(|s| s.zone == patch).map(|s| s.height_m).collect();
    heights.sort_by(f64::total_cmp);
    let at = |share: f64| heights[(share * (heights.len() - 1) as f64) as usize];
    assert!(at(0.95) - at(0.05) < 300.0, "from {} to {} m", at(0.05), at(0.95));
}

/// All over each planet; in every one of its zones, for a rare one is easily
/// missed; and at its poles, where whatever goes by longitude goes wrong.
#[test]
fn no_planet_is_torn() {
    for p in common::planets() {
        let mut walks: Vec<_> = spread(1_500).enumerate().map(|(i, d)| (d, i as f64 * 77.0, 2.0, 200)).collect();
        walks.extend(p.zones.iter().flat_map(|z| in_zone(p.name, z, 100)));
        walks.extend((0..16).flat_map(|k| [1.0, -1.0].map(|z| (normalize([1e-7, 0.0, z]), k as f64 * 11.0, 2.0, 200))));
        no_tears(p.name, &walks);
    }
}
/// Where gullies meet crests, and where tears of up to 104 m once stood.
#[test]
fn mountain_belts_are_not_torn() {
    let mut walks = in_zone("Kerbin", "Mountains", 500);
    for (lat, lon) in [(-22.4506, -101.9917), (67.594, 140.409), (49.408, -88.618)] {
        walks.extend((0..4).map(|k| (direction(lat, lon), k as f64 * 45.0, 2.0, 300)));
    }
    no_tears("Kerbin", &walks);
}
#[test]
fn islands_are_not_torn() {
    no_tears("Kerbin", &in_zone("Kerbin", "Archipelago", 500));
}
#[test]
fn steppes_are_not_torn() {
    no_tears("Kerbin", &in_zone("Kerbin", "Steppe", 1_000));
}
#[test]
fn dunes_are_not_torn() {
    no_tears("Duna", &in_zone("Duna", "Dune Sea", 300));
    no_tears("Kerbin", &in_zone("Kerbin", "Desert", 300));
}
/// Over the lip of the summit craters, where a flank meets a rim.
#[test]
fn summit_craters_are_not_torn() {
    let across = |lat, lon, wide: f64| (0..24).map(move |k| (direction(lat, lon), k as f64 * 7.5, 2.0, (wide * 1.5) as usize));
    no_tears("Kerbin", &across(11.0, -92.0, 1_500.0).chain(across(24.0, 31.0, 1_900.0)).collect::<Vec<_>>());
    no_tears("Duna", &across(11.0, -104.0, 5_500.0).collect::<Vec<_>>());
}
/// Soft shores and hard ones, and where one turns into the other.
#[test]
fn coasts_are_not_torn() {
    no_tears("Kerbin", &in_zone("Kerbin", "Coast", 2_000));
}
/// Down each river to the sea: across the shore wherever a valley meets it.
#[test]
fn river_mouths_are_not_torn() {
    let t = terrain("Kerbin");
    let r = t.planet().radius_m;
    let wet = |d: V| t.sample(d, 500.0).zone == 0;
    let river = t.planet().zones.iter().position(|z| *z == "River Valley").unwrap() as u16;
    let mut walks: Vec<_> = (0..4).map(|k| (direction(-35.057, 118.774), k as f64 * 45.0, 2.0, 600)).collect();
    for d in spread(60_000).filter(|d| t.sample(*d, 500.0).zone == river) {
        for k in 0..8 {
            let (east, north) = (normalize([-d[1], d[0], 0.0]), k as f64 * 45.0);
            let go = add(scale(east, north.to_radians().sin()), scale(cross(d, east), north.to_radians().cos()));
            let far = normalize(add(d, scale(go, 6_000.0 / r)));
            if wet(far) && walks.len() < 300 {
                walks.push((normalize(add(d, scale(go, 3_000.0 / r))), north, 4.0, 1_600));
                break;
            }
        }
    }
    no_tears("Kerbin", &walks);
}
/// Over the bends of the great canyon's troughs, where they join and where
/// they end, over the maze at its head and the fallen ground at its mouth.
#[test]
fn canyon_bends_are_not_torn() {
    let mut walks = Vec::new();
    for (lat, lon) in [(-7.4, -86.0), (-7.8, -73.0), (-10.8, -60.0), (-12.0, -38.0), (-2.4, -69.0), (-7.6, -65.0), (3.0, -70.0), (-6.4, -56.0), (3.5, -28.0), (-15.0, -59.0), (-5.4, -101.0), (-8.0, -33.0)] {
        for k in 0..12 {
            let aside = k as f64 * 0.9 - 5.0;
            walks.push((direction(lat + aside, lon), 90.0, 10.0, 6_000));
            walks.push((direction(lat, lon + aside), 0.0, 10.0, 6_000));
        }
    }
    no_tears("Duna", &walks);
}

/// What is scattered is met from anywhere it reaches, half a cell off, also
/// where a cell is so large that the planet curves away within it: otherwise
/// its outer parts are cut off at a wall.
#[test]
fn scattered_things_are_met_everywhere_they_reach() {
    // The largest craters' cells on the Mun are over half its radius.
    for (cells_to_a_radius, seeds) in [(1.48f64, 400), (2.96, 100), (3.5, 60), (6.0, 20), (20.0, 2)] {
        for seed in 0..seeds {
            let mut centres = HashMap::new();
            for d in spread((60.0 * cells_to_a_radius * cells_to_a_radius) as usize) {
                scattered(seed, d, cells_to_a_radius, 1.0, |c, k| {
                    centres.insert(k, c);
                });
            }
            assert!(!centres.is_empty());
            for (&k, &c) in &centres {
                let east = normalize(cross([0.0, 0.0, 1.0], c));
                let north = cross(c, east);
                // Straight across, not along the ground.
                let turn = 2.0 * (0.5 * 0.4999 / cells_to_a_radius).asin();
                for i in 0..32 {
                    let (s, co) = (i as f64 * std::f64::consts::TAU / 32.0).sin_cos();
                    let there = add(scale(c, turn.cos()), scale(add(scale(east, s), scale(north, co)), turn.sin()));
                    let mut met = false;
                    scattered(seed, there, cells_to_a_radius, 1.0, |_, other| met |= other == k);
                    assert!(met, "{cells_to_a_radius} cells to a radius, seed {seed}: one at {c:?} is not met from {there:?}");
                }
            }
        }
    }
}

/// Walks of 6 km across the edge of a zone, wherever it is met.
fn across_the_edge(name: &str, zone: &str, most: usize) -> Vec<(V, f64, f64, usize)> {
    let t = terrain(name);
    let zone = t.planet().zones.iter().position(|z| *z == zone).unwrap() as u16;
    let inside = |d: V| t.sample(d, 500.0).zone == zone;
    let mut walks = Vec::new();
    for d in spread(60_000).filter(|d| inside(*d)) {
        for k in 0..4 {
            let north = k as f64 * 90.0;
            let east = normalize([-d[1], d[0], 0.0]);
            let go = add(scale(east, north.to_radians().sin()), scale(cross(d, east), north.to_radians().cos()));
            let off = |m: f64| normalize(add(d, scale(go, m / t.planet().radius_m)));
            if !inside(off(5_000.0)) {
                walks.push((off(2_500.0), north, 4.0, 1_500));
                break;
            }
        }
    }
    // From pole to pole, not the first that are met.
    let every = walks.len().div_ceil(most).max(1);
    walks.into_iter().step_by(every).collect()
}
/// Where lava laps the highlands and the walls of its basins.
#[test]
fn shores_of_the_maria_are_not_torn() {
    no_tears("Mun", &across_the_edge("Mun", "Mare", 300));
}
/// The scarp between Duna's highlands and lowlands, wall and slope and where
/// one turns into the other.
#[test]
fn dunas_scarp_is_not_torn() {
    no_tears("Duna", &across_the_edge("Duna", "Northern Lowlands", 300));
}
/// From bare ground onto each of Duna's ice sheets. The sheet's own edge, not
/// the frost's round it, which is only a colour: a polar cap by its zone
/// begins at the frost.
#[test]
fn edges_of_dunas_ice_are_not_torn() {
    let (from, to) = (0.90f64.asin().to_degrees(), 0.98f64.asin().to_degrees());
    let long = (to - from).to_radians() * terrain("Duna").planet().radius_m;
    let step = 5.0;
    let walks: Vec<_> = (0..240).map(|k| (direction(if k % 2 == 0 { 0.5 } else { -0.5 } * (from + to), k as f64 * 1.5), 0.0, step, (long / step) as usize)).collect();
    no_tears("Duna", &walks);
}

/// Out from the middle of the great canyon to where nothing of it is left:
/// over its brink, and over every line past which the recipe stops asking
/// how far away it is.
#[test]
fn ground_round_the_great_canyon_is_not_torn() {
    let t = terrain("Duna");
    let r = t.planet().radius_m;
    let mut walks = Vec::new();
    for (i, d) in spread(12_000).enumerate() {
        let (lat, lon) = (d[2].asin().to_degrees(), d[1].atan2(d[0]).to_degrees());
        if (-36.0..22.0).contains(&lat) && (-125.0..-8.0).contains(&lon) {
            walks.push((d, i as f64 * 77.0, 8.0, 1_500));
        }
    }
    assert!(walks.len() as f64 * 12_000.0 > r);
    no_tears("Duna", &walks);
}

/// Over the edges of each kind of country on the ice worlds and Tylo: shores
/// that freeze or flood, canyon rims, broken ice, scarps, soot.
#[test]
fn edges_on_the_outer_worlds_are_not_torn() {
    for (name, zones) in [
        ("Vall", &["Frozen Sea", "Ranges", "Grooved Belt", "Broken Ice", "Open Cracks"][..]),
        ("Tylo", &["Great Plain", "Rings", "Long Arc", "Broken Highlands", "Great Craters", "Soot"]),
        ("Eeloo", &["Canyons", "Soft Ice", "Drifted Mountains", "Tarred Hills", "Brown Hollows", "Bladed Ice", "Polar Frost", "Ice Volcano"]),
    ] {
        for zone in zones {
            no_tears(name, &across_the_edge(name, zone, 60));
        }
    }
}

/// Two centimetres a step, straight over a place: random walks never cross a
/// point, and there every slope that does not come to nothing leaps.
fn over_the_middle(d: V) -> impl Iterator<Item = (V, f64, f64, usize)> {
    (0..4).map(move |k| (d, 10.0 + k as f64 * 45.0, 0.02, 20))
}
/// Middles of craters that a planet's ground slopes for: `complex` ones, with
/// peaks, and of the plain bowls no more than `simple`.
fn crater_middles(craters: &Craters, radius_m: f64, simple: usize) -> Vec<V> {
    let mut found = HashMap::new();
    for d in spread(20_000) {
        craters.reaching(d, radius_m, |_| true, |_, _| 1.0, |c| {
            found.insert(c.hash, (c.centre, 2.0 * c.radius_m > craters.law.complex_m));
        });
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_by_key(|f| f.0);
    let (complex, bowls): (Vec<_>, Vec<_>) = found.into_iter().map(|f| f.1).partition(|f| f.1);
    // Enough of them to say anything: a small world may have few with peaks,
    // or be too small for any.
    assert!((complex.len() + simple > 50 || craters.largest_m < craters.law.complex_m) && bowls.len() >= simple);
    complex.into_iter().chain(bowls.into_iter().take(simple)).map(|f| f.0).collect()
}
#[test]
fn middles_of_the_muns_craters_are_not_torn() {
    let mun = recipe::mun();
    let mut middles: Vec<V> = recipe::mun_since(&mun).iter().flat_map(|c| crater_middles(c, mun.radius_m, 300)).collect();
    middles.extend(crater_middles(&recipe::mun_before(&mun), mun.radius_m, 0));
    // Two of the rayed ones.
    middles.extend([direction(-43.0, -11.0), direction(9.0, -20.0)]);
    no_tears("Mun", &middles.into_iter().flat_map(over_the_middle).collect::<Vec<_>>());
}
#[test]
fn middles_of_dunas_craters_are_not_torn() {
    let duna = recipe::duna();
    no_tears("Duna", &crater_middles(&recipe::duna_craters(&duna), duna.radius_m, 300).into_iter().flat_map(over_the_middle).collect::<Vec<_>>());
}
/// Volcanoes, basins, the bulge and the sag: whatever is laid out round a point.
#[test]
fn middles_of_other_round_things_are_not_torn() {
    let over = |at: &[(f64, f64)]| at.iter().flat_map(|a| over_the_middle(direction(a.0, a.1))).collect::<Vec<_>>();
    no_tears("Kerbin", &over(&[(11.0, -92.0), (24.0, 31.0), (-33.0, 118.0), (47.0, -20.0), (recipe::KSC_LATITUDE, recipe::KSC_LONGITUDE)]));
    no_tears("Mun", &over(&[(12.0, -14.0), (14.0, -57.0), (34.0, -17.0), (17.0, 60.0), (-54.0, 172.0), (5.0, -140.0)]));
    no_tears("Vall", &over(&[(-60.089, 83.780), (90.0, 0.0), (-90.0, 0.0)]));
    no_tears("Tylo", &over(&[(-20.0, -28.0), (-36.0, 166.0), (-17.4, -116.9), (27.0, 0.0), (77.0, 150.0), (-43.2, -24.5), (3.0, -20.0), (40.204, 173.998), (-3.0, -70.0)]));
    no_tears("Eeloo", &over(&[(-7.5, 1.3), (23.8, -52.3), (-42.0, -15.0), (-33.0, 6.0), (4.0, 86.0), (22.0, 25.0), (-52.0, 54.0), (31.0, 61.5)]));
    no_tears("Duna", &over(&[(3.0, -112.0), (19.0, -134.0), (11.0, -104.0), (1.0, -113.0), (-9.0, -121.0), (25.0, 147.0), (90.0, 0.0), (-90.0, 0.0)]));
}
/// Long walks on every bearing across a place, out past everything laid there:
/// over its edge, and over every line past which the recipe stops asking.
fn across(places: &[(f64, f64)], wide_m: f64) -> Vec<(V, f64, f64, usize)> {
    places.iter().flat_map(|&(lat, lon)| (0..24).map(move |k| (direction(lat, lon), 3.0 + k as f64 * 7.5, 8.0, (wide_m / 8.0) as usize))).collect()
}
/// Walks round a place at each of these distances from it, m: 72 short ones
/// that touch the circle, end to end. Walks through the middle run along what
/// is laid out like spokes and never cross from one spoke to the next.
fn round_about(name: &str, places: &[(f64, f64)], out_m: &[f64]) -> Vec<(V, f64, f64, usize)> {
    let r = terrain(name).planet().radius_m;
    let mut walks = Vec::new();
    for middle in places.iter().map(|a| direction(a.0, a.1)) {
        let east = normalize(cross(if middle[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }, middle));
        let north = cross(middle, east);
        for &out in out_m {
            let steps = (out * std::f64::consts::TAU / 72.0 / 4.0).ceil() as usize + 2;
            for k in 0..72 {
                let (s, c) = (k as f64 * 5.0).to_radians().sin_cos();
                let at = normalize(add(middle, scale(add(scale(east, c), scale(north, s)), (out / r).tan())));
                let on = add(scale(east, -s), scale(north, c));
                // As `tear` counts bearings: from the north there.
                let here = normalize(cross([0.0, 0.0, 1.0], at));
                walks.push((at, dot(on, here).atan2(dot(on, cross(at, here))).to_degrees(), 4.0, steps));
            }
        }
    }
    walks
}
/// Spokes elsewhere: gullies down volcanoes, rays, lobes.
#[test]
fn nothing_is_torn_between_one_spoke_and_the_next() {
    let round: [(&str, &[(f64, f64)]); 8] = [
        ("Kerbin", &[(11.0, -92.0), (24.0, 31.0), (-33.0, 118.0), (47.0, -20.0)]),
        ("Mun", &[(-43.0, -11.0), (9.0, -20.0), (12.0, -14.0), (-54.0, 172.0)]),
        ("Duna", &[(3.0, -112.0), (19.0, -134.0), (25.0, 147.0), (90.0, 0.0)]),
        ("Dres", &[(0.9, -75.7), (-19.0, 71.0)]),
        ("Tylo", &[(-20.0, -28.0), (-36.0, 166.0), (77.0, 150.0), (3.0, -20.0)]),
        ("Eeloo", &[(23.8, -52.3), (-33.0, 6.0), (4.0, 86.0), (31.0, 61.5)]),
        ("Eve", &[(-25.0, -158.5), (6.0, 2.9), (19.0, 137.0), (-56.0, 70.0)]),
        ("Laythe", &[(-17.6, 172.5), (42.3, 153.8), (47.0, -125.0), (34.1, 74.2)]),
    ];
    for (name, places) in round {
        no_tears(name, &round_about(name, places, &[700.0, 2_000.0, 5_000.0, 11_000.0, 24_000.0]));
    }
}
/// The holes at the pole and north of the west, the canyon, the rayed craters
/// and the star of cracks, whose arms begin 5 km from its middle.
#[test]
fn mohos_sights_are_not_torn() {
    no_tears("Moho", &round_about("Moho", &[(24.7, 25.2)], &[5_200.0, 5_500.0, 6_500.0, 7_500.0, 10_000.0, 20_000.0, 40_000.0, 58_000.0]));
    no_tears("Moho", &round_about("Moho", &[(90.0, 0.0)], &[150.0, 400.0, 800.0, 1_600.0, 2_800.0, 6_000.0]));
    no_tears("Moho", &round_about("Moho", &[(76.6, -88.8), (0.5, -53.0), (-37.0, 104.0), (46.0, -37.0)], &[2_000.0, 6_000.0, 12_000.0, 20_000.0, 30_000.0]));
    let mut walks = across(&[(90.0, 0.0), (76.6, -88.8)], 80_000.0);
    walks.extend(across(&[(-33.5, -139.5), (-41.0, -141.5), (-47.0, -141.5)], 40_000.0));
    walks.extend(across(&[(0.5, -53.0), (-37.0, 104.0), (46.0, -37.0), (24.7, 25.2), (-66.0, -92.0)], 60_000.0));
    no_tears("Moho", &walks);
}
/// Where a face meets the plain, and where a scarp comes to its end.
#[test]
fn mohos_scarps_and_plains_are_not_torn() {
    let mut walks = across_the_edge("Moho", "Great Scarp", 300);
    walks.extend(across_the_edge("Moho", "Lowlands", 300));
    no_tears("Moho", &walks);
}
#[test]
fn ikes_mountains_and_hollows_are_not_torn() {
    let mut walks = across(&[(25.26, 178.29), (24.86, -83.73), (-13.0, 24.5), (1.0, 164.0), (-9.0, -73.0)], 50_000.0);
    for zone in ["Mountains", "Lowlands", "Landslide", "Grooved Ground"] {
        walks.extend(across_the_edge("Ike", zone, 200));
    }
    no_tears("Ike", &walks);
}
#[test]
fn dress_canyon_and_troughs_are_not_torn() {
    let mut walks = across(&[(-5.4, 18.5), (-2.6, 6.5), (-10.4, 31.0), (0.9, -75.7), (-19.0, 71.0), (-60.0, -58.0), (75.0, -25.0)], 50_000.0);
    for zone in ["Great Canyon", "Southern Troughs", "Lowlands"] {
        walks.extend(across_the_edge("Dres", zone, 200));
    }
    no_tears("Dres", &walks);
}
/// Crater middles, and the middles of other places laid out round a point.
fn middles_too(craters: Vec<V>, others: &[(f64, f64)]) -> Vec<(V, f64, f64, usize)> {
    craters.into_iter().chain(others.iter().map(|a| direction(a.0, a.1))).flat_map(over_the_middle).collect()
}
#[test]
fn middles_of_mohos_round_things_are_not_torn() {
    let moho = moho::moho();
    let mut middles = crater_middles(&moho::moho_since(&moho), moho.radius_m, 300);
    middles.extend(crater_middles(&moho::moho_before(&moho), moho.radius_m, 0));
    no_tears("Moho", &middles_too(middles, &[(90.0, 0.0), (76.6, -88.8), (0.5, -53.0), (-37.0, 104.0), (46.0, -37.0), (24.7, 25.2)]));
}
#[test]
fn middles_of_ikes_round_things_are_not_torn() {
    let ike = ike::ike();
    let middles = crater_middles(&ike::ike_craters(&ike), ike.radius_m, 300);
    no_tears("Ike", &middles_too(middles, &[(25.26, 178.29), (24.86, -83.73), (-13.0, 24.5), (1.0, 164.0), (-9.0, -73.0)]));
}
#[test]
fn middles_of_dress_round_things_are_not_torn() {
    let dres = dres::dres();
    let middles = dres::dres_craters(&dres).iter().flat_map(|c| crater_middles(c, dres.radius_m, 300)).collect();
    no_tears("Dres", &middles_too(middles, &[(0.9, -75.7), (-19.0, 71.0)]));
}
/// The holes and heights a player goes to are where the recipes say, each
/// deeper or higher than anything near it.
#[test]
fn the_rock_worlds_sights_stand_out() {
    let round = |t: &Terrain, d: V, m: f64| -> Vec<f64> {
        let east = normalize(cross([0.0, 1.0, 0.0], d));
        let (north, r) = (cross(d, east), t.planet().radius_m);
        (0..36).map(|k| (k as f64 * 10.0).to_radians().sin_cos()).map(|(s, c)| t.height(normalize(add(d, scale(add(scale(east, s), scale(north, c)), m / r))))).collect()
    };
    let (moho, ike, dres) = (terrain("Moho"), terrain("Ike"), terrain("Dres"));
    for (t, lat, lon, away_m) in [(&moho, 90.0, 0.0, 9_000.0), (&dres, 0.9, -75.7, 15_000.0)] {
        let d = direction(lat, lon);
        assert!(round(t, d, away_m).iter().all(|h| *h > t.height(d) + 500.0), "{} at {lat}, {lon} is no hole", t.planet().name);
    }
    for (t, lat, lon, away_m) in [(&ike, 25.26, 178.29, 9_000.0), (&dres, -19.0, 71.0, 12_000.0)] {
        let d = direction(lat, lon);
        assert!(round(t, d, away_m).iter().all(|h| *h + 500.0 < t.height(d)), "{} at {lat}, {lon} is no height", t.planet().name);
    }
}
/// Every kind of round thing, by itself: its slope comes to nothing at its
/// middle, where "away from it" has no direction.
#[test]
fn slopes_vanish_in_the_middle_of_round_things() {
    const R: f64 = 200_000.0;
    let law = CraterLaw { complex_m: 9_000.0, wear: 0.8 };
    for (i, centre) in spread(300).enumerate() {
        let k = 77 + i as u64;
        let volcano = |radius_m: f64, tall: f64, caldera: f64, deep: f64, hollow: f64| Volcano { centre, radius_m, height_m: tall * radius_m, caldera_m: caldera * radius_m, caldera_depth_m: deep * radius_m, hollow, seed: k };
        // As the recipes make them: a cone, a shield, an island, a mud cone.
        let cones = [volcano(25_000.0, 0.22, 0.06, 0.024, 1.75), volcano(78_000.0, 0.14, 0.12, 0.02, 0.85), volcano(6_000.0, 0.21, 0.09, 0.016, 1.75), volcano(500.0, 0.26, 0.18, 0.05, 1.3)];
        let east = normalize([-centre[1], centre[0], 0.0]);
        for side in [east, scale(east, -1.0), cross(centre, east)] {
            let dir = normalize(add(centre, scale(side, 0.001 / R)));
            for radius_m in [400.0, 2_000.0, 4_600.0, 6_000.0, 11_000.0, 26_000.0] {
                let slope = length(law.at(scale(dir, R), centre, R, radius_m, 0.0, k).0.g);
                assert!(slope < 1e-4, "a crater of radius {radius_m}, {k}: slope {slope} a millimetre from its middle");
            }
            for v in &cones {
                let slope = length(v.field(dir, R).0.g);
                assert!(slope < 1e-4, "{v:?}: slope {slope} a millimetre from its middle");
            }
        }
    }
}

/// Rock that only shows once the gullies that lay it bare do is left out of a
/// coarse sample too.
#[test]
fn what_is_left_out_of_rugged_ground_is_owned_up_to() {
    for p in common::planets() {
        let (name, t) = (p.name, terrain(p.name));
        for d in p.zones.iter().flat_map(|z| in_zone(name, z, 1_000)).map(|w| w.0) {
            let fine = t.height(d);
            for spacing in [8.0, 20.0, 45.0, 90.0, 180.0, 400.0, 900.0, 2_000.0] {
                let s = t.sample(d, spacing);
                let off = (s.height_m - fine).abs();
                assert!(off <= s.omitted_m + 1e-6, "{name} at {d:?}, spacing {spacing}: {off} m off, {} m left out", s.omitted_m);
            }
        }
    }
}

/// The game's shader takes the weights as shares of the ground; a sum other
/// than 1 would be drawn brighter or darker by anything that does not
/// rescale them.
#[test]
fn material_shares_come_to_one() {
    for t in common::terrains() {
        let name = t.planet().name;
        for d in spread(40_000) {
            // What the recipe says, before `sample` makes any sum come to 1.
            let m = (t.planet().surface)(t.planet(), d, &mut Detail::new(5.0)).material;
            let sum: f32 = m.iter().sum();
            assert!((sum - 1.0).abs() < 1e-5 && m.iter().all(|&m| m >= 0.0), "{name} at {d:?}: {m:?} come to {sum}");
        }
    }
}

/// How steep a side the gullies about `wavelength_m` apart and wider have at a
/// place, whatever the ground they are cut in does: a cliff that stands has no
/// part in it. Over a 64th of that: a fork in one is steep, but no taller.
fn gully_side(t: &Terrain, d: V, wavelength_m: f64) -> f64 {
    let planet = t.planet();
    let cut = |d: V| {
        let mut detail = Detail::new(0.125 * wavelength_m);
        (planet.surface)(planet, d, &mut detail);
        detail.cut_m
    };
    let (chord, e) = (wavelength_m / 64.0, wavelength_m / 128.0 / planet.radius_m);
    let (a, b) = (normalize([-d[1], d[0], 0.0]), cross(d, normalize([-d[1], d[0], 0.0])));
    let across = |way: V| (cut(normalize(add(d, scale(way, e)))) - cut(normalize(add(d, scale(way, -e))))) / chord;
    let (x, y) = (across(a), across(b));
    (x * x + y * y).sqrt()
}
/// Climbs from `d` to where `what` is greatest nearby: steps of `step_m` in
/// any direction, shorter whenever none of some helps.
fn climb(r: f64, mut d: V, mut step_m: f64, seed: u64, what: impl Fn(V) -> f64) -> (V, f64) {
    let (mut best, mut k) = (what(d), 0);
    while step_m > 4.0 {
        let mut better = false;
        for _ in 0..8 {
            k += 1;
            let way = [unit(seed, 3 * k) - 0.5, unit(seed, 3 * k + 1) - 0.5, unit(seed, 3 * k + 2) - 0.5];
            let to = normalize(add(d, scale(way, 2.0 * step_m / r)));
            let v = what(to);
            if v > best {
                (d, best, better) = (to, v, true);
                break;
            }
        }
        if !better {
            step_m *= 0.6;
        }
    }
    (d, best)
}
/// Gullies follow the slope, and near a top or a pass that turns about within
/// less than a gully's width. If they were as deep there as elsewhere their
/// sides would stand as walls, and a row of them as saw teeth. So nowhere is a
/// side much steeper than gullies down a plane have, looked for where the
/// ground is likeliest to have one: on tops, in passes and hollows, and uphill
/// from them all to the steepest side there is.
#[test]
fn no_gully_leaves_a_wall_in_the_mountains() {
    let t = terrain("Kerbin");
    let (planet, r) = (t.planet(), t.planet().radius_m);
    // Down planes of every steepness, with mountains' depth.
    let up = [0.0, 0.0, 1.0];
    let plane = |wavelength_m: f64, octaves: u32| {
        (0..60_000u64)
            .map(|i| {
                let (p, a, steep) = ([unit(i, 1) * 1e5, unit(i, 2) * 1e5, 7.0], unit(i, 3) * std::f64::consts::TAU, 2.0 * unit(i, 4));
                let slope = [steep * a.cos(), steep * a.sin(), 0.0];
                let cut = |x: f64, y: f64| Detail::new(0.125 * wavelength_m).erode(3, add(p, [x, y, 0.0]), up, slope, 0.0, 3_800.0, octaves, 0.15).0;
                let e = wavelength_m / 128.0;
                let (x, y) = ((cut(e, 0.0) - cut(-e, 0.0)) / (2.0 * e), (cut(0.0, e) - cut(0.0, -e)) / (2.0 * e));
                (x * x + y * y).sqrt()
            })
            .fold(0.0, f64::max)
    };
    // Where such walls once stood, and mountains all over.
    let mut from: Vec<V> = [(15.96179, 17.13039), (38.22480, -5.84467), (10.30569, -175.75039)].iter().map(|&(a, b)| direction(a, b)).collect();
    from.extend(spread(9_000).filter(|d| planet.zones[t.sample(*d, 100.0).zone as usize] == "Mountains"));
    for (wavelength_m, octaves) in [(3_800.0, 1), (1_900.0, 2), (950.0, 3), (475.0, 4), (237.5, 5)] {
        let most = 1.5 * plane(wavelength_m, octaves);
        let work: Vec<Vec<V>> = (0..12).map(|k| from.iter().copied().skip(k).step_by(12).collect()).collect();
        let found: Vec<(f64, V)> = std::thread::scope(|scope| {
            let hands: Vec<_> = work.iter().map(|places| {
                let t = &t;
                scope.spawn(move || {
                    let mut worst = (0.0, [0.0; 3]);
                    for (i, d) in places.iter().enumerate() {
                        let height = |d: V| t.sample(d, 0.125 * wavelength_m).height_m;
                        let side = |d: V| gully_side(t, d, wavelength_m);
                        let start = match i % 3 {
                            0 => *d,
                            1 => climb(r, *d, 1_500.0, i as u64, height).0,
                            _ => climb(r, *d, 1_500.0, i as u64, |d| -height(d)).0,
                        };
                        let (at, steep) = climb(r, start, 900.0, 77 + i as u64, side);
                        if steep > worst.0 {
                            worst = (steep, at);
                        }
                    }
                    worst
                })
            }).collect();
            hands.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let worst = found.into_iter().fold((0.0, [0.0; 3]), |a, b| if b.0 > a.0 { b } else { a });
        let (lat, lon) = (worst.1[2].asin().to_degrees(), worst.1[1].atan2(worst.1[0]).to_degrees());
        println!("{} places, gullies from {wavelength_m} m: the steepest side {:.2} at {lat:.5} {lon:.5}, of {most:.2}", from.len(), worst.0);
        assert!(worst.0 < most, "a gully's side of {:.2} at {lat:.5} {lon:.5}, where a plane's are {:.2} at most", worst.0, most / 1.5);
    }
}

/// The direction `east_m` and `north_m` from a place.
fn beside(t: &Terrain, lat: f64, lon: f64, east_m: f64, north_m: f64) -> V {
    let up = direction(lat, lon);
    let east = normalize([-up[1], up[0], 0.0]);
    normalize(add(up, scale(add(scale(east, east_m), scale(cross(up, east), north_m)), 1.0 / t.planet().radius_m)))
}

/// Stock's other sites stand on whatever ground is at their middle, each
/// building at a height of its own over that. So there must be land, and it
/// must meet every building's foot. The places and feet were measured in a
/// running KSP; metres east, north and up from the middle's ground.
const ISLAND_AIRFIELD: (f64, f64) = (-1.54092, -71.90989);
const COVE: (f64, f64) = (3.74748, -72.21311);
const MAHI_MAHI: (f64, f64) = (-49.80236, -120.76560);

/// The mound the runway and hangars stand on is 18 m high all over, and its
/// sides go down far below: level ground under it neither shows through nor
/// leaves a gap.
#[test]
fn the_island_airfield_has_level_ground() {
    let t = terrain("Kerbin");
    let at = |e: f64, n: f64| t.height(beside(&t, ISLAND_AIRFIELD.0, ISLAND_AIRFIELD.1, e, n));
    let middle = at(0.0, 0.0);
    assert!((middle - 115.0).abs() < 0.05, "its middle is at {middle} m, stock's at 115");
    for e in (-17..=17).map(|i| i as f64 * 50.0) {
        for n in (-8..=22).map(|i| i as f64 * 25.0) {
            assert!((at(e, n) - middle).abs() < 0.05, "{} m at {e} m east, {n} m north, {middle} m in the middle", at(e, n));
        }
    }
}

/// It is an island of hills, with a beach, about as large as stock's; and
/// there is sea all the way round it.
#[test]
fn the_airfields_island_is_one() {
    let t = terrain("Kerbin");
    let at = |e: f64, n: f64| t.height(beside(&t, ISLAND_AIRFIELD.0, ISLAND_AIRFIELD.1, e, n));
    // Everything joined to the airfield over land, in 100 m squares.
    let (mut seen, mut next) = (std::collections::HashSet::from([(0i32, 0i32)]), vec![(0i32, 0i32)]);
    let (mut high, mut beach) = (0.0f64, 0);
    while let Some((i, j)) = next.pop() {
        let h = at(i as f64 * 100.0, j as f64 * 100.0);
        high = high.max(h);
        beach += (h < 6.0) as i32;
        assert!(i.abs().max(j.abs()) < 70, "land goes on {i}, {j} hundred metres away");
        for to in [(i + 1, j), (i - 1, j), (i, j + 1), (i, j - 1)] {
            if !seen.contains(&to) && at(to.0 as f64 * 100.0, to.1 as f64 * 100.0) > 0.0 {
                seen.insert(to);
                next.push(to);
            }
        }
    }
    let km2 = seen.len() as f64 * 0.01;
    println!("the airfield's island: {km2} km2, {high:.0} m high, {beach} squares of beach");
    // Stock's covers 22 km2 and is 1,144 m high.
    assert!((14.0..34.0).contains(&km2), "{km2} km2");
    assert!((700.0..1_500.0).contains(&high), "its hills are {high} m high");
    assert!(beach >= 15, "a beach of only {beach} squares");
    // Between it and the space centre there is water a ship could take.
    let (from, to) = (from_ksc(&t, 0.0, 0.0), beside(&t, ISLAND_AIRFIELD.0, ISLAND_AIRFIELD.1, 0.0, 0.0));
    let sea = (0..=400).filter(|k| t.height(normalize(add(scale(from, 1.0 - *k as f64 / 400.0), scale(to, *k as f64 / 400.0)))) < -10.0).count();
    let km = length(add(from, scale(to, -1.0))) * t.planet().radius_m / 1_000.0;
    assert!(sea as f64 / 400.0 * km > 10.0, "only {:.1} km of sea before it", sea as f64 / 400.0 * km);
}

/// Each building: its middle, how far it reaches, and its floor. Its walls go
/// down 5 m below that.
#[test]
fn coves_and_mahi_mahis_buildings_stand_on_the_ground() {
    let t = terrain("Kerbin");
    let cove = [(-7.0, 143.5, 9.0, 17.5), (-20.5, 162.0, 9.0, 19.5), (-34.5, 180.0, 9.0, 21.2), (-124.0, 50.0, 9.0, 16.1), (-159.0, 83.0, 15.0, 21.9)];
    let mahi_mahi = [(-39.5, -115.5, 9.0, -3.5), (-63.5, -129.5, 9.0, -3.9), (-86.5, -143.0, 9.0, -4.8), (-110.5, 31.5, 15.0, -2.3), (-179.0, -17.0, 9.0, -5.7)];
    for (name, site, buildings) in [("Cove", COVE, cove), ("MahiMahi", MAHI_MAHI, mahi_mahi)] {
        let at = |e: f64, n: f64| t.height(beside(&t, site.0, site.1, e, n));
        let round = |e: f64, n: f64, far: f64| (0..36).map(move |k| (far * (k / 12) as f64 / 2.0, (k as f64 * 30.0).to_radians())).map(move |(f, a)| (e + f * a.cos(), n + f * a.sin()));
        let middle = at(0.0, 0.0);
        // The pad, its legs and the ends of its ramps.
        for (e, n) in round(0.0, 0.0, 45.0) {
            let h = at(e, n);
            assert!(h > 0.0, "{name}: the sea is under its pad, {e:.0} m east, {n:.0} m north");
            assert!((h - middle).abs() < 0.8, "{name}: {h} m under its pad's edge, {middle} m under its middle");
        }
        for (e, n, far, floor) in buildings {
            for (e, n) in round(e, n, far) {
                let over = middle + floor - at(e, n);
                assert!((0.3..2.0).contains(&over), "{name}: the floor {e:.0} m east, {n:.0} m north is {over} m over the ground");
                assert!(at(e, n) > 1.0, "{name}: under water");
            }
        }
    }
}

/// Neither is a lone pad in the sea: each is an island with hills and with sea
/// around it, that a player finds from the air.
#[test]
fn cove_and_mahi_mahi_are_on_islands() {
    let t = terrain("Kerbin");
    for (name, site) in [("Cove", COVE), ("MahiMahi", MAHI_MAHI)] {
        let heights: Vec<f64> = (-50..=50).flat_map(|i| (-50..=50).map(move |j| (i as f64 * 100.0, j as f64 * 100.0))).map(|(e, n)| t.height(beside(&t, site.0, site.1, e, n))).collect();
        let (land, high) = (heights.iter().filter(|h| **h > 0.0).count() as f64 * 0.01, heights.iter().copied().fold(f64::MIN, f64::max));
        println!("{name}: {land} km2 of land, {high:.0} m high");
        assert!((3.0..30.0).contains(&land), "{name}: {land} km2 of land");
        assert!(high > 120.0, "{name}: its highest ground is at {high} m");
    }
}

/// From the sites' level ground the land goes over into the island's own, or
/// down into the water, without a wall. (Up in the hills there may be faces.)
#[test]
fn no_wall_stands_round_the_sites() {
    let t = terrain("Kerbin");
    for (name, site, far) in [("the airfield", ISLAND_AIRFIELD, 1_500.0), ("Cove", COVE, 600.0), ("MahiMahi", MAHI_MAHI, 700.0)] {
        for bearing in (0..120).map(|b| (b as f64 * 3.0).to_radians()) {
            let at = |m: f64| t.height(beside(&t, site.0, site.1, m * bearing.sin(), m * bearing.cos()));
            for m in (0..).map(|k| k as f64 * 6.0).take_while(|m| *m < far && at(*m) < at(0.0) + 80.0) {
                let rise = (at(m + 6.0) - at(m)).abs() / 6.0;
                assert!(rise < 1.3, "{name}: {rise:.1} metres a metre, {m} m out at {:.0} degrees", bearing.to_degrees());
            }
        }
    }
}

/// The airfield's island is the largest of a chain that goes on to the south,
/// as in stock's: metres east and north of the airfield.
const ISLANDS_SOUTH: [(f64, f64); 3] = [(-7_400.0, -8_900.0), (-7_500.0, -18_500.0), (-5_200.0, -25_000.0)];
#[test]
fn three_islands_lie_south_of_the_airfields() {
    let t = terrain("Kerbin");
    let at = |e: f64, n: f64| t.height(beside(&t, ISLAND_AIRFIELD.0, ISLAND_AIRFIELD.1, e, n));
    for (e, n) in ISLANDS_SOUTH {
        assert!(at(e, n) > 200.0, "{} m high {e} m east, {n} m north", at(e, n));
        // Some way out there is water all round it.
        let ringed = (15..45).map(|k| k as f64 * 100.0).any(|far| {
            (0..120).map(|k| (k as f64 * 3.0).to_radians().sin_cos()).all(|(s, c)| at(e + far * s, n + far * c) < 0.0)
        });
        assert!(ringed, "the island {e} m east, {n} m north is joined to other land");
    }
}

/// Stock's runway lies on a mound of pale green, half way between our grass and
/// our woods. The ground that meets it is a mixture of the two: neither dark
/// forest nor bright meadow, from near by or from afar.
#[test]
fn the_woods_are_thin_on_the_airfields_level_ground() {
    let t = terrain("Kerbin");
    for (e, n) in (-8..=8).flat_map(|e| (-8..=8).map(move |n| (e as f64 * 100.0, 175.0 + n as f64 * 45.0))) {
        for spacing in [0.0, 30.0, 300.0] {
            let m = t.sample(beside(&t, ISLAND_AIRFIELD.0, ISLAND_AIRFIELD.1, e, n), spacing).material;
            let woods = m[1] / (m[0] + m[1]);
            assert!((0.3..0.7).contains(&woods), "{woods:.2} of the green is forest {e} m east, {n} m north, at a spacing of {spacing} m");
        }
    }
}

/// Around the three sites: their shores, their hills and the edges of their
/// level ground; and the airfield's lesser islands.
fn round_the_sites() -> impl Iterator<Item = V> {
    let t = terrain("Kerbin");
    let sites = [(ISLAND_AIRFIELD, 5_500.0), (COVE, 3_500.0), (MAHI_MAHI, 3_500.0)].map(|(site, far)| (site, (0.0, 0.0), far));
    let south = ISLANDS_SOUTH.map(|by| (ISLAND_AIRFIELD, by, 3_000.0));
    sites.into_iter().chain(south).flat_map(move |(site, by, far)| {
        let t = t.clone();
        (0..500).map(move |i| {
            let (f, (s, c)) = (far * ((i as f64 + 0.5) / 500.0).sqrt(), (2.399_963 * i as f64).sin_cos());
            beside(&t, site.0, site.1, by.0 + f * c, by.1 + f * s)
        })
    })
}
#[test]
fn the_sites_ground_is_not_torn() {
    no_tears("Kerbin", &round_the_sites().enumerate().map(|(i, d)| (d, i as f64 * 77.0, 2.0, 200)).collect::<Vec<_>>());
}
/// Through each site and 40 km out on either side, farther than what is done
/// for it reaches: there is no step where that ends.
#[test]
fn the_sites_land_ends_without_a_step() {
    let t = terrain("Kerbin");
    let through = |site: (f64, f64)| {
        let middle = beside(&t, site.0, site.1, 0.0, 0.0);
        (0..36).map(move |k| (middle, 5.0 * k as f64, 10.0, 8_000))
    };
    no_tears("Kerbin", &[ISLAND_AIRFIELD, COVE, MAHI_MAHI].into_iter().flat_map(through).collect::<Vec<_>>());
}
#[test]
fn what_is_left_out_of_the_sites_is_owned_up_to() {
    let t = terrain("Kerbin");
    for d in round_the_sites() {
        let fine = t.height(d);
        for spacing in [2.0, 8.0, 20.0, 45.0, 90.0, 180.0, 400.0, 900.0, 2_000.0, 6_000.0] {
            let s = t.sample(d, spacing);
            let off = (s.height_m - fine).abs();
            assert!(off <= s.omitted_m + 1e-6, "{d:?}, spacing {spacing}: {off} m off, {} m left out", s.omitted_m);
        }
    }
}

/// The buttresses of a peak are left out of a coarse sample too. Their share of
/// what it may be off by tells only where little else is left out, or where
/// they stand farthest out: high on steep faces.
#[test]
fn what_is_left_out_of_a_peaks_buttresses_is_owned_up_to() {
    let t = terrain("Kerbin");
    let hands = 8;
    let places: Vec<V> = in_zone("Kerbin", "Mountains", 4_000).into_iter().map(|w| w.0).collect();
    std::thread::scope(|scope| {
        for hand in 0..hands {
            let (t, places) = (&t, &places);
            scope.spawn(move || {
                for (i, d) in places.iter().enumerate().skip(hand).step_by(hands) {
                    let top = climb(t.planet().radius_m, *d, 3_000.0, i as u64, |d| t.sample(d, 400.0).height_m).0;
                    let (a, b) = (normalize([-top[1], top[0], 0.0]), cross(top, normalize([-top[1], top[0], 0.0])));
                    for k in 0..24 {
                        let (f, (s, c)) = (300.0 + 120.0 * k as f64, (2.399_963 * k as f64).sin_cos());
                        let d = normalize(add(top, scale(add(scale(a, c), scale(b, s)), f / t.planet().radius_m)));
                        let fine = t.height(d);
                        for spacing in [45.0, 90.0, 180.0, 400.0] {
                            let m = t.sample(d, spacing);
                            let off = (m.height_m - fine).abs();
                            assert!(off <= m.omitted_m + 1e-6, "{d:?}, spacing {spacing}: {off} m off, {} m left out", m.omitted_m);
                        }
                    }
                }
            });
        }
    });
}

/// Where the ground is looked at too coarsely for its sheets of dark rock and
/// its drifts of snow, it has as much of both as they come to: seen from
/// orbit a range is neither darker nor whiter than the same range near by.
#[test]
fn far_off_a_range_has_as_much_dark_rock_and_snow_as_near_by() {
    let t = terrain("Kerbin");
    // The coarsest that shows all of each, and the finest that shows none:
    // the ground's own shape is nearly the same at both. Not quite: from afar
    // it is less steep, so less of its bare rock is a face, and only faces have
    // dark sheets. In the mountains ribs are dark too, so the sheets are looked
    // for on other faces.
    let share = |places: &[V], spacing: f64, of: fn(&[f32; 8]) -> (f32, f32)| {
        let (some, all) = places.iter().map(|d| of(&t.sample(*d, spacing).material)).fold((0.0, 0.0), |s, x| (s.0 + x.0 as f64, s.1 + x.1 as f64));
        some / all
    };
    let faces: Vec<V> = ["Highlands", "Steppe", "Plains", "Coast"].iter().flat_map(|z| in_zone("Kerbin", z, 20_000)).map(|w| w.0).collect();
    let mountains: Vec<V> = in_zone("Kerbin", "Mountains", 20_000).into_iter().map(|w| w.0).collect();
    let dark = |spacing| share(&faces, spacing, |m| (m[7], m[4] + m[7]));
    let snow = |spacing| share(&mountains, spacing, |m| (m[5], 1.0));
    for (what, near, far) in [("dark rock", dark(362.0), dark(726.0)), ("snow", snow(274.0), snow(551.0))] {
        println!("{what}: {near:.4} of the ground near by, {far:.4} from afar");
        assert!((far / near - 1.0).abs() < 0.3, "{what}: {near:.4} of the ground near by, {far:.4} from afar");
    }
}

/// Where a small moon's own things meet the ground round them, and the middles
/// of whatever is laid out round a point.
#[test]
fn the_small_moons_landforms_are_not_torn() {
    let over = |at: &[(f64, f64)]| at.iter().flat_map(|a| over_the_middle(direction(a.0, a.1))).collect::<Vec<_>>();
    let bowls = |craters: &[Craters], r: f64| craters.iter().flat_map(|c| crater_middles(c, r, 40)).flat_map(over_the_middle).collect::<Vec<_>>();

    let minmus = planets::minmus::minmus();
    let mut walks = bowls(&[planets::minmus::minmus_craters(&minmus)], minmus.radius_m);
    // Horns, the white crater, and a bed's middle.
    walks.extend(over(&[(-11.5, -4.5), (-24.5, 18.5), (-12.0, -90.5), (13.5, -101.0), (20.5, -178.0), (14.0, -46.5), (-37.0, -62.0), (-9.0, -9.0)]));
    for zone in ["Great Flats", "Greater Flats", "Lesser Flats", "Tables", "Ice Horns", "White Crater"] {
        walks.extend(across_the_edge("Minmus", zone, 60));
    }
    no_tears("Minmus", &walks);

    let gilly = planets::gilly::gilly();
    let mut walks = bowls(&[planets::gilly::gilly_craters(&gilly)], gilly.radius_m);
    // The block, both lumps from either side, and the bite.
    walks.extend(over(&[(-6.0, -28.0), (-26.0, -118.0), (26.0, 62.0), (14.0, 84.0), (-14.0, -96.0), (57.0, 10.0), (-57.0, -170.0)]));
    for zone in ["Dust Ponds", "Grooves"] {
        walks.extend(across_the_edge("Gilly", zone, 100));
    }
    no_tears("Gilly", &walks);

    let bop = planets::bop::bop();
    let mut walks = bowls(&planets::bop::bop_craters(&bop), bop.radius_m);
    walks.extend(over(&[(4.6, 92.0), (68.429, 116.990), (68.729, 116.990)]));
    for zone in ["Debris Floors", "Ridges", "Pale Crater"] {
        walks.extend(across_the_edge("Bop", zone, 100));
    }
    no_tears("Bop", &walks);

    let pol = planets::pol::pol();
    let mut walks = bowls(&planets::pol::pol_craters(&pol), pol.radius_m);
    for zone in ["Great Ridges", "Dust Pans", "Thickets"] {
        walks.extend(across_the_edge("Pol", zone, 100));
    }
    no_tears("Pol", &walks);
}

/// How steep the ground is from `d`, over 20 m, the steepest of four ways.
fn steep_over_20_m(t: &Terrain, d: V) -> f64 {
    let east = normalize([-d[1], d[0], 0.0]);
    let north = cross(d, east);
    let here = t.height(d);
    let ways = [east, scale(east, -1.0), north, scale(north, -1.0)];
    ways.iter().map(|w| (t.height(normalize(add(d, scale(*w, 20.0 / t.planet().radius_m)))) - here).abs() / 20.0).fold(0.0, f64::max)
}

/// Minmus's flats were one sea: they lie at one level all the way round it, and
/// a craft can come down nearly anywhere on them.
#[test]
fn minmuss_flats_are_level_and_at_one_height() {
    let t = terrain("Minmus");
    let zone = |d: V| t.planet().zones[t.sample(d, 0.0).zone as usize];
    for name in ["Great Flats", "Greater Flats", "Lesser Flats"] {
        let on: Vec<V> = spread(20_000).filter(|d| zone(*d) == name).collect();
        assert!(!on.is_empty());
        let at_level = on.iter().filter(|d| t.height(**d).abs() < 25.0).count();
        let safe = on.iter().filter(|d| steep_over_20_m(&t, **d) < 0.1).count();
        assert!(at_level * 10 > on.len() * 9, "{at_level} of {} places on the {name} are at their level", on.len());
        assert!(safe * 10 > on.len() * 9, "{safe} of {} places on the {name} can be landed on", on.len());
    }
}

/// However rough a small moon is, some of it is made to land on.
#[test]
fn every_small_moon_has_ground_to_land_on() {
    for (name, ground) in [("Gilly", "Dust Ponds"), ("Bop", "Debris Floors"), ("Pol", "Dust Pans")] {
        let t = terrain(name);
        let on: Vec<V> = spread(30_000).filter(|d| t.planet().zones[t.sample(*d, 0.0).zone as usize] == ground).collect();
        let safe = on.iter().filter(|d| steep_over_20_m(&t, **d) < 0.15).count();
        assert!(safe * 2 > on.len(), "{safe} of {} places in {name}'s {ground} can be landed on", on.len());
    }
}

/// Stock's models stand on this ground. The Kraken's height is fixed, 13 949.7 m
/// with its foot a little lower; the monolith is set on the ground.
#[test]
fn stocks_models_on_the_small_moons_stand_level() {
    for (name, lat, lon) in [("Bop", 68.429, 116.990), ("Minmus", 23.777, 60.047)] {
        let t = terrain(name);
        let steep = steep_over_20_m(&t, direction(lat, lon));
        assert!(steep < 0.1, "{name}'s model stands on ground as steep as {steep:.2}");
    }
    let under = 13_949.7 - terrain("Bop").height(direction(68.429, 116.990));
    assert!((0.0..3.0).contains(&under), "the Kraken stands {under:.1} m over the ground");
}

/// Gilly and Bop were never pulled round: whichever way they are seen, their
/// outline is no circle.
#[test]
fn gilly_and_bop_are_not_balls() {
    for (name, least) in [("Gilly", 0.15), ("Bop", 0.10)] {
        let t = terrain(name);
        let r = t.planet().radius_m;
        for from in spread(40) {
            let a = normalize(cross(from, if from[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }));
            let b = cross(from, a);
            // About its own middle, which need not be the planet's.
            let edge: Vec<(f64, f64)> = (0..180)
                .map(|k| (k as f64 * 2.0).to_radians().sin_cos())
                .map(|(s, c)| {
                    let high = r + t.sample(normalize(add(scale(a, c), scale(b, s))), 500.0).height_m;
                    (high * c, high * s)
                })
                .collect();
            let middle = |of: fn(&(f64, f64)) -> f64| edge.iter().map(of).sum::<f64>() / edge.len() as f64;
            let (x, y) = (middle(|e| e.0), middle(|e| e.1));
            let far = edge.iter().map(|e| (e.0 - x).hypot(e.1 - y));
            let (low, high) = far.fold((f64::MAX, 0.0f64), |(low, high), d| (low.min(d), high.max(d)));
            assert!((high - low) / r > least, "{name} from {from:?} is round to {:.3} of its radius", (high - low) / r);
        }
    }
}

/// Walks of 6 km outward over the ground round a planet's drawn landmarks, out
/// to where each stops being asked about.
fn round_places(places: &[(f64, f64)], reach_deg: f64) -> Vec<(V, f64, f64, usize)> {
    let mut walks = Vec::new();
    for (i, &(lat, lon)) in places.iter().enumerate() {
        for k in 0..24 {
            let (out, bearing) = (reach_deg * (k as f64 + 0.5) / 24.0, (i * 24 + k) as f64 * 2.399_963);
            let d = direction((lat + out * bearing.cos()).clamp(-89.0, 89.0), lon + out * bearing.sin() / lat.to_radians().cos());
            walks.push((d, 90.0 - bearing.to_degrees(), 5.0, 1_200));
        }
    }
    walks
}
/// Eve's belts, its rift, its domes and rings, the crust of its plains, and the edges of its highlands.
#[test]
fn eves_landforms_are_not_torn() {
    for zone in ["Folded Mountains", "Great Rift", "Domes", "Shield Volcano", "Crater", "Lava Plains"] {
        no_tears("Eve", &in_zone("Eve", zone, 300));
        no_tears("Eve", &across_the_edge("Eve", zone, 80));
    }
    no_tears("Eve", &across_the_edge("Eve", "Highlands", 200));
    no_tears("Eve", &round_places(&[(6.0, 2.9), (-20.0, 113.0), (-25.0, -158.5), (-13.0, -34.0), (34.0, -68.0)], 24.0));
    let middles = [(6.0, 2.9), (-25.0, -158.5), (-31.0, -151.5), (19.0, 137.0), (57.0, -165.0), (-56.0, 70.0), (34.0, -68.0), (24.0, -43.0), (49.0, 99.0), (-14.5, 134.5)];
    no_tears("Eve", &middles.iter().flat_map(|a| over_the_middle(direction(a.0, a.1))).collect::<Vec<_>>());
}
/// Laythe's rings, its volcanoes and banks, and the edge of its ice.
#[test]
fn laythes_landforms_are_not_torn() {
    for zone in ["Banks", "Shallows", "Volcanoes", "Peaks", "Shores", "Dunes", "Polar Ice"] {
        no_tears("Laythe", &in_zone("Laythe", zone, 300));
        no_tears("Laythe", &across_the_edge("Laythe", zone, 100));
    }
    no_tears("Laythe", &round_places(&[(35.3, 160.5), (16.2, -65.5), (34.1, 74.2), (-5.0, 157.5), (-25.0, -109.5)], 30.0));
    let middles = [(35.3, 160.5), (16.2, -65.5), (34.1, 74.2), (-5.0, 157.5), (-25.0, -109.5), (-17.6, 172.5), (42.3, 153.8), (47.0, -125.0), (15.6, -65.0), (4.0, 107.5)];
    no_tears("Laythe", &middles.iter().flat_map(|a| over_the_middle(direction(a.0, a.1))).collect::<Vec<_>>());
}
/// The mountain Eve is left from is its highest, and its summit crater has
/// ground to stand on.
#[test]
fn eves_highest_ground_is_olympus() {
    let t = terrain("Eve");
    let olympus = direction(-25.0, -158.5);
    let near = |d: &V| dot(*d, olympus) > (150_000.0 / t.planet().radius_m).cos();
    let highest = |on: bool| spread(150_000).filter(|d| near(d) == on).map(|d| t.height(d)).fold(f64::MIN, f64::max);
    assert!(highest(true) > highest(false), "{} m on Olympus, {} m elsewhere", highest(true), highest(false));
    let level = spread(4_000_000).filter(|d| dot(*d, olympus) > (9_000.0 / t.planet().radius_m).cos()).filter(|d| {
        let e = normalize([-d[1], d[0], 0.0]);
        let step = |a: V, m: f64| t.height(normalize(add(*d, scale(a, m / t.planet().radius_m))));
        let h = t.height(*d);
        [e, scale(e, -1.0), cross(*d, e), scale(cross(*d, e), -1.0)].iter().all(|a| (step(*a, 20.0) - h).abs() < 20.0 * 0.12)
    });
    assert!(level.count() > 0, "nowhere level in the summit crater");
}
/// A lake with an island in the middle of it, and Laythe's great ring: sea
/// inside, land all the way round.
#[test]
fn round_waters_are_shut_in() {
    for (name, lat, lon, inside_m, outside_m) in [("Eve", 6.0, 2.9, 100_000.0, 185_000.0), ("Laythe", 34.1, 74.2, 24_000.0, 85_000.0)] {
        let t = terrain(name);
        let middle = direction(lat, lon);
        let (east, north) = (normalize([-middle[1], middle[0], 0.0]), cross(middle, normalize([-middle[1], middle[0], 0.0])));
        for k in 0..72 {
            let (s, c) = (k as f64 * 5f64).to_radians().sin_cos();
            let out = |m: f64| normalize(add(middle, scale(add(scale(east, s), scale(north, c)), m / t.planet().radius_m)));
            assert!((0..400).any(|i| t.height(out(lerp(inside_m, outside_m, i as f64 / 400.0))) > 0.0), "{name}: open to {} degrees", k * 5);
        }
        assert!(spread(400_000).filter(|d| dot(*d, middle) > (inside_m / t.planet().radius_m).cos()).filter(|d| t.height(*d) < 0.0).count() > 0, "{name}: dry");
    }
    assert!(terrain("Eve").height(direction(6.0, 2.9)) > 0.0, "no island in Eve's round lake");
}
/// Laythe is an ocean: its empty side has no land, and its poles are under
/// level ice that stands a little out of the water.
#[test]
fn laythe_is_an_ocean_with_ice_at_its_poles() {
    let t = terrain("Laythe");
    let empty = direction(9.0, 15.5);
    for d in spread(100_000) {
        let h = t.height(d);
        assert!(dot(d, empty) < 38f64.to_radians().cos() || h < 0.0, "land in Degrasse Sea");
        assert!(d[2].abs() < 87f64.to_radians().sin() || (0.0..30.0).contains(&h), "{h} m at the pole");
    }
    let sea = spread(20_000).filter(|d| t.height(*d) < 0.0).count();
    assert!(sea > 16_000, "{sea} of 20000 places are sea");
}

/// And the ice stands on a shelf: where it ends the bed is not far down, or
/// its edge is a cliff as high as the sea is deep, which a coarse patch draws
/// anywhere within its cell.
#[test]
fn laythes_ice_ends_over_a_shelf() {
    let t = terrain("Laythe");
    let walks = across_the_edge("Laythe", "Polar Ice", 150);
    assert!(!walks.is_empty());
    let mut edges = 0;
    for (middle, bearing, _, _) in walks {
        let east = normalize([-middle[1], middle[0], 0.0]);
        let (s, c) = bearing.to_radians().sin_cos();
        let go = add(scale(east, s), scale(cross(middle, east), c));
        let heights: Vec<f64> = (-300..=300).map(|i| t.height(normalize(add(middle, scale(go, i as f64 * 10.0 / t.planet().radius_m))))).collect();
        for w in heights.windows(11) {
            // On the ice, and in the sea next to it for the next 100 m.
            if w[0] > 0.0 && w[1] < 0.0 {
                edges += 1;
                let deepest = w.iter().fold(0.0f64, |a, h| a.min(*h));
                assert!(deepest > -100.0, "{deepest} m within 100 m of the ice's edge");
            }
        }
    }
    assert!(edges > 50, "{edges} edges");
}

/// Whoever looks for the nearest of places scattered one to a cell must find
/// it wherever it is in its cell: missed, it is a cliff across calm ground.
#[test]
fn a_piece_is_its_middles_and_no_nearer_edge_is_missed() {
    // As loose as a middle may be, and as the recipes have them: only the
    // first often needs a cell beyond the 27.
    let mut elsewhere = 0;
    for within in [(0.0, 1.0), (0.125, 0.75), (0.15, 0.7)] {
        let middle = move |cell: f64, lot: f64| cell + within.0 + within.1 * lot;
        for (i, d) in spread(100_000).enumerate() {
            let p = scale(d, 300.0 + (i % 7) as f64 * 40.0);
            let one = piece(17, p, 1.0, middle);
            // All that could be: from three cells before to three after.
            let base = p.map(|x| x.floor() as i64);
            let mut all = Vec::with_capacity(343);
            for k in 0..343 {
                let c = [k % 7 - 3, k / 7 % 7 - 3, k / 49 - 3];
                let cell: [i64; 3] = std::array::from_fn(|a| base[a] + c[a]);
                let h = hash(17, cell[0], cell[1], cell[2]);
                let off: V = std::array::from_fn(|a| p[a] - middle(cell[a] as f64, (h >> (21 * a) & 0x1f_ffff) as f64 / 2_097_152.0));
                all.push((dot(off, off), off, h, c.iter().any(|a| a.abs() > 1)));
            }
            let own = *all.iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let edge = all.iter().filter(|o| o.1 != own.1).map(|o| ((o.0 - own.0) * 0.5 / length(add(own.1, scale(o.1, -1.0))), o.3)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            assert_eq!(one.hash, own.2, "at {p:?} the nearest middle is {:.3} away, not {:.3}", own.0.sqrt(), length(one.from));
            assert!((one.edge_m - edge.0).abs() < 1e-9, "at {p:?} the nearest edge is {} away, not {}", edge.0, one.edge_m);
            elsewhere += (own.3 || edge.1) as usize;
        }
    }
    assert!(elsewhere > 0, "nothing was asked of the cells beyond the 27");
}
