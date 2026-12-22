//! What holds of Kerbin's lava: where it runs, the ground it made, and what
//! is drawn of it.

use nova_terrain::lava::{Age, Node, Stream};
use nova_terrain::math::{dot, length, noise, Detail, V};
use nova_terrain::{recipe, Lava, PatchKey, PatchMesh, Side, Terrain, CELLS};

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
            assert!(n.level_m < lip.max(0.0) + 12.0, "{} m, over a lip of {lip} m, {} m along", n.level_m, n.along_m);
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
            } else if m.surface_m > 0.5 {
                assert!(h > m.surface_m - 0.02, "lava at {} m beside ground at {h} m, {} m from its edge at {p:?}", m.surface_m, -m.edge_m);
            }
            seen += 1;
        }
    }
    assert!(seen > 0);
}

/// Both sides of the edge its channel is deeper than nothing within, and it
/// moves as lava does: fastest in the middle, still and crusted at the banks.
#[test]
fn lava_flows_down_its_channel() {
    let t = kerbin();
    let l = t.lava().unwrap();
    for s in live(l) {
        for w in s.nodes.windows(2) {
            let (m, r) = (between(&w[0], &w[1], 0.5), right(&w[0], &w[1]));
            let mid = l.at(l.direction(m), 0.0).unwrap();
            assert!(mid.edge_m > 0.0 && mid.depth_m > 0.0 && mid.speed_m_s > 0.0);
            assert!((0.0..=1.0).contains(&mid.crust) && (length(mid.flow) - 1.0).abs() < 1e-9);
            assert!(dot(mid.flow, l.direction(m)).abs() < 1e-9, "it flows into the ground");
            for side in [-1.0, 1.0] {
                // Out to its edge, wherever that is.
                let at = |x: f64| l.at(l.direction(std::array::from_fn(|c| m[c] + side * r[c] * x)), 0.0);
                let Some(edge) = (1..1_000).map(|k| at(k as f64)).find(|m| m.is_none_or(|m| m.edge_m < 1.0)).flatten() else { continue };
                assert!(edge.speed_m_s <= mid.speed_m_s && edge.crust >= mid.crust - 0.05, "{edge:?} at the edge of {mid:?}");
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
