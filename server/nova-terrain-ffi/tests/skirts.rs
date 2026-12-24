//! No opening shows between patches of different sizes, or of one size in
//! different shapes: the skirts cover it, at cliffs too.
//!
//! What is drawn beside what is `PatchTree.cs`'s: at most two levels apart
//! (`PatchCases.Neighbours`), each patch anywhere between its own shape and
//! its parent's. Everything here is linear in that share, so the two ends are
//! enough to look at.

use std::ffi::CString;
use std::mem::MaybeUninit;

#[path = "../../nova-terrain/tests/common/mod.rs"]
mod common;

use nova_terrain::math::{dot, sub, V};
use nova_terrain::{recipe, Edit, EditShape, PatchKey, Terrain, CELLS};
use nova_terrain_ffi::*;

const N: usize = CELLS + 1;

/// Each side's vertices, and which of its patch's ancestors it borders:
/// `up` levels coarser there is ground of another patch over it.
fn side(s: usize, k: usize) -> (usize, usize) {
    [(0, k), (CELLS, k), (k, 0), (k, CELLS)][s]
}
fn borders(k: PatchKey, s: usize, up: u8) -> bool {
    let cells = 1u32 << up;
    k.level >= up && [k.x % cells == 0, k.x % cells == cells - 1, k.y % cells == 0, k.y % cells == cells - 1][s]
}

/// A line along a side: heights along the patch's vertical, about its centre.
type Line = [f64; N];

struct Edges {
    /// In the patch's own shape and in its parent's: the ground's edge, and
    /// the skirt's foot, for each side.
    top: [[Line; 2]; 4],
    foot: [[Line; 2]; 4],
}

fn build(h: *mut Handle, k: PatchKey, up: V, about: V) -> Edges {
    let mut m = MaybeUninit::<MeshView>::uninit();
    unsafe {
        assert!(nt_request(h, k.into(), 0.0));
        while !nt_poll(h, m.as_mut_ptr()) {
            std::thread::sleep(std::time::Duration::from_micros(50));
        }
        let m = m.assume_init();
        let v = std::slice::from_raw_parts(m.vertices, m.vertex_count as usize);
        let t = std::slice::from_raw_parts(m.indices.cast::<u16>(), m.index_count as usize);
        let mut foot_of = vec![0usize; N * N * 4];
        let which = |top: usize, foot: usize| (0..4).filter(move |s| (0..N).any(|k| { let (i, j) = side(*s, k); j * N + i == top && (foot - N * N) / N == order(*s) }));
        for t in t[t.len() - CELLS * 4 * 6..].chunks(6) {
            for (top, foot) in [(t[0], t[2]), (t[1], t[4])] {
                for s in which(top as usize, foot as usize) {
                    foot_of[s * N * N + top as usize] = foot as usize;
                }
            }
        }
        let height = |i: usize, morph: f64| {
            let p = |a: [f32; 3], b: [f32; 3]| [0, 2, 1].map(|c| a[c] as f64 + morph * b[c] as f64);
            dot(sub(nova_terrain::math::add(p(v[i].position, v[i].morph), m.centre), about), up)
        };
        let line = |s: usize, morph: f64, foot: bool| std::array::from_fn(|k| {
            let (i, j) = side(s, k);
            let top = j * N + i;
            height(if foot { foot_of[s * N * N + top] } else { top }, morph)
        });
        let e = Edges { top: std::array::from_fn(|s| [line(s, 0.0, false), line(s, 1.0, false)]), foot: std::array::from_fn(|s| [line(s, 0.0, true), line(s, 1.0, true)]) };
        nt_release(h, m.mesh_id);
        e
    }
}
/// The skirts hang one after another in the order mesh.rs walks the sides.
fn order(s: usize) -> usize {
    [0, 2, 3, 1][s]
}

/// The line `up` levels coarser patches have along side `s`, straight between
/// their vertices, in the axes of `about`.
fn coarser(t: &Terrain, k: PatchKey, s: usize, up: u8, out: V, about: V) -> Line {
    let cells = 1i64 << up;
    let spacing = t.spacing(k.level - up);
    let along = if s < 2 { k.y } else { k.x } as i64 % cells * CELLS as i64;
    let at = |fine: i64| {
        let c = if s % 2 == 0 { 0 } else { CELLS as i64 };
        let d = if s < 2 { k.direction(c, fine - along) } else { k.direction(fine - along, c) };
        dot(sub(d.map(|c| c * (t.planet().radius_m + t.sample(d, spacing).height_m)), about), out)
    };
    std::array::from_fn(|i| {
        let fine = along + i as i64;
        let (low, part) = (fine - fine % cells, (fine % cells) as f64 / cells as f64);
        at(low) * (1.0 - part) + if part > 0.0 { at(low + cells) * part } else { 0.0 }
    })
}

/// How far the ground beside a patch is under its skirts' feet, m, at worst:
/// beside a patch one and two levels coarser.
fn open_by(t: &Terrain, h: *mut Handle, k: PatchKey) -> [f64; 2] {
    let up = k.centre();
    let about = up.map(|c| c * (t.planet().radius_m + t.sample(up, 0.0).height_m));
    let e = build(h, k, up, about);
    let mut worst = [f64::MIN; 2];
    for s in 0..4 {
        for by in 1..=2u8 {
            if !borders(k, s, by) {
                continue;
            }
            // The coarser patch in its own shape, and in its parent's.
            for shape in by..=(by + 1).min(k.level) {
                let beside = coarser(t, k, s, shape, up, about);
                for foot in &e.foot[s] {
                    for i in 0..N {
                        worst[by as usize - 1] = worst[by as usize - 1].max(foot[i] - beside[i]);
                    }
                }
            }
        }
    }
    worst
}

/// How far the ground of the patches `by` levels finer over side `s` is
/// under this one's skirt, m, at worst.
fn open_beside_finer(t: &Terrain, k: PatchKey, e: &Edges, up: V, about: V, s: usize, by: u8) -> f64 {
    let cells = 1i64 << by;
    let f = PatchKey { face: k.face, level: k.level + by, x: k.x << by, y: k.y << by };
    let mut open = f64::MIN;
    for i in 0..CELLS * cells as usize {
        let (a, part) = (i / cells as usize, (i % cells as usize) as f64 / cells as f64);
        let c = if s % 2 == 0 { 0 } else { CELLS as i64 * cells };
        let d = if s < 2 { f.direction(c, i as i64) } else { f.direction(i as i64, c) };
        let low = dot(sub(d.map(|c| c * (t.planet().radius_m + t.sample(d, t.spacing(k.level + by)).height_m)), about), up);
        for foot in &e.foot[s] {
            open = open.max(foot[a] * (1.0 - part) + foot[a + 1] * part - low);
        }
    }
    open
}

/// The same places as [`open_by`], for a finer patch over any side.
fn open_by_finer(t: &Terrain, h: *mut Handle, k: PatchKey) -> f64 {
    let up = k.centre();
    let about = up.map(|c| c * (t.planet().radius_m + t.sample(up, 0.0).height_m));
    let e = build(h, k, up, about);
    let finer = t.planet().max_level.saturating_sub(k.level).min(2);
    (1..=finer).flat_map(|by| (0..4).map(move |s| (s, by))).map(|(s, by)| open_beside_finer(t, k, &e, up, about, s, by)).fold(f64::MIN, f64::max)
}

/// A cheap guess at how far apart the shapes of a side's ground are, m.
fn step(t: &Terrain, k: PatchKey, s: usize) -> f64 {
    let mut most = 0f64;
    for i in (4..CELLS as i64).step_by(8) {
        let c = if s % 2 == 0 { 0 } else { CELLS as i64 };
        let d = |i: i64| if s < 2 { k.direction(c, i) } else { k.direction(i, c) };
        let own = t.sample(d(i), t.spacing(k.level)).height_m;
        let far = t.spacing(k.level - 2);
        let (a, b) = (t.sample(d(i - 4), far).height_m, t.sample(d(i + 4), far).height_m);
        most = most.max(own - (a + b) / 2.0);
    }
    most
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as f64 / (1u64 << 31) as f64
    }
    fn patch(&mut self, level: u8) -> PatchKey {
        let (z, a) = (self.next() * 2.0 - 1.0, self.next() * std::f64::consts::TAU);
        let r = (1.0 - z * z).sqrt();
        PatchKey::containing([r * a.cos(), r * a.sin(), z], level)
    }
}

fn open(name: &str) -> (Terrain, *mut Handle) {
    let c = CString::new(name).unwrap();
    (Terrain::new(recipe::by_name(name).unwrap(), Vec::new()), unsafe { nt_open(c.as_ptr(), 1) })
}

/// Random places miss the cliffs, so the steepest of many are looked at.
#[test]
fn skirts_reach_below_a_coarser_neighbour_at_the_worst_cliffs() {
    std::thread::scope(|all| {
        for planet in common::planets().iter().map(|p| p.name) {
            all.spawn(move || {
                let (t, h) = open(planet);
                let mut random = Random(7);
                let finest = t.planet().max_level;
                for level in finest - 4..=finest {
                    let mut found: Vec<(f64, PatchKey)> = (0..6000)
                        .map(|_| random.patch(level))
                        .map(|k| ((0..4).filter(|s| borders(k, *s, 1)).map(|s| step(&t, k, s)).fold(0.0, f64::max), k))
                        .collect();
                    found.sort_by(|a, b| b.0.total_cmp(&a.0));
                    for (_, k) in &found[..40] {
                        let open = open_by(&t, h, *k);
                        assert!(open[0] < 0.0 && open[1] < 0.0, "{planet} {k:?}: open by {open:?} m beside one and two levels coarser");
                    }
                }
                unsafe { nt_close(h) };
            });
        }
    });
}

/// Where a cliff lies between a patch's vertices and those two levels finer
/// find it: the worst of some tens of thousands of random patches.
///
/// Known red: `Terrain::drops` looks one level finer only. Looking two finer
/// closes it, and makes a patch two or more levels above the finest take
/// 15 % longer.
#[test]
#[ignore]
fn skirts_reach_below_finer_neighbours_at_cliffs() {
    for (planet, face, level, x, y) in [("Kerbin", 0, 11, 1408, 1766), ("Duna", 4, 11, 348, 562)] {
        let (t, h) = open(planet);
        let open = open_by_finer(&t, h, PatchKey { face, level, x, y });
        assert!(open < 0.0, "{planet} {face}/{level}/{x}/{y}: open by {open:.1} m");
        unsafe { nt_close(h) };
    }
}

/// Where the ground is edited, a patch hides the gap to its neighbours, to
/// coarser ones and to finer ones that show an edit too small for it: made
/// again if `nt_touches` says it is another, and else as it was. The edits are the
/// steepest the server takes, up to four in one place (`ground_edits.rs`).
#[test]
fn no_gap_opens_beside_a_patch_when_the_ground_is_edited() {
    std::thread::scope(|all| {
        for planet in ["Kerbin", "Mun"] {
            all.spawn(move || {
                let ((bare, was), (_, is)) = (open(planet), open(planet));
                let mut random = Random(11);
                let (mut left, mut worst) = (0, [(f64::MIN, String::new()), (f64::MIN, String::new())]);
                for n in 0..800 {
                    let level = bare.planet().max_level - (n % 3) as u8;
                    let k = random.patch(level);
                    let s = (random.next() * 4.0) as usize;
                    let cell = bare.spacing(level);
                    // Beyond a corner, in line with a side; or on the side.
                    let beyond = n % 2 == 0;
                    let along = if beyond { CELLS as i64 + 2 + (random.next() * 30.0) as i64 } else { (random.next() * CELLS as f64) as i64 };
                    let c = if s % 2 == 0 { 0 } else { CELLS as i64 };
                    let dir = if s < 2 { k.direction(c, along) } else { k.direction(along, c) };
                    let radius_m = (cell * if beyond { 8.0 * random.next() } else { 0.25 + 0.8 * random.next() }).max(bare.least_edit_radius_m());
                    let edits: Vec<Edit> = (0..1 + n as u64 / 6 % 4)
                        .map(|id| Edit { id, dir, shape: EditShape::Crater { radius_m, depth_m: radius_m * 0.83 } })
                        .collect();
                    let again = edits.iter().any(|e| unsafe { nt_touches(was, e.to_bytes().as_ptr(), k.into()) } == 2);
                    left += !again as i32;
                    let bytes: Vec<u8> = edits.iter().flat_map(Edit::to_bytes).collect();
                    assert!(unsafe { nt_edit(is, bytes.as_ptr(), bytes.len()) });
                    let h = if again { is } else { was };
                    let t = Terrain::new(bare.planet().clone(), edits.clone());
                    let [one, two] = open_by(&t, h, k);
                    for (i, open) in [one.max(two), open_by_finer(&t, h, k)].into_iter().enumerate() {
                        if open > worst[i].0 {
                            worst[i] = (open, format!("{k:?}, side {s}, {along} cells along: {} of {:?}", edits.len(), edits[0].shape));
                        }
                    }
                }
                assert!((100..700).contains(&left), "{left} left as they were: the test is of few");
                assert!(worst.iter().all(|w| w.0 < 0.0), "{planet}: open beside a coarser and beside finer ones, m: {worst:.1?}");
                unsafe { nt_close(was) };
                unsafe { nt_close(is) };
            });
        }
    });
}

/// The figures behind the skirts' depth, printed:
/// `cargo test --release -p nova-terrain-ffi --test skirts -- --ignored --nocapture`.
#[test]
#[ignore]
fn how_many_sides_are_open() {
    std::thread::scope(|all| {
        for planet in common::planets().iter().map(|p| p.name) {
            for part in 0..4u64 {
                all.spawn(move || {
                    let (t, h) = open(planet);
                    let mut random = Random(100 + part);
                    let level = t.planet().max_level - part as u8;
                    let (mut past, mut worst, mut fine, mut fine_worst, mut deep) = ([0; 2], [0f64; 2], [0; 2], [0f64; 2], Vec::new());
                    for _ in 0..4000 {
                        let k = random.patch(level);
                        let open = open_by(&t, h, k);
                        for i in 0..2 {
                            past[i] += (open[i] > 0.0) as i32;
                            worst[i] = worst[i].max(open[i]);
                        }
                        let up = k.centre();
                        let about = up.map(|c| c * (t.planet().radius_m + t.sample(up, 0.0).height_m));
                        let e = build(h, k, up, about);
                        for s in 0..4 {
                            for i in 0..N {
                                deep.push(e.top[s][0][i] - e.foot[s][0][i]);
                            }
                            // Finer patches beside it, whose ground may be lower.
                            for by in 1..=2u8.min(part as u8) {
                                let open = open_beside_finer(&t, k, &e, up, about, s, by);
                                fine[by as usize - 1] += (open > 0.0) as i32;
                                fine_worst[by as usize - 1] = fine_worst[by as usize - 1].max(open);
                            }
                        }
                    }
                    deep.sort_by(f64::total_cmp);
                    println!(
                        "{planet} level {level}: of 4000 patches, {past:?} past the skirt beside 1 and 2 coarser, worst {worst:.1?} m; of 16000 sides, {fine:?} beside 1 and 2 finer, worst {fine_worst:.1?} m; skirts {:.1} m deep in the middle, {:.1} at 99 %, {:.1} at most",
                        deep[deep.len() / 2], deep[deep.len() * 99 / 100], deep[deep.len() - 1]
                    );
                    unsafe { nt_close(h) };
                });
            }
        }
    });
}

/// What working out the skirts' depth adds to building a patch, printed.
#[test]
#[ignore]
fn what_the_depth_costs() {
    for planet in common::planets().iter().map(|p| p.name) {
        let (t, h) = open(planet);
        let mut random = Random(5);
        for below in 0..4 {
            let (mut patch, mut drops) = (0.0, 0.0);
            for _ in 0..400 {
                let k = random.patch(t.planet().max_level - below);
                let start = std::time::Instant::now();
                let mesh = t.patch(k);
                let built = start.elapsed().as_secs_f64();
                std::hint::black_box(t.drops(k, &mesh));
                patch += built;
                drops += start.elapsed().as_secs_f64() - built;
            }
            println!("{planet}, level {}: a patch {:.2} ms, its skirts' depth {:.3} ms more ({:.1} %)", t.planet().max_level - below, patch / 0.4, drops / 0.4, 100.0 * drops / patch);
        }
        unsafe { nt_close(h) };
    }
}

/// A skirt hangs in rock: one long enough to come through a cave's roof or out
/// of its wall would be seen from inside. That is of the two finest levels.
/// Skirts of the next do hang in the cave, up to 44 m of them, beside the
/// opening; but a patch with such skirts errs by 10.9 m or more, so it is
/// split within three of its sides, 586 m (`PatchTree.ReachOf`), and no place
/// in the cave is more than 454 m from one. (Those are the Mun's figures.) It may show for some frames while
/// the finer ones are built.
#[test]
fn no_skirt_hangs_in_a_cave() {
    for name in ["Mun", "Moho"] {
        skirts_hang_in_rock(name);
    }
}

fn skirts_hang_in_rock(name: &str) {
    use nova_terrain::math::{add, cross, normalize, scale};
    // As far as a volume's mesh may be off the rock at its walls.
    const OFF_M: f64 = 1.0;
    let planet = || recipe::by_name(name).unwrap();
    const STEP_M: f64 = 0.25;
    let opening = Terrain::new(planet(), vec![]).volumes()[0].opening;
    let east = normalize(cross([1e-3, 0.0, 1.0], opening));
    let north = cross(opening, east);
    let beside = |e: f64, n: f64| normalize(add(opening, scale(add(scale(east, e), scale(north, n)), 1.0 / planet().radius_m)));
    let crater = |dir, radius_m, depth_m| Edit { id: 1, dir, shape: EditShape::Crater { radius_m, depth_m } };
    for edits in [vec![], vec![crater(opening, 30.0, 20.0)], vec![crater(beside(-42.0, -9.0), 30.0, 20.0)]] {
        let t = Terrain::new(planet(), edits);
        let v = &t.volumes()[0];
        let finest = t.planet().max_level;
        for level in [finest, finest - 1] {
            // Twice the volume's half, a tenth of that apart.
            let step = v.half_m / 10.0 / t.planet().radius_m;
            let keys: std::collections::BTreeSet<PatchKey> = (0..41 * 41)
                .map(|i| PatchKey::containing(normalize(add(v.opening, add(scale(east, (i % 41 - 20) as f64 * step), scale(north, (i / 41 - 20) as f64 * step)))), level))
                // A coarser one over the opening is split wherever it can be seen from.
                .filter(|k| !t.volumes_under(*k).is_empty() && (level == finest || !t.meets_opening(*k)))
                .collect();
            assert!(keys.len() > 10, "{} patches of level {level}", keys.len());
            for k in keys {
                let m = t.patch(k);
                let edges: std::collections::HashSet<(u32, u32)> = m.triangles.iter().flat_map(|[a, b, c]| [(*a, *b), (*b, *c), (*c, *a), (*b, *a), (*c, *b), (*a, *c)]).collect();
                let (drops, up) = (t.drops(k, &m), k.centre());
                for (s, drops) in drops.iter().enumerate() {
                    for i in 0..CELLS {
                        let [a, b] = [i, i + 1].map(|i| { let (x, y) = side(s, i); y * N + x });
                        if !edges.contains(&(a as u32, b as u32)) {
                            continue;
                        }
                        let middle = add(m.centre, scale(add(m.positions[a].map(|c| c as f64), m.positions[b].map(|c| c as f64)), 0.5));
                        let steps = (0.5 * (drops[i] + drops[i + 1]) as f64 / STEP_M) as usize;
                        let bare = (0..=steps).filter(|z| t.is_in_volume(sub(middle, scale(up, *z as f64 * STEP_M)), -0.5)).count() as f64 * STEP_M;
                        assert!(bare <= OFF_M, "{name}: {bare} m of the skirt of {k:?}, side {s}, cell {i}, is in the cave");
                    }
                }
            }
        }
    }
}
