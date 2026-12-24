//! What holds of Kerbin's lava: where it runs, the ground it made, and what
//! is drawn of it.

use nova_terrain::lava::{Age, Node, Stream};
use nova_terrain::math::{cross, dot, length, lerp, noise, smoothstep, Detail, V};
use nova_terrain::{recipe, Edit, EditShape, Lava, Planet, PatchKey, PatchMesh, Side, Terrain, CELLS};

const N: usize = CELLS + 1;

fn kerbin() -> Terrain {
    Terrain::new(recipe::kerbin(), Vec::new())
}
/// The ground as it was before the lava.
fn before(t: &Terrain, dir: V, spacing_m: f64) -> f64 {
    let p = t.planet();
    (p.surface)(p, dir, &mut Detail::new(spacing_m.max(t.spacing(p.max_level)))).height_m
}
fn live(l: &Lava) -> impl Iterator<Item = &Stream> {
    l.streams().iter().filter(|s| s.age == Age::Live)
}
fn between(a: &Node, b: &Node, t: f64) -> [f64; 2] {
    std::array::from_fn(|k| a.at[k] + (b.at[k] - a.at[k]) * t)
}
/// Which way is right of the flow from `a` to `b`.
fn right(a: &Node, b: &Node) -> [f64; 2] {
    let d = [b.at[0] - a.at[0], b.at[1] - a.at[1]];
    let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
    [d[1] / l, -d[0] / l]
}
/// Places across every `every`th piece of the live streams, `step_m` apart
/// and out to `far_m` past the lava's edge either way: each walk is a line of
/// places.
fn across(l: &Lava, every: usize, step_m: f64, far_m: f64) -> Vec<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    for s in live(l) {
        for w in s.nodes.windows(2).step_by(every) {
            let (m, r) = (between(&w[0], &w[1], 0.37), right(&w[0], &w[1]));
            let n = ((1.3 * w[0].wide_m + far_m) / step_m) as i32;
            out.push((-n..=n).map(|k| std::array::from_fn(|c| m[c] + r[c] * k as f64 * step_m)).collect());
        }
    }
    out
}

#[test]
fn lava_never_climbs_and_reaches_the_sea() {
    let t = kerbin();
    let l = t.lava().unwrap();
    for s in live(l) {
        for w in s.nodes.windows(2) {
            assert!(w[1].level_m <= w[0].level_m, "lava rises from {} to {} m", w[0].level_m, w[1].level_m);
            assert!(w[1].along_m > w[0].along_m && w[1].travel_s > w[0].travel_s || s.nodes.len() == 2);
        }
        let end = s.nodes.last().unwrap();
        assert!(!s.to_sea || end.level_m < 0.0, "it ends {} m above the sea", end.level_m);
        // Out of the lake or another stream, whose level it starts at; and
        // one that does not end in the sea ends in another.
        let start = l.at(l.direction(s.nodes[0].at), 0.0).unwrap();
        assert!((start.surface_m - s.nodes[0].level_m).abs() < 5.0, "it starts {} m from the level of what feeds it", start.surface_m - s.nodes[0].level_m);
        let joins = |p: &Node| live(l).any(|o| !std::ptr::eq(o, s) && o.nodes.iter().any(|n| length([n.at[0] - p.at[0], n.at[1] - p.at[1], 0.0]) < 1.0 + n.wide_m));
        assert!(s.to_sea || joins(end), "a stream ends nowhere");
    }
    assert!(live(l).any(|s| s.to_sea));
    // Where one does the sea was already: a delta is built out from the
    // shore, not dug inland.
    for s in live(l).filter(|s| s.to_sea) {
        let from = s.nodes[0].at;
        let far = |d: &Stream| length([d.nodes[0].at[0] - from[0], d.nodes[0].at[1] - from[1], 0.0]);
        let delta = l.streams().iter().filter(|d| d.age == Age::Delta).min_by(|a, b| far(a).total_cmp(&far(b))).expect("a delta");
        let sea = before(&t, l.direction(delta.nodes[1].at), 0.0);
        assert!(sea < 0.0, "a delta on ground {sea} m high");
        let sea = before(&t, l.direction(s.nodes.last().unwrap().at), 0.0);
        assert!(sea < 0.0, "a stream into the sea ends on ground {sea} m high");
    }
}

/// Everywhere on it the lava's surface falls the way it flows, and is all but
/// level across.
#[test]
fn lava_is_level_across_and_falls_along() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let (mut n, mut tilted, mut worst) = (0, 0, (0f64, [0.0; 2]));
    for p in across(l, 1, 6.0, 0.0).into_iter().flatten() {
        let dir = l.direction(p);
        let Some(m) = l.at(dir, 0.0).filter(|m| m.edge_m > 2.0) else { continue };
        let beside: V = nova_terrain::math::cross(dir, m.flow);
        let slope = |way: V| {
            let on = |k: f64| l.at(nova_terrain::math::normalize(std::array::from_fn(|c| dir[c] + k * way[c] / t.planet().radius_m)), 0.0);
            Some((on(1.0)?.surface_m - on(-1.0)?.surface_m) * 0.5)
        };
        let (Some(down), Some(over)) = (slope(m.flow), slope(beside)) else { continue };
        assert!(down < 0.12, "it climbs {down} along its flow at {p:?}");
        n += 1;
        tilted += (over.abs() > 0.2) as usize;
        if over.abs() > worst.0 {
            worst = (over.abs(), p);
        }
    }
    assert!(worst.0 < 1.2, "tilted {} across its flow at {:?}", worst.0, worst.1);
    assert!(tilted * 50 < n, "tilted at {tilted} of {n} places");
}

/// A patch's error speaks of the lava where there is some, at least by what
/// the lava does there, and nowhere else.
#[test]
fn a_patch_is_charged_only_for_lava_that_reaches_it() {
    let t = &kerbin();
    // The same planet by another name has none.
    let bare = &Terrain::new(Planet { name: "Bare", ..recipe::kerbin() }, Vec::new());
    let l = t.lava().unwrap();
    assert!(bare.lava().is_none());
    let r = t.planet().radius_m;
    for level in [8, 9, 10, 11] {
        let spacing = t.spacing(level);
        // How much the lava changes the ground by, at most, in each patch it
        // is known to be in.
        let mut most = std::collections::BTreeMap::new();
        for p in across(l, 3, 11.0, 180.0).into_iter().flatten() {
            let dir = l.direction(p);
            let by = (t.height(dir) - before(t, dir, 0.0)).abs();
            let m = most.entry(PatchKey::containing(dir, level)).or_insert(0f64);
            *m = m.max(by);
        }
        let mut keys: Vec<PatchKey> = Vec::new();
        let far = (l.reach_m() / (0.4 * spacing * CELLS as f64)) as i32 + 1;
        for (i, j) in (-far..=far).flat_map(|i| (-far..=far).map(move |j| (i, j))) {
            keys.push(PatchKey::containing(l.direction([i as f64, j as f64].map(|k| k * 0.4 * spacing * CELLS as f64)), level));
        }
        keys.sort_unstable();
        keys.dedup();
        let made = std::sync::Mutex::new(Vec::new());
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    while let Some(&k) = keys.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let (a, b) = (t.patch(k), bare.patch(k));
                        made.lock().unwrap().push((k, a.positions == b.positions, a.error_m as f64, b.error_m as f64));
                    }
                });
            }
        });
        let made = made.into_inner().unwrap();
        let shown = Detail::new(spacing).shown(90.0);
        let (mut same, mut with, mut without) = (0, 0.0, 0.0);
        for (k, unchanged, error, was) in made {
            // Farther from every stream than any of it reaches.
            let clear = l.streams().iter().flat_map(|s| &s.nodes).all(|n| k.distance(l.direction(n.at), 0) * r > 2.0 * n.sheet_m.max(n.wide_m) + 250.0);
            assert!(!clear || error == was, "{k:?}: no lava near, and its error went from {was} to {error} m");
            if let Some(by) = most.get(&k) {
                assert!(error + 0.01 >= (1.0 - shown) * by, "{k:?}: lava moves the ground {by} m, its error says {error}");
            }
            if unchanged {
                (same, with, without) = (same + 1, with + error, without + was);
            }
        }
        println!("level {level}: {same} patches unchanged, mean error {:.1} m, {:.1} without lava", with / same as f64, without / same as f64);
    }
}

/// Above the ground that was there, lava stands only where it had to rise to
/// get over what lies downstream.
#[test]
fn lava_stands_no_higher_than_the_lip_that_holds_it() {
    let t = kerbin();
    let l = t.lava().unwrap();
    for s in live(l).filter(|s| s.nodes.len() > 60) {
        let mut lip = f64::MIN;
        for n in s.nodes.iter().rev() {
            // The lava's own thickness, and a step of the course either way.
            lip = lip.max(before(&t, l.direction(n.at), 0.0));
            // One that leaves another keeps its level till it is clear of it,
            // and comes down from there.
            let start = &s.nodes[0];
            let comes_down = start.level_m - 0.2 * (n.along_m - start.along_m - 90.0).max(0.0);
            assert!(n.level_m < (lip.max(0.0) + 12.0).max(comes_down), "{} m, over a lip of {lip} m, {} m along", n.level_m, n.along_m);
        }
    }
}

#[test]
fn lava_lies_within_its_banks() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let mut seen = 0;
    for walk in across(l, 1, 1.5, 12.0) {
        for p in walk {
            let dir = l.direction(p);
            let Some(m) = l.at(dir, 0.0) else { continue };
            let h = t.height(dir);
            if m.edge_m >= 0.0 {
                // It is solid for now, and stands on a floor.
                assert_eq!(h, m.surface_m, "the ground is not at the lava's level at {p:?}");
                assert!(m.depth_m >= 0.0);
            } else if m.surface_m > 0.5 && m.edge_m > -4.0 {
                assert!(h > m.surface_m - 0.02, "lava at {} m beside ground at {h} m, {} m from its edge at {p:?}", m.surface_m, -m.edge_m);
            }
            seen += 1;
        }
    }
    assert!(seen > 0);
}

/// Both sides of the edge its channel is deeper than nothing within, and it
/// moves as lava does: fastest in the middle, slower and crusted at the banks,
/// but never still there: what is drawn is torn where still lava meets moving.
#[test]
fn lava_flows_down_its_channel() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let mut beside = 0;
    for s in live(l) {
        for w in s.nodes.windows(2) {
            let (m, r) = (between(&w[0], &w[1], 0.5), right(&w[0], &w[1]));
            let mid = l.at(l.direction(m), 0.0).unwrap();
            assert!(mid.edge_m > 0.0 && mid.depth_m > 0.0 && mid.speed_m_s > 0.0);
            assert!((0.0..=1.0).contains(&mid.crust) && (length(mid.flow) - 1.0).abs() < 1e-9);
            assert!(dot(mid.flow, l.direction(m)).abs() < 1e-9, "it flows into the ground");
            // Down its stream, and so down.
            let far = length([w[1].at[0] - w[0].at[0], w[1].at[1] - w[0].at[1], 0.0]) * 0.4;
            let on = |t: f64| l.direction(between(&w[0], &w[1], t));
            let way: V = std::array::from_fn(|c| (on(0.7)[c] - on(0.3)[c]) * t.planet().radius_m / far);
            assert!(dot(mid.flow, way) > 0.5, "it flows {:?} where its stream goes {way:?}, {} m along", mid.flow, mid.along_m);
            for side in [-1.0, 1.0] {
                // Out to its edge, wherever that is.
                let at = |x: f64| l.at(l.direction(std::array::from_fn(|c| m[c] + side * r[c] * x)), 0.0);
                let Some(edge) = (1..1_000).map(|k| at(k as f64)).find(|m| m.is_none_or(|m| m.edge_m < 1.0)).flatten() else { continue };
                assert!(edge.speed_m_s <= mid.speed_m_s && edge.crust >= mid.crust - 0.05, "{edge:?} at the edge of {mid:?}");
                // By a third or so (65 % is left), a joining stream's part in it
                // aside.
                if (edge.along_m - mid.along_m).abs() < 30.0 {
                    beside += 1;
                    assert!(edge.speed_m_s > 0.5 * mid.speed_m_s && edge.speed_m_s < 0.9 * mid.speed_m_s, "{edge:?} at the edge of {mid:?}");
                }
            }
        }
        // Slower and blacker down each stream that leaves the volcano.
        if s.nodes.len() > 60 {
            assert!(s.nodes.last().unwrap().crust > s.nodes[0].crust - 0.2);
        }
    }
}

/// Along lines over the flow, no figure leaps: a step that is more than a
/// slope is halved until it is less, or is a tear.
#[test]
fn nothing_about_the_flow_is_torn() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let mut walks = across(l, 4, 2.0, 420.0);
    // And down the sheets of the cooled ones, off their middle lines.
    for s in l.streams().iter().filter(|s| s.age != Age::Live) {
        for off in [-0.8, 0.1, 0.9] {
            walks.push(s.nodes.windows(2).flat_map(|w| (0..30).map(|k| { let (m, r) = (between(&w[0], &w[1], k as f64 / 30.0), right(&w[0], &w[1])); std::array::from_fn(|c| m[c] + off * w[0].sheet_m * r[c]) }).collect::<Vec<_>>()).collect());
        }
    }
    // Beside the middle line of every one, live and dead, where its channel
    // and its banks are; and a little past its end.
    for s in l.streams() {
        for off in [-14.0, -9.0, -5.0, -3.0, 0.0, 3.0, 5.0, 9.0, 14.0] {
            walks.push(s.nodes.windows(2).flat_map(|w| (0..40).map(|k| { let (m, r) = (between(&w[0], &w[1], k as f64 / 30.0), right(&w[0], &w[1])); std::array::from_fn(|c| m[c] + off * r[c]) }).collect::<Vec<_>>()).collect());
        }
    }
    let ground = |p: [f64; 2]| Some(t.height(l.direction(p)));
    let lava = |f: fn(&nova_terrain::Molten) -> f64| move |p: [f64; 2]| l.at(l.direction(p), 0.0).filter(|m| m.edge_m > 0.0).map(|m| f(&m));
    let (surface, along, travel, side, crust, speed) = (lava(|m| m.surface_m), lava(|m| m.along_m), lava(|m| m.travel_s), lava(|m| m.across_m), lava(|m| m.crust * 20.0), lava(|m| m.speed_m_s * 5.0));
    let of: [(&str, &(dyn Fn([f64; 2]) -> Option<f64> + Sync)); 7] = [("ground", &ground), ("surface", &surface), ("along", &along), ("travel", &travel), ("across", &side), ("crust", &crust), ("speed", &speed)];
    std::thread::scope(|s| {
        for (name, of) in of {
            let walks = &walks;
            s.spawn(move || {
                for w in walks.iter().flat_map(|w| w.windows(2)) {
                    let (mut a, mut b) = (w[0], w[1]);
                    let (Some(mut fa), Some(mut fb)) = (of(a), of(b)) else { continue };
                    for _ in 0..22 {
                        if (fb - fa).abs() < 0.05 {
                            break;
                        }
                        let m = std::array::from_fn(|c| 0.5 * (a[c] + b[c]));
                        let Some(fm) = of(m) else { break };
                        if (fm - fa).abs() > (fb - fm).abs() { (b, fb) = (m, fm) } else { (a, fa) = (m, fm) }
                    }
                    let apart = length([a[0] - b[0], a[1] - b[1], 0.0]);
                    assert!((fb - fa).abs() < 0.05 || apart > 1e-4, "{name} leaps by {} at {a:?}", fb - fa);
                }
            });
        }
    });
}

/// Patterns are carried by these two: neither is stretched much.
#[test]
fn distance_along_is_distance() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let (mut n, mut bad) = (0, 0);
    for s in live(l).filter(|s| s.nodes.len() > 2) {
        for w in s.nodes.windows(2) {
            let [a, b] = [0.3, 0.7].map(|k| l.at(l.direction(between(&w[0], &w[1], k)), 0.0).unwrap());
            let far = 0.4 * length([w[1].at[0] - w[0].at[0], w[1].at[1] - w[0].at[1], 0.0]);
            n += 1;
            bad += !(0.6..1.6).contains(&((b.along_m - a.along_m) / far)) as usize;
            assert!(b.along_m > a.along_m && b.travel_s >= a.travel_s);
        }
    }
    assert!(bad * 20 < n, "stretched at {bad} of {n} places");
}

#[test]
fn what_a_spacing_leaves_out_is_bounded() {
    let t = kerbin();
    let l = t.lava().unwrap();
    for p in across(l, 4, 9.0, 300.0).into_iter().flatten() {
        let dir = l.direction(p);
        let fine = t.height(dir);
        for spacing in [4.0, 9.0, 20.0, 30.0, 45.0, 150.0, 1_200.0] {
            let s = t.sample(dir, spacing);
            assert!((s.height_m - fine).abs() <= s.omitted_m + 1e-6, "{} m off at {p:?} at {spacing} m, said {}", s.height_m - fine, s.omitted_m);
        }
    }
}

#[test]
fn ground_out_of_reach_is_as_it_was() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let r = t.planet().radius_m;
    let same = |dir: V| {
        for spacing in [0.0, 300.0] {
            let s = t.sample(dir, spacing);
            assert_eq!(s.height_m.to_bits(), before(&t, dir, spacing).to_bits());
            let p = t.planet();
            let was = (p.surface)(p, dir, &mut Detail::new(spacing.max(t.spacing(p.max_level))));
            let sum: f32 = was.material.iter().sum();
            assert_eq!((s.material, s.zone), (was.material.map(|w| w / sum), was.zone));
        }
    };
    for i in 0..600 {
        let a = i as f64 * 2.399_963;
        // A ring just past its reach, and all of the planet.
        let k = l.reach_m() * (1.0 + 0.001 * i as f64);
        same(l.direction([k * a.cos(), k * a.sin()]));
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / 600.0;
        let d = [(1.0 - z * z).sqrt() * a.cos(), (1.0 - z * z).sqrt() * a.sin(), z];
        if length([d[0] - l.centre()[0], d[1] - l.centre()[1], d[2] - l.centre()[2]]) * r > l.reach_m() {
            same(d);
        }
    }
    // The island between the flows, too.
    let widest = 2.0;
    let mut n = 0;
    for i in 0..4_000 {
        let p = [noise(7, [i as f64 * 0.71, 0.3, 0.5]) * 9_000.0, noise(8, [i as f64 * 0.71, 0.3, 0.5]) * 9_000.0];
        let near = l.streams().iter().flat_map(|s| s.nodes.iter()).any(|q| length([q.at[0] - p[0], q.at[1] - p[1], 0.0]) < widest * q.sheet_m.max(q.wide_m) + 250.0);
        if !near {
            same(l.direction(p));
            n += 1;
        }
    }
    assert!(n > 0);
}

fn world(m: &PatchMesh, i: usize) -> [f64; 3] {
    std::array::from_fn(|k| m.centre[k] + m.positions[i][k] as f64)
}

/// Patches on the flow, of every level that shows it.
fn patches(t: &Terrain) -> Vec<PatchKey> {
    let l = t.lava().unwrap();
    let mut keys: Vec<PatchKey> = Vec::new();
    for level in [3, 7, 9, 10, 11, 12, 13, t.planet().max_level] {
        for s in live(l) {
            for n in [0, s.nodes.len() / 3, s.nodes.len() - 1] {
                keys.push(PatchKey::containing(l.direction(s.nodes[n].at), level));
            }
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

#[test]
fn patches_of_the_flow_keep_the_rules_of_a_mesh() {
    let t = &kerbin();
    let keys = patches(t);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(&k) = keys.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (m, up, lava) = (t.patch(k), t.patch(k.parent().unwrap()), t.patch_lava(k));
                    let above = t.patch_lava(k.parent().unwrap());
                    let near = |a: V, b: V, m: &PatchMesh| length([a[0] - b[0], a[1] - b[1], a[2] - b[2]]) <= 8.0 * f32::EPSILON as f64 * m.bounds_m as f64;
                    // No seam: the far side of the patch before is this one's
                    // near side (on one face).
                    let b = k.neighbour(Side::XPlus);
                    if b.face == k.face {
                        let (other, others) = (t.patch(b), t.patch_lava(b));
                        for j in 0..N {
                            assert!(near(world(&m, j * N + CELLS), world(&other, j * N), &up), "{k:?}: a seam");
                            if let (Some(a), Some(b)) = (&lava, &others) {
                                assert_eq!(a[j * N + CELLS], b[j * N], "{k:?}: lava has a seam");
                            }
                        }
                    }
                    let (ox, oy) = ((k.x % 2) as usize * CELLS / 2, (k.y % 2) as usize * CELLS / 2);
                    for j in 0..N {
                        for i in 0..N {
                            let v = j * N + i;
                            let fine = t.height(k.direction(i as i64, j as i64));
                            assert!((length(world(&m, v)) - t.planet().radius_m - fine).abs() <= m.error_m as f64 + 0.01, "{k:?}: past its bound");
                            if i % 2 == 0 && j % 2 == 0 {
                                let p = (oy + j / 2) * N + ox + i / 2;
                                assert!(near(std::array::from_fn(|c| m.centre[c] + m.morph[v][c] as f64), world(&up, p), &up), "{k:?}: off its parent");
                                if let (Some(own), Some(above)) = (&lava, &above) {
                                    assert_eq!((own[v].parents_edge_m, own[v].parents_share), (above[p].edge_m, above[p].share), "{k:?}: its lava is not its parent's");
                                }
                            }
                        }
                    }
                }
            });
        }
    });
}

/// From any distance the flow is a line with no gaps, and as bright as the
/// width it really has.
#[test]
fn lava_is_drawn_at_every_level() {
    let t = kerbin();
    let l = t.lava().unwrap();
    for level in 4..=t.planet().max_level {
        let spacing = t.spacing(level);
        for s in live(l) {
            for n in s.nodes.iter().step_by(5) {
                let dir = l.direction(n.at);
                let k = PatchKey::containing(dir, level);
                let lava = t.patch_lava(k).unwrap_or_else(|| panic!("no lava on {k:?}"));
                let far = |v: usize| { let d = k.direction((v % N) as i64, (v / N) as i64); length([d[0] - dir[0], d[1] - dir[1], d[2] - dir[2]]) };
                let nearest = (0..N * N).min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap();
                assert!(lava[nearest].edge_m > 0.0, "a gap at {:?} on {k:?}", n.at);
                let m = l.at(dir, spacing).unwrap();
                assert!(m.share > 0.0 && m.share <= 1.0);
                assert!(m.share == 1.0 || m.share * 0.75 * spacing < 1.6 * LAKE_LIKE_M, "too bright");
            }
        }
    }
}
/// No live stream is wider than the lake.
const LAKE_LIKE_M: f64 = 400.0;

/// Coarse ground does not stand across the lava, whose light from afar is
/// then drawn along its middle: not by more than that is drawn nearer the eye
/// for (LavaFar.cginc), from as near as such ground is seen.
#[test]
fn coarse_ground_leaves_the_lava_its_way() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let r = t.planet().radius_m;
    for level in 7..=t.planet().max_level {
        let side = PatchKey::side(level) * r;
        let mut made = std::collections::BTreeMap::new();
        for n in live(l).flat_map(|s| &s.nodes) {
            let dir = l.direction(n.at);
            let k = PatchKey::containing(dir, level);
            let m = made.entry(k).or_insert_with(|| t.patch(k));
            // Where the way up through the node meets the mesh.
            let up = m.triangles.iter().find_map(|v| {
                let [a, b, c] = v.map(|i| world(m, i as usize));
                let shares = [dot(dir, cross(b, c)), dot(dir, cross(c, a)), dot(dir, cross(a, b))];
                let sum: f64 = shares.iter().sum();
                (sum != 0.0 && shares.iter().all(|s| s / sum >= -1e-9)).then(|| dot(a, cross(b, c)) / sum)
            });
            // PatchTree.ReachOf: rough ground gives way to finer farther off,
            // to 0.6 of its parent's reach, which is 1.7 sides or more. Nearer
            // than 1200 m (LavaLook.cginc) the lava is drawn on the ground.
            let seen_from = (m.error_m as f64 / 0.012).clamp(1.7 * side, 0.6 * 1.7 * 2.0 * side).max(1_200.0);
            let nearer = seen_from * lerp(0.006, 0.015, smoothstep(2_500.0, 6_000.0, seen_from));
            let over = up.unwrap_or_else(|| panic!("no ground at {:?} on {k:?}", n.at)) - r - n.level_m;
            assert!(over < nearer, "level {level}: the ground is {over:.0} m over the lava {:.0} m down its stream, which is seen through {nearer:.0} m", n.along_m);
        }
    }
}

/// Every triangle with lava on it has what flows there at all its corners.
#[test]
fn no_triangle_of_lava_lacks_a_corner() {
    let t = kerbin();
    for k in patches(&t) {
        let Some(lava) = t.patch_lava(k) else { continue };
        for tri in &t.patch(k).triangles {
            let v = tri.map(|i| lava[i as usize]);
            if v.iter().any(|v| v.is_lava()) {
                assert!(v.iter().all(|v| v.flow != [0.0; 3]), "{k:?}: {v:?}");
            }
        }
    }
}

/// Where an edit has dug the lava away or buried it none is drawn, on a
/// patch or its parent's shape; past the edit's reach nothing is changed.
#[test]
fn no_lava_where_an_edit_moved_the_ground() {
    let bare = kerbin();
    let l = bare.lava().unwrap();
    let main = live(l).max_by_key(|s| s.nodes.len()).unwrap();
    let n = main.nodes[main.nodes.len() / 2];
    let dir = l.direction(n.at);
    for shape in [
        EditShape::Crater { radius_m: 60.0, depth_m: 12.0 },
        EditShape::Mound { radius_m: 80.0, height_m: 15.0 },
        EditShape::Flatten { radius_m: 70.0, height_m: n.level_m - 6.0 },
    ] {
        let edit = Edit { id: 1, dir, shape };
        let t = Terrain::new(recipe::kerbin(), vec![edit]);
        let r = t.planet().radius_m;
        let mut gone = 0;
        for level in 11..=t.planet().max_level {
            let k = PatchKey::containing(dir, level);
            for k in [k].into_iter().chain(Side::ALL.map(|s| k.neighbour(s))) {
                let (Some(was), now) = (bare.patch_lava(k), t.patch_lava(k)) else { continue };
                for (i, was) in was.iter().enumerate() {
                    let at = k.direction((i % N) as i64, (i / N) as i64);
                    let far = length([at[0] - dir[0], at[1] - dir[1], at[2] - dir[2]]) * r;
                    let here = now.as_ref().map(|n| n[i]);
                    // The parent's shape has the mean of two of its vertices.
                    if far > edit.reach_m() + 4.0 * t.spacing(level) {
                        assert!(here.map_or(!was.is_lava(), |h| h == *was), "{k:?}: changed {far} m from the edit");
                    }
                    let Some(h) = here.filter(|h| h.edge_m > 0.0) else { gone += was.is_lava() as usize; continue };
                    let ground = t.sample(at, t.spacing(level)).height_m;
                    let lava = l.at(at, t.spacing(level)).unwrap().surface_m;
                    assert!((ground - lava).abs() < 1.0 || h.share < 1.0, "{k:?}: lava {} m from the ground, {far} m from the edit", ground - lava);
                }
            }
        }
        assert!(gone > 0, "{shape:?} took no lava away");
    }
}

/// A crater has no lava within its rim, though between its bowl and its crest
/// the ground is as high as it was; past what it threw out the lava lies as
/// it did.
#[test]
fn no_lava_inside_a_crater_and_all_of_it_outside() {
    let bare = kerbin();
    let l = bare.lava().unwrap();
    let main = live(l).max_by_key(|s| s.nodes.len()).unwrap();
    let lake = live(l).max_by(|a, b| a.nodes[0].wide_m.total_cmp(&b.nodes[0].wide_m)).unwrap();
    for (at, radius_m, depth_m) in [(main.nodes[main.nodes.len() / 2].at, 60.0, 12.0), (main.nodes[main.nodes.len() / 3].at, 25.0, 1.5), (lake.nodes[0].at, 100.0, 20.0)] {
        let dir = l.direction(at);
        let t = Terrain::new(recipe::kerbin(), vec![Edit { id: 1, dir, shape: EditShape::Crater { radius_m, depth_m } }]);
        let (mut inside, mut outside) = (0, 0);
        for level in 12..=t.planet().max_level {
            let spacing = t.spacing(level);
            if spacing > radius_m / 2.0 {
                continue;
            }
            let k = PatchKey::containing(dir, level);
            for k in [k].into_iter().chain(Side::ALL.map(|s| k.neighbour(s))) {
                let (Some(was), now) = (bare.patch_lava(k), t.patch_lava(k)) else { continue };
                for (i, was) in was.iter().enumerate().filter(|(_, w)| w.edge_m > 0.0) {
                    let p = k.direction((i % N) as i64, (i / N) as i64);
                    let far = length([p[0] - dir[0], p[1] - dir[1], p[2] - dir[2]]) * t.planet().radius_m;
                    let here = now.as_ref().is_some_and(|n| n[i].edge_m > 0.0);
                    if far < radius_m {
                        assert!(!here, "{k:?}: lava {far:.1} m from the middle of a crater of {radius_m} m");
                        inside += 1;
                    } else if t.moved_m(p, l.at(p, spacing).unwrap().surface_m, spacing) < 0.99 * nova_terrain::lava::MOVED_M {
                        assert!(here, "{k:?}: no lava {far:.1} m from the middle of a crater of {radius_m} m, where there was {} m", was.edge_m);
                        outside += 1;
                    }
                }
            }
        }
        assert!(inside > 0 && outside > 0, "{inside} {outside}");
    }
}

/// Whoever keeps meshes makes again those `edit_redraws` names, and no other:
/// no other may have other lava.
#[test]
fn an_edit_changes_lava_only_where_it_redraws() {
    let bare = kerbin();
    let l = bare.lava().unwrap();
    let main = live(l).max_by_key(|s| s.nodes.len()).unwrap();
    let lake = live(l).max_by(|a, b| a.nodes[0].wide_m.total_cmp(&b.nodes[0].wide_m)).unwrap().nodes[0];
    let k = main.nodes.len() / 2;
    let (n, r) = (main.nodes[k], right(&main.nodes[k], &main.nodes[k + 1]));
    let aside = |n: &Node, m: f64| [n.at[0] + r[0] * m, n.at[1] + r[1] * m];
    let (mut kept, mut changed, mut beside) = (0, 0, 0);
    for at in [n.at, aside(&n, n.wide_m), aside(&n, n.wide_m + 40.0), lake.at, aside(&lake, lake.wide_m), aside(&lake, -lake.wide_m - 60.0)] {
        for shape in [EditShape::Crater { radius_m: 30.0, depth_m: 6.0 }, EditShape::Crater { radius_m: 150.0, depth_m: 30.0 }, EditShape::Mound { radius_m: 40.0, height_m: 8.0 }, EditShape::Mound { radius_m: 200.0, height_m: 30.0 }] {
            let edit = Edit { id: 1, dir: l.direction(at), shape };
            let t = Terrain::new(recipe::kerbin(), vec![edit]);
            for level in 5..=t.planet().max_level {
                // Those round it, and as far out as it reaches.
                let mut keys = vec![PatchKey::containing(edit.dir, level)];
                let mut from = 0;
                for _ in 0..3 {
                    let to = keys.len();
                    for i in from..to {
                        for s in Side::ALL {
                            let next = keys[i].neighbour(s);
                            if !keys.contains(&next) {
                                keys.push(next);
                            }
                        }
                    }
                    from = to;
                }
                for a in 0..24 {
                    let (sin, cos) = (a as f64 * std::f64::consts::TAU / 24.0).sin_cos();
                    for out in [0.5, 0.99, 1.01, 1.3] {
                        let p = PatchKey::containing(l.direction([at[0] + cos * out * edit.reach_m(), at[1] + sin * out * edit.reach_m()]), level);
                        if !keys.contains(&p) {
                            keys.push(p);
                        }
                    }
                }
                for key in keys {
                    let same = bare.patch_lava(key) == t.patch_lava(key);
                    if t.edit_redraws(&edit, key) {
                        changed += !same as usize;
                    } else {
                        assert!(same, "{key:?} has other lava and is not made again, {shape:?}");
                        kept += 1;
                        beside += bare.patch_lava(key).is_some() as usize;
                    }
                }
            }
        }
    }
    assert!(changed > 100 && kept > 100 && beside > 100, "{changed} {kept} {beside}");
}

/// How far a place in a crater is from the lava left is what the lights on
/// its slope go by: it changes no faster than the place does.
#[test]
fn a_crater_knows_how_far_the_lava_is() {
    let bare = kerbin();
    let l = bare.lava().unwrap();
    let main = live(l).max_by_key(|s| s.nodes.len()).unwrap();
    let k = main.nodes.len() / 2;
    let (a, b) = (main.nodes[k], main.nodes[k + 1]);
    let edit = Edit { id: 1, dir: l.direction(a.at), shape: EditShape::Crater { radius_m: 60.0, depth_m: 25.0 } };
    let t = Terrain::new(recipe::kerbin(), vec![edit]);
    let r = right(&a, &b);
    let edge = |m: f64| t.lava_at(l.direction([a.at[0] + r[1] * -m, a.at[1] + r[0] * m]), 0.0).unwrap().edge_m;
    for m in -60..60 {
        let step = (edge(m as f64 + 1.0) - edge(m as f64)).abs();
        assert!(step < 1.5, "{m} m from the middle the lava is {step:.1} m farther at the next metre");
    }
}

/// Two edits at once on the lava take what either takes and nothing that
/// neither reaches; and when one is removed, the other's hole is as if it had
/// always been alone.
#[test]
fn two_edits_on_the_lava_take_what_each_does() {
    let bare = kerbin();
    let l = bare.lava().unwrap();
    let main = live(l).max_by_key(|s| s.nodes.len()).unwrap();
    let k = main.nodes.len() / 2;
    let (a, b) = (main.nodes[k], main.nodes[k + 1]);
    let r = right(&a, &b);
    let place = |along: f64, side: f64| l.direction([a.at[0] - r[1] * along + r[0] * side, a.at[1] + r[0] * along + r[1] * side]);
    let crater = |id, along, radius_m| Edit { id, dir: place(along, 0.0), shape: EditShape::Crater { radius_m, depth_m: radius_m / 5.0 } };
    let mound = |id, along, radius_m| Edit { id, dir: place(along, 0.0), shape: EditShape::Mound { radius_m, height_m: 8.0 } };
    // Overlapping, one within the other, side by side; and a crater filled up.
    for [one, two] in [[crater(1, -40.0, 60.0), crater(2, 40.0, 60.0)], [crater(1, 0.0, 80.0), crater(2, 10.0, 25.0)], [crater(1, -110.0, 40.0), crater(2, 110.0, 40.0)], [crater(1, 0.0, 50.0), mound(2, 0.0, 50.0)]] {
        let made = |edits: &[Edit]| Terrain::new(recipe::kerbin(), edits.to_vec());
        let (first, second, both) = (made(&[one]), made(&[two]), made(&[two, one]));
        // As whoever is told of a removal makes it.
        let removed = Terrain::new(recipe::kerbin(), both.edits().iter().copied().filter(|e| e.id != 1).collect());
        let edge = |t: &Terrain, dir: V| t.lava_at(dir, 0.0).map(|m| m.edge_m);
        let (mut gone, mut there) = (0, 0);
        for i in -60..=60 {
            for j in -4..=4 {
                let dir = place(5.0 * i as f64, 0.2 * a.wide_m * j as f64);
                let was = edge(&bare, dir);
                if was.map_or(true, |m| m <= 0.0) {
                    continue;
                }
                let left = |t: &Terrain| edge(t, dir).is_some_and(|m| m > 0.0);
                assert!(!left(&both) || left(&first) && left(&second), "{one:?} or {two:?} took lava that is there with both, {i} {j}");
                let moved = both.moved_m(dir, l.at(dir, 0.0).unwrap().surface_m, 0.0);
                assert!(left(&both) || !left(&first) || !left(&second) || moved > nova_terrain::lava::MOVED_M, "lava is gone that neither {one:?} nor {two:?} took, {i} {j}");
                let reached = [one, two].iter().any(|e| length(std::array::from_fn(|c| dir[c] - e.dir[c])) * 600_000.0 < e.reach_m());
                assert!(reached || edge(&both, dir) == was, "lava neither reaches is changed, {i} {j}");
                assert_eq!(edge(&removed, dir), edge(&second, dir), "{one:?} is removed and {two:?} is not as if alone, {i} {j}");
                if left(&both) { there += 1 } else { gone += 1 }
            }
        }
        assert!(gone > 0 && there > 0, "{one:?}, {two:?}: {gone} gone, {there} left");
    }
}

/// Ground near the lava knows how far it is, across the borders of patches.
#[test]
fn what_the_lava_lights_is_known() {
    let t = kerbin();
    let l = t.lava().unwrap();
    let level = t.planet().max_level;
    for walk in across(l, 40, 7.0, 0.8 * nova_terrain::lava::LIT_M) {
        for p in walk {
            let dir = l.direction(p);
            if l.at(dir, 0.0).map_or(true, |m| m.edge_m < -0.8 * nova_terrain::lava::LIT_M) {
                continue;
            }
            let lava = t.patch_lava(PatchKey::containing(dir, level)).expect("a patch beside the lava without its light");
            assert!(lava.iter().any(|v| f64::from(v.edge_m) > -nova_terrain::lava::LIT_M && v.flow != [0.0; 3]));
        }
    }
}
