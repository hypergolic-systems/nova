//! What holds of a cave: that it is joined to the ground, that a lander
//! gets in, and that what is asked about it agrees with what is drawn.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use nova_terrain::math::{add, cross, dot, length, normalize, scale, sub, V};
use nova_terrain::{recipe, Edit, EditShape, PatchKey, PatchMesh, Terrain, BORDER, CELLS, INNER, TEXELS};

const N: usize = CELLS + 1;

fn mun(edits: Vec<Edit>) -> Terrain {
    Terrain::new(recipe::mun(), edits)
}
fn moho(edits: Vec<Edit>) -> Terrain {
    Terrain::new(recipe::by_name("Moho").unwrap(), edits)
}
/// The planets with a volume, each with one.
const CAVES: [(&str, fn(Vec<Edit>) -> Terrain); 2] = [("Mun", mun), ("Moho", moho)];
/// The planets in turn, and what each failed at together.
fn each_cave(check: impl Fn(&str, fn(Vec<Edit>) -> Terrain) + Sync) {
    let failed: Vec<&str> = std::thread::scope(|s| {
        let all: Vec<_> = CAVES.into_iter().map(|(name, on)| (name, s.spawn({ let check = &check; move || check(name, on) }))).collect();
        all.into_iter().filter_map(|(name, h)| h.join().is_err().then_some(name)).collect()
    });
    assert!(failed.is_empty(), "{failed:?}");
}
fn world(m: &PatchMesh, i: u32) -> V {
    std::array::from_fn(|k| m.centre[k] + m.positions[i as usize][k] as f64)
}
/// East, north and up from the middle of the opening, on the ground beside it.
struct Frame {
    up: V,
    east: V,
    north: V,
    r: f64,
}
impl Frame {
    fn new(t: &Terrain) -> Frame {
        let up = t.volumes()[0].opening;
        let east = normalize([-up[1], up[0], 0.0]);
        // The ground beside the opening, not the floor below it.
        let beside = normalize(add(up, scale(east, 1.3 * t.volumes()[0].opening_m / t.planet().radius_m)));
        Frame { up, east, north: cross(up, east), r: t.planet().radius_m + t.height(beside) }
    }
    fn at(&self, p: V) -> V {
        add(scale(self.up, self.r + p[2]), add(scale(self.east, p[0]), scale(self.north, p[1])))
    }
}
/// The finest patches round a volume's opening and beside them, all of one
/// face.
fn finest_round(t: &Terrain, reach_m: f64) -> Vec<PatchKey> {
    let f = Frame::new(t);
    let mut out = BTreeSet::new();
    let n = (reach_m / 20.0) as i32;
    for i in -n..=n {
        for j in -n..=n {
            out.insert(PatchKey::containing(normalize(f.at([i as f64 * 20.0, j as f64 * 20.0, 0.0])), t.planet().max_level));
        }
    }
    out.into_iter().collect()
}
/// The directed edges that no triangle runs the other way along.
fn open_edges<T: Copy + Eq + std::hash::Hash>(triangles: impl Iterator<Item = [T; 3]>) -> Vec<(T, T)> {
    let mut n: HashMap<(T, T), i32> = HashMap::new();
    for [a, b, c] in triangles {
        for (p, q) in [(a, b), (b, c), (c, a)] {
            *n.entry((p, q)).or_default() += 1;
            *n.entry((q, p)).or_default() -= 1;
        }
    }
    n.into_iter().flat_map(|(e, n)| std::iter::repeat_n(e, n.max(0) as usize)).collect()
}

/// Every edge the patches' holes end at is run the other way by one of the
/// volume's, and the volume has no other open edge. Returns how many.
fn check_rim(t: &Terrain) -> usize {
    let keys = finest_round(t, 330.0);
    let have: HashSet<PatchKey> = keys.iter().copied().collect();
    let meshes: Vec<PatchMesh> = std::thread::scope(|s| keys.chunks(keys.len().div_ceil(8)).map(|c| s.spawn(|| c.iter().map(|k| t.patch(*k)).collect::<Vec<_>>())).collect::<Vec<_>>().into_iter().flat_map(|h| h.join().unwrap()).collect());
    // Patches welded by their place on the lattice.
    let mut place: HashMap<(u32, u32), V> = HashMap::new();
    let mut all = Vec::new();
    for (k, m) in keys.iter().zip(&meshes) {
        let id = |v: u32| (k.x * CELLS as u32 + v % N as u32, k.y * CELLS as u32 + v / N as u32);
        for tri in &m.triangles {
            all.push(tri.map(id));
            tri.iter().for_each(|v| {
                place.insert(id(*v), world(m, *v));
            });
        }
        for tri in &m.triangles {
            let [a, b, c] = tri.map(|v| world(m, v));
            assert!(dot(cross(sub(b, a), sub(c, a)), a) > 0.0, "{k:?} is folded over: {:?}", tri.map(|v| (v % N as u32, v / N as u32)));
        }
        if m.triangles.len() < 2 * CELLS * CELLS {
            assert!(t.meets_opening(*k) && t.volumes_under(*k) == [0], "{k:?} has a hole nobody was told of");
        }
    }
    // Not the edge of the patches we took.
    let outer = |a: (u32, u32), b: (u32, u32)| {
        let c = CELLS as u32;
        let level = t.planet().max_level;
        let (x, y) = (a.0.min(b.0), a.1.min(b.1));
        let has = |x: u32, y: u32| have.contains(&PatchKey { face: keys[0].face, level, x, y });
        (a.0 == b.0 && a.0.is_multiple_of(c) && !(has(a.0 / c, y / c) && has(a.0 / c - 1, y / c))) || (a.1 == b.1 && a.1.is_multiple_of(c) && !(has(x / c, a.1 / c) && has(x / c, a.1 / c - 1)))
    };
    let mut hole: Vec<(V, V)> = open_edges(all.into_iter()).into_iter().filter(|(a, b)| !outer(*a, *b)).map(|(a, b)| (place[&a], place[&b])).collect();
    let volume = t.volume_mesh(0);
    // Both are single precision about their centres.
    let tolerance = 4.0 * f32::EPSILON as f64 * (volume.bounds_m + meshes[0].bounds_m) as f64;
    let rim = open_edges(volume.triangles.iter().copied());
    assert_eq!(rim.len(), hole.len(), "as many edges");
    let mut ragged = 0;
    for (a, b) in &rim {
        // It is where the air begins: no staircase of the lattice's.
        let p = world(&volume, *a);
        let off = [-0.7, 0.7].map(|s| (0..8).any(|k| { let (y, x) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos(); let f = Frame::new(t); t.is_opening(normalize(add(p, add(scale(f.east, x * s), scale(f.north, y * s))))) }));
        ragged += !(off[0] || off[1]) as usize;
        let (a, b) = (world(&volume, *a), world(&volume, *b));
        let i = hole.iter().position(|(p, q)| length(sub(*p, b)) <= tolerance && length(sub(*q, a)) <= tolerance);
        hole.swap_remove(i.unwrap_or_else(|| panic!("the volume ends at {a:?}, where the ground does not")));
    }
    assert!(ragged * 10 <= rim.len(), "{ragged} of {} vertices are off the opening's edge", rim.len());
    rim.len()
}

#[test]
fn the_rim_has_no_gap() {
    each_cave(|_, on| assert!(check_rim(&on(vec![])) > 60));
}

#[test]
fn the_skylight_is_the_only_hole_and_is_wide_enough() {
    // Holds the site to what the recipe puts there, whatever that becomes.
    let t = mun(vec![]);
    let f = Frame::new(&t);
    let v = &t.volumes()[0];
    let around = t.sample(normalize(f.at([100.0, 0.0, 0.0])), 0.0);
    assert_eq!(t.planet().zones[around.zone as usize], "Mare");
    assert!(dot(f.up, [1.0, 0.0, 0.0]) > 0.5 && f.up[2].abs() < 0.25, "near the equator, Kerbin in the sky");
    let (mut lowest, mut highest) = (f64::MAX, f64::MIN);
    for i in -60..=60 {
        for j in -60..=60 {
            let (x, y) = (i as f64 * 4.0, j as f64 * 4.0);
            let d = normalize(f.at([x, y, 0.0]));
            let far = (x * x + y * y).sqrt();
            if far < 30.0 {
                assert!(t.is_opening(d), "closed {far} m from its middle");
            }
            if far > v.opening_m {
                assert!(!t.is_opening(d), "open at {x}, {y}");
                let h = t.height(d);
                (lowest, highest) = (lowest.min(h), highest.max(h));
            }
        }
    }
    assert!(highest - lowest < 30.0, "{} m of relief round it", highest - lowest);
}

#[test]
fn a_lander_reaches_the_cave_from_outside() {
    let t = mun(vec![]);
    let f = Frame::new(&t);
    // Places with 5 m clear all round, from 40 m over the plain.
    const STEP: f64 = 5.0;
    let clear = |c: [i32; 3]| t.is_open(f.at(c.map(|c| c as f64 * STEP)), -5.0);
    let start = [0, 0, 8];
    assert!(clear(start));
    let mut seen = HashSet::from([start]);
    let mut next = VecDeque::from([start]);
    while let Some(c) = next.pop_front() {
        for (a, d) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
            let mut to = c;
            to[a] += d;
            // Down the shaft and through the tube, not over the plain.
            let over = to[2] >= -2 && to[0].abs().max(to[1].abs()) > 5;
            if to[2] <= 8 && !over && !seen.contains(&to) && clear(to) {
                seen.insert(to);
                next.push_back(to);
            }
        }
    }
    let inside: Vec<_> = seen.iter().filter(|c| c[2] < -6).collect();
    let span = |a: usize| (inside.iter().map(|c| c[a]).max().unwrap() - inside.iter().map(|c| c[a]).min().unwrap()) as f64 * STEP;
    assert!(span(0).max(span(1)) > 280.0, "only {} by {} m of it is reached", span(0), span(1));
    // Across, a hundred metres in from the skylight on both sides: 5 m more
    // on each side than the places are.
    for x in [-20, 20] {
        let across = inside.iter().filter(|c| c[0] == x).map(|c| c[1]);
        let wide = (across.clone().max().unwrap() - across.min().unwrap()) as f64 * STEP + 10.0;
        assert!(wide >= 40.0, "{wide} m across");
    }
    // Room to stand: 8 m round, less than a metre up and down, 20 m of air.
    let floor = |x: f64, y: f64| (0..160).map(|k| -40.0 - 0.25 * k as f64).find(|z| !t.is_open(f.at([x, y, *z]), 0.0)).unwrap();
    let mut flat = 0;
    for x in (-150..=190).step_by(10) {
        for y in (-40..=40).step_by(10) {
            let (x, y) = (x as f64, y as f64);
            if (x * x + y * y).sqrt() < 45.0 || !(0..5).all(|k| t.is_open(f.at([x, y, -62.0 + 5.0 * k as f64]), -1.0)) {
                continue;
            }
            let z: Vec<f64> = (0..17).map(|k| if k == 0 { floor(x, y) } else { let a = k as f64 * std::f64::consts::FRAC_PI_4; let r = if k > 8 { 8.0 } else { 4.0 }; floor(x + r * a.cos(), y + r * a.sin()) }).collect();
            flat += (z.iter().fold(f64::MIN, |a, b| a.max(*b)) - z.iter().fold(f64::MAX, |a, b| a.min(*b)) < 1.0) as i32;
        }
    }
    assert!(flat >= 5, "{flat} places to stand");
}

/// The mesh against `is_open` and against what the volume says of itself.
fn check_mesh(t: &Terrain, what: &str) {
    let m = t.volume_mesh(0);
    let v = &t.volumes()[0];
    assert_eq!(m.morph, m.positions);
    assert_eq!((m.normals.len(), m.material.len()), (m.positions.len(), m.positions.len()));
    let (mut wrong, mut asked, mut refused, mut longest) = (0, 0, 0, 0f64);
    for tri in m.triangles.iter().step_by(7) {
        let [a, b, c] = tri.map(|i| world(&m, i));
        longest = longest.max(length(sub(a, b))).max(length(sub(b, c))).max(length(sub(c, a)));
        let n = normalize(cross(sub(b, a), sub(c, a)));
        let middle = scale(add(a, add(b, c)), 1.0 / 3.0);
        asked += 1;
        wrong += (!t.is_open(add(middle, scale(n, 1.0)), 0.0) || t.is_open(sub(middle, scale(n, 1.0)), 0.0)) as usize;
        // With the margin a server would allow, never in the rock.
        refused += !t.is_open(add(middle, scale(n, 0.5)), v.margin_m()) as usize;
    }
    let beyond = (0..m.positions.len()).filter(|i| length(sub(world(&m, *i as u32), v.centre)) >= v.half_m).count();
    println!("{what}: {wrong} of {asked} triangles a metre off, {refused} refused, {beyond} vertices beyond, longest edge {longest:.1} m");
    assert_eq!(refused, 0, "{what}: air is taken for rock");
    assert!(wrong * 50 < asked, "{what}: {wrong} of {asked} triangles are a metre off");
    assert_eq!(beyond, 0, "{what}: vertices farther than half_m");
    assert!(longest < 4.0 * v.widest_cell_m(), "{what}: an edge {longest} m long");
    for (n, w) in m.normals.iter().zip(&m.material) {
        assert!((n.iter().map(|c| c * c).sum::<f32>() - 1.0).abs() < 1e-3);
        let sum: f32 = w.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3 && w.iter().all(|w| *w >= 0.0));
    }
}

/// Changes to the ground at the skylight; whether each buries it.
fn at_the_skylight(t: &Terrain) -> Vec<(&'static str, Edit, bool)> {
    let f = Frame::new(t);
    let plain = f.r - t.planet().radius_m;
    let edit = |x: f64, shape| Edit { id: 1, dir: normalize(f.at([x, 0.0, 0.0])), shape };
    vec![
        ("low mound", edit(0.0, EditShape::Mound { radius_m: 80.0, height_m: 30.0 }), false),
        ("mound over its edge", edit(70.0, EditShape::Mound { radius_m: 75.0, height_m: 70.0 }), false),
        ("tall mound", edit(0.0, EditShape::Mound { radius_m: 900.0, height_m: 300.0 }), true),
        ("mountain", edit(0.0, EditShape::Mound { radius_m: 4_000.0, height_m: 1_500.0 }), true),
        ("flatten well up", edit(0.0, EditShape::Flatten { radius_m: 200.0, height_m: plain + 40.0 }), false),
        ("low flatten", edit(0.0, EditShape::Flatten { radius_m: 200.0, height_m: plain + 25.0 }), false),
        ("high flatten", edit(0.0, EditShape::Flatten { radius_m: 300.0, height_m: plain + 200.0 }), true),
        ("flatten over its edge", edit(60.0, EditShape::Flatten { radius_m: 60.0, height_m: plain + 45.0 }), false),
        ("crater", edit(0.0, EditShape::Crater { radius_m: 50.0, depth_m: 25.0 }), false),
        ("crater over its edge", edit(60.0, EditShape::Crater { radius_m: 30.0, depth_m: 20.0 }), false),
    ]
}

#[test]
fn the_mesh_is_the_edge_of_open_space() {
    each_cave(|name, on| check_mesh(&on(vec![]), name));
}

#[test]
fn the_mesh_is_the_edge_of_open_space_on_changed_ground() {
    each_cave(|name, on| {
        for (what, e, _) in at_the_skylight(&on(vec![])) {
            check_mesh(&on(vec![e]), &format!("{name}, {what}"));
        }
    });
}

#[test]
fn the_rim_has_no_gap_on_changed_ground() {
    each_cave(|_, on| {
    let bare = on(vec![]);
    let f = Frame::new(&bare);
    let failed: Vec<String> = at_the_skylight(&bare)
        .into_iter()
        .filter_map(|(what, e, buries)| {
            let t = on(vec![e]);
            let edges = std::panic::catch_unwind(|| check_rim(&t)).map_err(|_| what.to_string());
            match edges {
                Err(e) => Some(e),
                Ok(n) if (n == 0) != buries => Some(format!("{what}: {n} edges to its hole")),
                _ if t.is_opening(f.up) == buries => Some(format!("{what}: is_opening")),
                // Buried, it is ground like any other: nobody is told of an
                // opening, and the height is the hill's.
                _ if buries && finest_round(&bare, 330.0).iter().any(|k| t.meets_opening(*k)) => Some(format!("{what}: told of an opening")),
                _ if buries && t.height(f.up) < bare.height(normalize(f.at([1.3 * bare.volumes()[0].opening_m, 0.0, 0.0]))) + 60.0 => Some(format!("{what}: height {}", t.height(f.up))),
                _ if buries && t.is_open(scale(f.up, t.planet().radius_m + t.height(f.up) - 5.0), 0.0) => Some(format!("{what}: open under the hill")),
                _ => None,
            }
        })
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
    });
}

/// What a level leaves out of the ground round the skylight is counted,
/// across the opening's edge too.
fn check_omitted(t: &Terrain, f: &Frame, what: &str) {
    for i in -40..=40 {
        for j in [-20.0, -3.0, 0.0, 11.0] {
            let d = normalize(f.at([i as f64 * 2.0, j, 0.0]));
            let fine = t.height(d);
            for spacing in [3.0, 6.0, 12.0, 20.0, 30.0, 200.0, 3_000.0] {
                let s = t.sample(d, spacing);
                assert!((s.height_m - fine).abs() <= s.omitted_m + 1e-6, "{what}: {} off, {} left out at {spacing} m", s.height_m - fine, s.omitted_m);
            }
        }
    }
}

#[test]
fn what_is_left_out_of_a_changed_skylight_is_counted() {
    let bare = mun(vec![]);
    let f = Frame::new(&bare);
    for (what, e, _) in at_the_skylight(&bare) {
        check_omitted(&mun(vec![e]), &f, what);
    }
    // From a hill that nearly buries it, the floor is deeper than from the
    // plain: all round the narrowed opening's edge, where the ground of one
    // level is in it and that of another is not.
    let hill = mun(vec![Edit { id: 1, dir: f.up, shape: EditShape::Mound { radius_m: 400.0, height_m: 40.0 } }]);
    let mut crossed = 0;
    for i in 0..4_000 {
        let (y, x) = (i as f64 * 2.4).sin_cos();
        let far = 8.0 + 24.0 * i as f64 / 4_000.0;
        let d = normalize(f.at([x * far, y * far, 0.0]));
        let fine = hill.height(d);
        for spacing in [3.0, 6.0, 12.0, 16.0] {
            let s = hill.sample(d, spacing);
            let off = (s.height_m - fine).abs();
            crossed += (off > 90.0) as usize;
            assert!(off <= s.omitted_m + 1e-6, "{off} off, {} left out at {spacing} m", s.omitted_m);
        }
    }
    assert!(crossed > 0, "no level differs from another");
}

#[test]
fn deep_rock_is_not_open_and_the_sky_is() {
    let t = mun(vec![]);
    let f = Frame::new(&t);
    for (p, open) in [([0.0, 0.0, 30.0], true), ([0.0, 0.0, -30.0], true), ([100.0, 0.0, -45.0], true), ([100.0, 0.0, -8.0], false), ([0.0, 0.0, -90.0], false), ([0.0, 150.0, -45.0], false)] {
        assert_eq!(t.is_open(f.at(p), 0.0), open, "{p:?}");
    }
    // Far from the cave the ground is all that counts, wherever it lies.
    let away = normalize(f.at([5_000.0, 0.0, 0.0]));
    let ground = t.planet().radius_m + t.height(away);
    assert!(t.is_open(scale(away, ground + 1.0), 0.0) && !t.is_open(scale(away, ground - 1.0), 0.0) && !t.is_open(scale(away, ground - 300.0), 0.0));
    assert!(!t.is_open([0.0; 3], 0.0) && !t.is_open(scale(f.up, -100.0), 0.0));
}

/// In the cave is under the plain and in air: under the open skylight too,
/// where there is no ground over it, and under one that was buried.
#[test]
fn in_the_cave_is_not_above_it_and_not_in_the_rock() {
    let hill = Edit { id: 1, dir: mun(vec![]).volumes()[0].opening, shape: EditShape::Mound { radius_m: 300.0, height_m: 200.0 } };
    for (t, what) in [(mun(vec![]), "as it was"), (mun(vec![hill]), "buried")] {
        let f = Frame::new(&mun(vec![]));
        for x in [0.0, 20.0, 90.0] {
            assert!(t.is_in_volume(f.at([x, 0.0, -40.0]), 0.0), "{what}: {x} m along");
            assert!(!t.is_in_volume(f.at([x, 0.0, -100.0]), 1.5), "{what}: under its floor");
            assert!(!t.is_in_volume(f.at([x, 0.0, 300.0]), 1.5), "{what}: in the sky");
        }
        assert!(!t.is_in_volume(f.at([90.0, 0.0, -5.0]), 1.5), "{what}: in its roof");
        assert!(!t.is_in_volume(f.at([2_000.0, 0.0, -0.5]), 1.5), "{what}: just under the plain, far off");
    }
}

#[test]
fn a_volume_is_the_same_on_any_thread() {
    each_cave(|_, on| {
        let here = on(vec![]).volume_mesh(0);
        std::thread::scope(|s| {
            for h in (0..3).map(|_| s.spawn(|| on(vec![]).volume_mesh(0))).collect::<Vec<_>>() {
                assert!(h.join().unwrap() == here);
            }
        });
    });
}

#[test]
fn from_afar_the_opening_is_a_pit() {
    let t = mun(vec![]);
    let f = Frame::new(&t);
    let finest = t.planet().max_level;
    let plain = f.r - t.planet().radius_m;
    for level in [finest - 1, finest - 2, finest - 3] {
        let k = PatchKey::containing(f.up, level);
        let m = t.patch(k);
        assert_eq!(m.triangles.len(), 2 * CELLS * CELLS, "no hole at level {level}");
        let lowest = (0..m.positions.len()).map(|i| length(world(&m, i as u32)) - t.planet().radius_m).fold(f64::MAX, f64::min);
        assert!((-80.0..-40.0).contains(&(lowest - plain)), "{} m deep at level {level}", plain - lowest);
        assert!(t.meets_opening(k));
    }
    let k = PatchKey::containing(f.up, 3);
    assert!(t.patch(k).error_m > 40.0);
    for (name, on) in CAVES {
        let t = on(vec![]);
        check_omitted(&t, &Frame::new(&t), name);
    }
}

#[test]
fn from_afar_a_deep_caves_opening_is_in_shadow() {
    // The ground takes no shadow, so a pit's wall would stand in full sun
    // until the cave with its dark walls takes its place.
    let t = moho(vec![]);
    let v = &t.volumes()[0];
    let near = |p: V| length(sub(normalize(p), v.opening)) * t.planet().radius_m;
    let (mut seen, mut reliefs) = (0, 0);
    for level in (1..t.planet().max_level).rev().take_while(|l| t.spacing(*l) < v.opening_m / 2.0) {
        let k = PatchKey::containing(v.opening, level);
        for x in [k.x - 1, k.x] {
            for y in [k.y - 1, k.y] {
                let k = PatchKey { x, y, ..k };
                let (m, parent) = (t.patch(k), t.patch(k.parent().unwrap()));
                for i in 0..m.positions.len() {
                    let p = world(&m, i as u32);
                    if near(p) < 0.6 * v.opening_m {
                        let (n, up) = (m.normals[i].map(f64::from), normalize(p));
                        let level = length(sub(n, scale(up, dot(n, up))));
                        assert!(level <= 0.25, "{k:?} {i}: a low sun lights {level} of the pit's wall");
                        assert!(m.material[i][nova_terrain::ROCK] > 0.99, "{k:?} {i}: a hole is not dusty");
                        seen += 1;
                    }
                }
                // What is drawn from afar is the relief, laid over it.
                if t.has_relief(k.level) {
                    let step = CELLS as f64 / INNER as f64;
                    for (i, r) in t.relief(k).iter().enumerate() {
                        let cell = |i: usize| (i as f64 + 0.5 - BORDER as f64) * step;
                        if near(k.between(cell(i % TEXELS), cell(i / TEXELS))) < 0.6 * v.opening_m {
                            let lean = r.lean[0].hypot(r.lean[1]);
                            assert!(lean <= 0.26, "{k:?}: a low sun lights {lean} of the relief's wall");
                            assert!(r.rock > 0.99, "{k:?}: a hole is not dusty");
                            reliefs += 1;
                        }
                    }
                }
                // And it turns into its parent's with no jump in the light.
                let (ox, oy) = ((k.x % 2) as usize * CELLS / 2, (k.y % 2) as usize * CELLS / 2);
                for (j, i) in (0..N).step_by(2).flat_map(|j| (0..N).step_by(2).map(move |i| (j, i))) {
                    let (n, own) = (m.morph_normals[j * N + i], parent.normals[(oy + j / 2) * N + ox + i / 2]);
                    assert!(length(sub(n.map(f64::from), own.map(f64::from))) < 1e-3, "{k:?} ({i}, {j})");
                }
            }
        }
    }
    assert!(seen > 0 && reliefs > 0);
}
#[test]
fn digging_into_the_cave_opens_it() {
    let t = mun(vec![]);
    let f = Frame::new(&t);
    let over = normalize(f.at([110.0, 0.0, 0.0]));
    assert!(!t.is_opening(over));
    let dig = Edit { id: 1, dir: over, shape: EditShape::Crater { radius_m: 30.0, depth_m: 40.0 } };
    let before = check_rim(&t);
    let (dug, _) = t.with_edit(dig);
    assert!(dug.edit_touches_volume(&dig, 0) && dug.is_opening(over));
    assert!(check_rim(&dug) > before);
    // Ground raised or dug at the skylight itself, and dug right through.
    for shape in [EditShape::Mound { radius_m: 80.0, height_m: 30.0 }, EditShape::Crater { radius_m: 50.0, depth_m: 25.0 }, EditShape::Crater { radius_m: 120.0, depth_m: 150.0 }] {
        check_rim(&t.with_edit(Edit { id: 2, dir: f.up, shape }).0);
    }
    let away = Edit { id: 1, dir: normalize(f.at([2_000.0, 0.0, 0.0])), shape: EditShape::Crater { radius_m: 40.0, depth_m: 10.0 } };
    assert!(!t.edit_touches_volume(&away, 0));
}

#[test]
fn only_what_is_over_the_cave_is_told_of_it() {
    for (_, on) in CAVES {
        let t = on(vec![]);
        let f = Frame::new(&t);
        for level in 0..=t.planet().max_level {
            let k = PatchKey::containing(f.up, level);
            assert!(t.volumes_under(k) == [0] && t.meets_opening(k));
            let other = PatchKey::containing(scale(f.up, -1.0), level);
            assert!(t.volumes_under(other).is_empty() && !t.meets_opening(other));
        }
    }
    let t = mun(vec![]);
    let f = Frame::new(&t);
    let along = PatchKey::containing(normalize(f.at([150.0, 0.0, 0.0])), t.planet().max_level);
    assert!(t.volumes_under(along) == [0] && !t.meets_opening(along), "over the tube, clear of the skylight");
    assert!(Terrain::new(recipe::kerbin(), vec![]).volumes().is_empty());
}

/// A camera that looks at something on the cave's floor sees it: the way to
/// where it is let go is all open, as far out as it can be, and through the
/// skylight all the way.
#[test]
fn a_camera_stays_in_the_cave_with_what_it_looks_at() {
    let t = mun(vec![]);
    let f = Frame::new(&t);
    const CLEAR: f64 = 0.6;
    let (mut stopped, mut out) = (0, 0);
    for x in [-90.0, -30.0, 0.0, 40.0, 72.0, 140.0] {
        let at = [x, 16.0 * (x / 62.0f64).sin(), 0.0];
        let floor = (0..200).map(|i| -80.0 + 0.25 * i as f64).find(|z| t.is_in_volume(f.at([at[0], at[1], *z]), 0.0)).unwrap();
        let from = f.at([at[0], at[1], floor + 1.0]);
        for i in 0..64 {
            let (heading, pitch) = (i as f64 * 2.4, 0.1 + 1.4 * (i as f64 * 0.618).fract());
            let far = 5.0 + 95.0 * (i as f64 * 0.414).fract();
            let to = f.at([at[0] + far * pitch.cos() * heading.cos(), at[1] + far * pitch.cos() * heading.sin(), floor + 1.0 + far * pitch.sin()]);
            let way = t.open_way(from, to, CLEAR);
            assert!((0.0..=1.0).contains(&way));
            let place = |m: f64| add(from, scale(sub(to, from), m / far));
            let gone = way * far;
            for k in 0..=(gone / 0.2) as usize {
                assert!(t.is_open(place(k as f64 * 0.2), 0.0), "from {x} m, {i}: rock {} m along of {gone}", k as f64 * 0.2);
            }
            if way < 1.0 {
                stopped += 1;
                assert!((0..=6).any(|k| !t.is_open(place(gone + k as f64 * 0.25), -CLEAR)), "from {x} m, {i}: stopped at {gone} in the open");
            } else if t.is_open(to, 0.0) && !t.is_in_volume(to, 0.0) {
                out += 1;
            }
        }
    }
    assert!(stopped > 50 && out > 5, "{stopped} stopped, {out} out through the skylight");
    // On the plain nothing keeps it.
    assert_eq!(t.open_way(f.at([0.0, 200.0, 5.0]), f.at([0.0, 230.0, -20.0]), CLEAR), 1.0);
}

// ---- The Mohole ----

/// Metres in the Mohole's own directions (`planets::mohole`: its x is where
/// `Frame` has north), up from its mouth's middle.
fn mohole(t: &Terrain, p: V) -> V {
    let f = Frame::new(t);
    f.at([-p[1], p[0], p[2]])
}
/// Whether something `clear_m` round gets from `from` to within 10 m of `to`,
/// never nearer to any rock, on a lattice of `step`; or how near it gets.
fn way_through(t: &Terrain, clear_m: f64, step: f64, from: V, to: V) -> Result<(), f64> {
    // Many places say so of themselves; of the others, all that is round
    // them is looked at.
    let round: Vec<V> = (0..60).map(|i| { let z = 1.0 - (i as f64 + 0.5) / 30.0; let (s, c) = (i as f64 * 2.399_963).sin_cos(); let r = (1.0 - z * z).sqrt(); [r * c, r * s, z] }).collect();
    let open = |p: V| if p[2] < -30.0 { t.air_m(mohole(t, p)) > 0.0 } else { t.is_open(mohole(t, p), 0.0) };
    let clear = |at: V| t.air_m(mohole(t, at)) > clear_m || [0.0, 1.0, 0.6].iter().all(|part| round.iter().all(|w| open(add(at, scale(*w, part * clear_m)))));
    let far = |c: [i32; 3]| length(sub(c.map(|c| c as f64 * step), to));
    let start = from.map(|x| (x / step).round() as i32);
    assert!(clear(start.map(|c| c as f64 * step)), "{from:?} is too near the rock");
    let mut seen = HashSet::from([start]);
    // Nearest first, to the decimetre.
    let mut next = std::collections::BTreeSet::from([((10.0 * far(start)) as i64, start)]);
    let mut nearest = f64::MAX;
    while let Some((_, c)) = next.pop_first() {
        nearest = nearest.min(far(c));
        if nearest < 10.0 {
            return Ok(());
        }
        for (a, d) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
            let mut to = c;
            to[a] += d;
            // Down the hole, not over the ground round it.
            let over = to[2] >= 0 && to[0].abs().max(to[1].abs()) as f64 * step > 80.0;
            if to[2] as f64 * step <= 60.0 && !over && seen.insert(to) && clear(to.map(|c| c as f64 * step)) {
                next.insert(((10.0 * far(to)) as i64, to));
            }
        }
    }
    Err(nearest)
}

/// A lander comes down from the sky to the chamber's floor and goes round by
/// the passages: by ways found by something as wide as is said, never by a
/// point.
#[test]
fn a_lander_reaches_the_moholes_floor_and_goes_round_by_its_passages() {
    let t = moho(vec![]);
    let way = |clear_m, step, from, to| way_through(&t, clear_m, step, from, to);
    // The passages, end to end; the first leaves a ledge half way down.
    const SKY: V = [0.0, 0.0, 60.0];
    const LEDGE: V = [48.0, -40.0, -388.0];
    const HALL: V = [180.0, -50.0, -690.0];
    for (what, clear_m, step, from, to) in [
        ("the way down to the floor", 35.0, 5.0, SKY, [40.0, -20.0, -735.0]),
        ("the way down to the ledge", 12.0, 5.0, SKY, LEDGE),
        ("the way round", 12.0, 3.0, LEDGE, HALL),
        ("the way to the room", 12.0, 3.0, [-105.0, -15.0, -755.0], [-282.0, 116.0, -757.0]),
    ] {
        assert_eq!(way(clear_m, step, from, to), Ok(()), "{what} is not {} m wide", 2.0 * clear_m);
    }
}

/// The height of the first rock under a place, over the mouth.
fn floor_under(t: &Terrain, x: f64, y: f64, from: f64) -> f64 {
    let at = |z: f64| mohole(t, [x, y, z]);
    assert!(t.is_open(at(from), 0.0), "{x}, {y}, {from}");
    (0..4_000).map(|k| from - 0.25 * k as f64).find(|z| !t.is_open(at(*z), 0.0)).unwrap()
}

#[test]
fn there_is_room_to_land_in_the_mohole_and_on_its_ledges() {
    let t = moho(vec![]);
    let level = |x: f64, y: f64, from: f64, round: f64| {
        let z: Vec<f64> = (0..17).map(|k| { let (s, c) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos(); let r = if k == 0 { 0.0 } else if k > 8 { round } else { 0.5 * round }; floor_under(&t, x + r * c, y + r * s, from) }).collect();
        z.iter().fold(f64::MIN, |a, b| a.max(*b)) - z.iter().fold(f64::MAX, |a, b| a.min(*b))
    };
    // Eight metres round, and no more up and down than a lander's legs take.
    let mut stand = 0;
    for x in (-100..=180).step_by(20) {
        for y in (-110..=60).step_by(17) {
            let (x, y) = (x as f64, y as f64);
            if (0..8).all(|k| { let (s, c) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos(); (0..3).all(|k| t.is_open(mohole(&t, [x + 12.0 * c, y + 12.0 * s, -745.0 + 12.0 * k as f64]), -1.0)) }) {
                stand += (level(x, y, -745.0, 8.0) < 1.2) as i32;
            }
        }
    }
    assert!(stand >= 15, "{stand} places to stand on its floor");
    for (what, from, below) in [("first", -240.0, -275.0), ("second", -395.0, -430.0)] {
        let some = (0..64).filter(|k| {
            let (s, c) = (*k as f64 * 0.0982).sin_cos();
            let (x, y) = if what == "first" { (58.0 * c, 58.0 * s) } else { (20.0 + 58.0 * c, -12.0 + 58.0 * s) };
            (0..8).all(|k| { let (s, c) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos(); t.is_open(mohole(&t, [x + 6.0 * c, y + 6.0 * s, from]), -1.0) && floor_under(&t, x + 5.0 * c, y + 5.0 * s, from) > below }) && level(x, y, from, 4.0) < 1.5
        }).count();
        assert!(some > 0, "nowhere to stand on the {what} ledge");
    }
}

/// Its walls overhang: from most of what lies round the chamber's middle and
/// on a ledge no sky is over.
#[test]
fn the_moholes_walls_overhang() {
    let t = moho(vec![]);
    let roofed = |x: f64, y: f64, z: f64| (0..200).any(|k| !t.is_open(mohole(&t, [x, y, z + 5.0 * k as f64]), 0.0));
    let round = |r: f64, z: f64| (0..24).filter(|k| { let (s, c) = (*k as f64 * 0.2618).sin_cos(); roofed(r * c, r * s, z) }).count();
    assert!(round(60.0, -245.0) > 20 && !roofed(0.0, 0.0, -200.0));
    assert!(round(110.0, -730.0) > 20);
}

/// It glows where the rock is hot and near there, and is dark by the mouth;
/// no other ground says anything of it.
#[test]
fn only_a_hot_volume_glows() {
    for (name, on) in CAVES {
        let t = on(vec![]);
        let m = t.volume_mesh(0);
        assert!(t.patch(PatchKey::containing(t.volumes()[0].opening, t.planet().max_level)).glow.is_empty());
        if name == "Mun" {
            assert!(m.glow.is_empty());
            continue;
        }
        assert_eq!(m.glow.len(), m.positions.len());
        assert!(m.glow.iter().flatten().all(|g| (0.0..=1.0).contains(g)));
        let up = t.volumes()[0].opening;
        let mouth = Frame::new(&t).r;
        let (mut deep, mut hot) = (0, 0);
        for (i, [heat, light]) in m.glow.iter().enumerate() {
            let z = dot(world(&m, i as u32), up) - mouth;
            if z > -200.0 {
                assert!(*heat == 0.0 && *light < 0.05, "{heat} hot, {light} lit at {z} m");
            }
            if z < -600.0 {
                deep += 1;
                hot += (*heat > 0.3) as usize;
            }
        }
        assert!(hot * 50 > deep && hot * 4 < deep, "{hot} of {deep} vertices of the chamber are hot");
    }
}
