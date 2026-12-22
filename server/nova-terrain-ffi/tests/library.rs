//! The library as its C# caller uses it: through its C functions only.

use std::collections::HashSet;
use std::ffi::CString;
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use nova_terrain::{recipe, PatchKey, Terrain, CELLS};
use nova_terrain_ffi::*;

fn open(name: &str, threads: u32) -> *mut Handle {
    let name = CString::new(name).unwrap();
    unsafe { nt_open(name.as_ptr(), threads) }
}
fn poll(h: *mut Handle) -> Option<MeshView> {
    let mut out = MaybeUninit::uninit();
    unsafe { nt_poll(h, out.as_mut_ptr()).then(|| out.assume_init()) }
}
fn wait(h: *mut Handle) -> MeshView {
    let start = Instant::now();
    loop {
        if let Some(m) = poll(h) {
            return m;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no answer");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn stats(h: *mut Handle) -> NtStats {
    let mut s = NtStats::default();
    assert!(unsafe { nt_stats(h, &mut s) });
    s
}
fn key(face: u32, level: u32, x: u32, y: u32) -> NtKey {
    NtKey { face, level, x, y }
}
fn vertices(m: &MeshView) -> &[Vertex] {
    unsafe { std::slice::from_raw_parts(m.vertices, m.vertex_count as usize) }
}
fn indices(m: &MeshView) -> &[u16] {
    unsafe { std::slice::from_raw_parts(m.indices, m.index_count as usize) }
}

#[test]
fn every_request_is_answered_once() {
    let h = open("Mun", 3);
    let mut asked = HashSet::new();
    for face in 0..6 {
        for i in 0..8 {
            let k = key(face, 3, i, 7 - i);
            asked.insert((k.face, k.x));
            // Again and again, as a view does that asks each frame.
            for p in 0..3 {
                assert!(unsafe { nt_request(h, k, p as f32) });
            }
        }
    }
    let mut ids = HashSet::new();
    for _ in 0..asked.len() {
        let m = wait(h);
        assert!(
            asked.remove(&(m.key.face, m.key.x)),
            "not asked for, or answered before: {:?}",
            m.key
        );
        assert!(ids.insert(m.mesh_id));
        assert!(m.vertex_count > 0);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(poll(h).is_none());
    for id in ids {
        assert!(unsafe { nt_release(h, id) });
        assert!(!unsafe { nt_release(h, id) }, "freed twice");
    }
    let s = stats(h);
    assert_eq!(
        (s.waiting, s.building, s.ready, s.held, s.bytes),
        (0, 0, 0, 0, 0)
    );
    unsafe { nt_close(h) };
}

#[test]
fn the_most_urgent_is_built_first_and_a_cancelled_one_never() {
    let h = open("Mun", 1);
    // Something for the one thread to be at while the rest is asked for.
    assert!(unsafe { nt_request(h, key(0, 2, 0, 0), 1e9) });
    while stats(h).building + stats(h).ready == 0 {
        std::thread::yield_now();
    }
    let wanted = |i: u32| key(1, 4, i, 0);
    for i in 0..6 {
        assert!(unsafe { nt_request(h, wanted(i), i as f32) });
    }
    // The last first, by a new priority; one taken back.
    assert!(unsafe { nt_request(h, wanted(0), 100.0) });
    assert!(unsafe { nt_cancel(h, wanted(3)) });
    assert!(!unsafe { nt_cancel(h, wanted(3)) });
    wait(h);
    let order: Vec<u32> = (0..5).map(|_| wait(h).key.x).collect();
    assert_eq!(order, [0, 5, 4, 2, 1]);
    unsafe { nt_close(h) };
}

#[test]
fn closing_with_work_in_flight_is_clean() {
    for _ in 0..8 {
        let h = open("Kerbin", 4);
        for i in 0..200 {
            assert!(unsafe { nt_request(h, key(i % 6, 9, i, i), 0.0) });
        }
        // Some collected and never released, some being built.
        wait(h);
        let start = Instant::now();
        unsafe { nt_close(h) };
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "closing waited for all the work"
        );
    }
}

#[test]
fn a_bad_argument_is_refused() {
    unsafe {
        assert!(nt_open(null(), 1).is_null());
        assert!(open("Vulcan", 1).is_null());
        assert!(nt_open(b"\xff\xfe\0".as_ptr().cast(), 1).is_null());
        // No handle.
        assert!(!nt_request(null(), key(0, 0, 0, 0), 0.0));
        assert!(!nt_cancel(null(), key(0, 0, 0, 0)));
        assert!(!nt_poll(null(), null_mut()));
        assert!(!nt_release(null(), 1));
        assert!(!nt_info(null(), null_mut()));
        assert!(!nt_stats(null(), null_mut()));
        assert!(nt_height(null(), null()).is_nan());
        assert_eq!(nt_edit(null_mut(), null(), 0), -1);
        nt_close(null_mut());

        let h = open("mun", 1);
        assert!(!h.is_null());
        let deepest = {
            let mut i = MaybeUninit::uninit();
            assert!(nt_info(h, i.as_mut_ptr()));
            let i = i.assume_init();
            // What the ground's shader mixes its colours from is what the
            // globe's are baked with.
            assert_eq!(i.palette, nova_terrain::recipe::mun().palette);
            assert_eq!(i.rock_slope, nova_terrain::bake::ROCK_SLOPE.map(|c| c as f32));
            i.max_level
        };
        for bad in [
            key(6, 0, 0, 0),
            key(256, 0, 0, 0),
            key(0, 0, 1, 0),
            key(0, 3, 0, 8),
            key(0, deepest + 1, 0, 0),
            key(0, 256, 0, 0),
            key(0, u32::MAX, u32::MAX, u32::MAX),
        ] {
            assert!(!nt_request(h, bad, 0.0), "{bad:?}");
        }
        assert!(!nt_request(h, key(0, 0, 0, 0), f32::NAN));
        assert!(!nt_poll(h, null_mut()));
        assert!(!nt_release(h, 7));
        for bad in [[0.0; 3], [f64::NAN, 0.0, 1.0], [f64::INFINITY, 0.0, 0.0]] {
            assert!(nt_height(h, bad.as_ptr()).is_nan());
        }
        assert_eq!(stats(h).waiting + stats(h).building + stats(h).ready, 0);
        nt_close(h);
    }
}

#[test]
fn heights_are_the_generators() {
    let ground = Terrain::new(recipe::mun(), Vec::new());
    let h = open("Mun", 1);
    for i in 0..50 {
        let d = PatchKey {
            face: (i % 6) as u8,
            level: 5,
            x: i % 32,
            y: (i * 7) % 32,
        }
        .centre();
        // Of any length; to the last bits of the direction's own.
        for length in [1.0, 200_000.0] {
            let d = d.map(|c| c * length);
            assert!(
                (unsafe { nt_height(h, d.as_ptr()) } - ground.height(d.map(|c| c / length))).abs()
                    < 1e-6
            );
        }
    }
    unsafe { nt_close(h) };
}

/// A finest patch's surface, turned back into body-fixed axes, is the ground.
#[test]
fn vertices_are_on_the_ground_and_triangles_face_the_sky() {
    let ground = Terrain::new(recipe::mun(), Vec::new());
    let r = ground.planet().radius_m;
    let h = open("Mun", 2);
    let deepest = ground.planet().max_level as u32;
    for k in [
        key(0, 0, 0, 0),
        key(3, 5, 9, 30),
        key(2, deepest, 4000, 77),
        key(5, deepest, 0, 0),
    ] {
        assert!(unsafe { nt_request(h, k, 0.0) });
        let m = wait(h);
        let v = vertices(&m);
        let world: Vec<[f64; 3]> = v
            .iter()
            .map(|v| {
                [
                    m.centre[0] + v.position[0] as f64,
                    m.centre[1] + v.position[2] as f64,
                    m.centre[2] + v.position[1] as f64,
                ]
            })
            .collect();
        let surface = (CELLS + 1) * (CELLS + 1);
        for (p, v) in world[..surface].iter().zip(v) {
            for c in 0..3 {
                for at in [v.position[c], v.position[c] + v.morph[c]] {
                    assert!(m.bounds_min[c] <= at && at <= m.bounds_max[c]);
                }
            }
            let weights: i32 = v.material.iter().map(|w| *w as i32).sum();
            assert!((weights - 255).abs() <= 4, "weights add up to {weights}");
            let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            let off = (l - r - ground.height(p.map(|c| c / l))).abs();
            if k.level == deepest {
                assert!(off < 0.01, "{off} m off the ground");
            } else {
                assert!(
                    off < m.error_m as f64 + 0.1,
                    "{off} m off, said to be within {}",
                    m.error_m
                );
            }
        }
        // In Unity's axes a front is clockwise: by the left-hand rule its
        // normal, (b - a) x (c - a) there, points to the viewer.
        let up: [f64; 3] = [m.centre[0], m.centre[2], m.centre[1]];
        let i = indices(&m);
        assert_eq!(i.len() % 3, 0);
        for t in i[..CELLS * CELLS * 6].chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| v[i as usize].position.map(|c| c as f64));
            let (e, f) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            );
            let n = [
                e[1] * f[2] - e[2] * f[1],
                e[2] * f[0] - e[0] * f[2],
                e[0] * f[1] - e[1] * f[0],
            ];
            assert!(n[0] * up[0] + n[1] * up[1] + n[2] * up[2] > 0.0);
        }
        unsafe { nt_release(h, m.mesh_id) };
    }
    unsafe { nt_close(h) };
}

/// The gap between a patch and a neighbour one or two levels coarser is no
/// deeper than the skirt: every skirt's foot is below the coarser ground.
/// Two is the most KSP's view ever has beside each other
/// (`PatchTree.cs`, held by `PatchCases.Neighbours`); at three Kerbin has
/// gaps of metres.
#[test]
fn skirts_reach_below_a_coarser_neighbour() {
    const N: usize = CELLS + 1;
    for planet in ["Mun", "Kerbin", "Duna"] {
        let h = open(planet, 4);
        let finest = recipe::by_name(planet).unwrap().max_level;
        for level in 1..=finest {
            for n in 0..8 {
                // Side by side about a crater's rim, and all over.
                let a = n as f64;
                let near = nova_terrain::math::direction(
                    10.0 + 0.012 * (a % 5.0),
                    95.0 + 0.012 * (a / 5.0).floor(),
                );
                let far = nova_terrain::math::direction((a * 53.0) % 170.0 - 85.0, a * 137.5);
                for k in [near, far].map(|d| NtKey::from(PatchKey::containing(d, level))) {
                    assert!(unsafe { nt_request(h, k, 0.0) });
                    let m = wait(h);
                    let v = vertices(&m);
                    let c = [m.centre[0], m.centre[2], m.centre[1]];
                    let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
                    let up = c.map(|c| c / l);
                    // Along the patch's vertical, from its centre.
                    let height = |p: [f64; 3]| p[0] * up[0] + p[1] * up[1] + p[2] * up[2];
                    let own = |i: u16| height(v[i as usize].position.map(|c| c as f64));
                    // The skirts' feet follow the surface, side by side; each is
                    // joined to the vertex above it by the first triangle's edge.
                    let mut feet = Vec::new();
                    for t in indices(&m)[CELLS * CELLS * 6..].chunks(6) {
                        for (top, foot) in [(t[0], t[2]), (t[1], t[4])] {
                            assert!((top as usize) < N * N && foot as usize >= N * N);
                            assert!(own(foot) < own(top));
                            feet.push((top as usize, own(foot)));
                        }
                    }
                    let hung: HashSet<usize> = feet.iter().map(|f| f.0).collect();
                    assert_eq!(hung.len(), CELLS * 4, "a skirt all round");
                    for up_by in 1..=2.min(k.level) {
                        let coarse = key(k.face, k.level - up_by, k.x >> up_by, k.y >> up_by);
                        assert!(unsafe { nt_request(h, coarse, 0.0) });
                        let w = wait(h);
                        let cv = vertices(&w);
                        let at = |x: usize, y: usize| {
                            let p = cv[y * N + x].position;
                            let c = [w.centre[0], w.centre[2], w.centre[1]];
                            height(std::array::from_fn(|i| p[i] as f64 + c[i] - m.centre[[0, 2, 1][i]]))
                        };
                        for (top, foot) in &feet {
                            // A side lies on a line of the coarser grid, so
                            // the ground there is straight between two vertices.
                            let cells = 1usize << up_by;
                            let place = |mine: usize, patch: u32| {
                                let fine = mine + CELLS * (patch as usize & (cells - 1));
                                (fine / cells, (fine % cells) as f64 / cells as f64)
                            };
                            let ((x, fx), (y, fy)) = (place(top % N, k.x), place(top / N, k.y));
                            assert!(fx == 0.0 || fy == 0.0);
                            let next = at(x + (fx > 0.0) as usize, y + (fy > 0.0) as usize);
                            let ground = at(x, y) + (next - at(x, y)) * fx.max(fy);
                            assert!(
                                *foot < ground,
                                "{planet}, level {level}: ground {up_by} coarser is {} m under the skirt",
                                foot - ground
                            );
                        }
                        unsafe { nt_release(h, w.mesh_id) };
                    }
                    unsafe { nt_release(h, m.mesh_id) };
                }
            }
        }
        unsafe { nt_close(h) };
    }
}

/// Outward faces of the skirt are its fronts: seen from beyond the side.
#[test]
fn skirts_face_away_from_the_patch() {
    let h = open("Mun", 1);
    for face in 0..6 {
        assert!(unsafe { nt_request(h, key(face, 6, 20, 41), 0.0) });
        let m = wait(h);
        let v = vertices(&m);
        for t in indices(&m)[CELLS * CELLS * 6..].chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| v[i as usize].position.map(|c| c as f64));
            let (e, f) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            );
            let n = [
                e[1] * f[2] - e[2] * f[1],
                e[2] * f[0] - e[0] * f[2],
                e[0] * f[1] - e[1] * f[0],
            ];
            // The vertices are about the patch's centre.
            assert!(n[0] * a[0] + n[1] * a[1] + n[2] * a[2] > 0.0, "face {face}");
        }
        unsafe { nt_release(h, m.mesh_id) };
    }
    unsafe { nt_close(h) };
}

/// Drawn wholly in its parent's shape a patch has its parent's normals, as
/// Unity has them from the vertices.
#[test]
fn the_lean_leads_to_the_parents_normal() {
    const N: usize = CELLS + 1;
    let h = open("Kerbin", 2);
    let d = nova_terrain::math::direction(3.0, -136.8);
    for level in [4u8, 9, 12] {
        let k = PatchKey::containing(d, level);
        assert!(unsafe { nt_request(h, k.into(), 0.0) });
        let m = wait(h);
        assert!(unsafe { nt_request(h, k.parent().unwrap().into(), 0.0) });
        let p = wait(h);
        let (child, parent) = (vertices(&m), vertices(&p));
        let (ox, oy) = ((k.x % 2) as usize * CELLS / 2, (k.y % 2) as usize * CELLS / 2);
        let mut most = 0f32;
        for j in (0..N).step_by(2) {
            for i in (0..N).step_by(2) {
                let (v, own) = (child[j * N + i], parent[(oy + j / 2) * N + ox + i / 2].normal);
                for c in 0..3 {
                    let off = v.normal[c] + v.lean[c] as f32 / LEAN * 2.0 - own[c];
                    assert!(off.abs() < 1.01 / LEAN, "level {level} ({i}, {j}): {off} off");
                    most = most.max((v.normal[c] - own[c]).abs());
                }
            }
        }
        assert!(most > 0.05, "nothing to lean to at level {level}");
        unsafe { nt_release(h, m.mesh_id) };
        unsafe { nt_release(h, p.mesh_id) };
    }
    unsafe { nt_close(h) };
}
