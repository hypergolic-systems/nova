//! The library as its C# caller uses it: through its C functions only.

use std::collections::HashSet;
use std::ffi::CString;
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

#[path = "../../nova-terrain/tests/common/mod.rs"]
mod common;

use nova_terrain::{recipe, Edit, EditShape, PatchKey, Terrain, CELLS};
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
    assert_eq!(m.index_bytes, 2);
    unsafe { std::slice::from_raw_parts(m.indices.cast(), m.index_count as usize) }
}
fn long_indices(m: &MeshView) -> &[u32] {
    assert_eq!(m.index_bytes, 4);
    unsafe { std::slice::from_raw_parts(m.indices.cast(), m.index_count as usize) }
}
fn edit(h: *mut Handle, edits: &[Edit]) {
    let bytes: Vec<u8> = edits.iter().flat_map(|e| e.to_bytes()).collect();
    assert!(unsafe { nt_edit(h, bytes.as_ptr(), bytes.len()) });
}
/// A mesh as it is, whoever made it.
type Mesh = (Vec<Vertex>, Vec<u32>, [f64; 3], f32);
fn whole(m: &MeshView) -> Mesh {
    let i = if m.index_bytes == 2 { indices(m).iter().map(|i| *i as u32).collect() } else { long_indices(m).to_vec() };
    (vertices(m).to_vec(), i, m.centre, m.error_m)
}
fn build(h: *mut Handle, k: NtKey) -> Mesh {
    assert!(unsafe { nt_request(h, k, 0.0) });
    let m = wait(h);
    let out = whole(&m);
    assert!(unsafe { nt_release(h, m.mesh_id) });
    out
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
        assert!(!nt_in_cave(null(), null()));
        assert!(!nt_edit(null(), null(), 0));
        assert_eq!(nt_touches(null(), null(), key(0, 0, 0, 0)), 0);
        assert_eq!(nt_volumes(null(), null_mut(), 1) + nt_openings(null(), null_mut(), 1), 0);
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
            assert_eq!(i.rock_shade, nova_terrain::bake::ROCK_SHADE.map(|c| c as f32));
            i.max_level
        };
        for bad in [
            key(VOLUME, 0, 9, 0),
            key(VOLUME, 1, 0, 0),
            key(7, 0, 0, 0),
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
        for bad in [&[0u8; 48][..], &[0u8; 49], &[9u8; 98]] {
            assert!(!nt_edit(h, bad.as_ptr(), bad.len()));
        }
        assert!(!nt_edit(h, null(), 49));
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

/// Every patch has a skirt all round, whose feet are below the ground one and
/// two levels coarser. Everywhere, and so mostly on gentle ground: the cliffs
/// are in `skirts.rs`.
#[test]
fn skirts_reach_below_a_coarser_neighbour() {
    const N: usize = CELLS + 1;
    for planet in common::planets().iter().map(|p| p.name) {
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

fn crater(id: u64, dir: [f64; 3], radius_m: f64) -> Edit {
    Edit { id, dir, shape: EditShape::Crater { radius_m, depth_m: radius_m * 0.3 } }
}

/// Lists come one after another while meshes are waiting, being built and
/// ready: none collected after a list is of an older one, and each request is
/// still answered once.
#[test]
fn no_mesh_is_older_than_the_last_list_of_edits() {
    let dir = nova_terrain::math::direction(6.0, 20.0);
    let level = recipe::mun().max_level;
    let h = open("Mun", 3);
    let keys: Vec<NtKey> = (0..=level).map(|l| PatchKey::containing(dir, l).into()).collect();
    for round in 0..24u64 {
        for k in &keys {
            assert!(unsafe { nt_request(h, *k, k.level as f32) });
        }
        let mut list = Vec::new();
        for n in 0..=round % 3 {
            // At another moment of the work each round.
            std::thread::sleep(Duration::from_millis(round * 3 % 40));
            list = vec![crater(1, dir, 20.0 + round as f64 + 10.0 * n as f64)];
            edit(h, &list);
        }
        let now = Terrain::new(recipe::mun(), list);
        let mut left: HashSet<u32> = keys.iter().map(|k| k.level).collect();
        while !left.is_empty() {
            let m = wait(h);
            assert!(left.remove(&m.key.level), "answered twice");
            let mesh = now.patch(PatchKey::containing(dir, m.key.level as u8));
            assert_eq!(m.centre, mesh.centre, "round {round}, level {}: older ground", m.key.level);
            for (a, b) in vertices(&m).iter().zip(&mesh.positions) {
                assert_eq!(a.position, [b[0], b[2], b[1]]);
            }
            unsafe { nt_release(h, m.mesh_id) };
        }
        assert!((unsafe { nt_height(h, dir.as_ptr()) } - now.height(dir)).abs() < 1e-6);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(poll(h).is_none());
    assert_eq!(stats(h).bytes, 0);
    unsafe { nt_close(h) };
}

/// What `nt_touches` says of an edit is what it does to the mesh KSP draws,
/// its parent's shape and normals too: by 2 all of it may change, by 1 only
/// what it is said to leave out and so how deep its skirts hang, by 0
/// nothing, nor under it.
#[test]
fn what_an_edit_touches_is_what_changes() {
    let (bare, changed) = (open("Mun", 6), open("Mun", 6));
    let level = recipe::mun().max_level;
    let r = recipe::mun().radius_m;
    let surface = (CELLS + 1) * (CELLS + 1);
    let mut seen = [0; 3];
    for (n, size) in [12.0, 45.0, 400.0].into_iter().enumerate() {
        let dir = nova_terrain::math::direction(-8.0 + n as f64, 60.0 + 3.3 * n as f64);
        let e = crater(5, dir, size);
        edit(changed, &[e]);
        for l in [2, 6, 8, level - 2, level - 1, level] {
            let side = 2.0 * r / (1u64 << l) as f64;
            let step = (2.5 * size / 4.0).max(side / 20.0);
            let mut keys = HashSet::new();
            for i in -6..=6 {
                for j in [-5, 0, 3] {
                    let at = nova_terrain::math::normalize([dir[0], dir[1] + i as f64 * step / r, dir[2] + j as f64 * step / r]);
                    keys.insert(PatchKey::containing(at, l));
                }
            }
            for k in keys {
                let says = |k: PatchKey| unsafe { nt_touches(changed, e.to_bytes().as_ptr(), k.into()) };
                let (was, is) = (build(bare, k.into()), build(changed, k.into()));
                match says(k) {
                    2 => {}
                    1 => assert!((&was.0[..surface], &was.1, was.2) == (&is.0[..surface], &is.1, is.2), "{k:?} and {size} m"),
                    _ => {
                        assert!(was == is, "{k:?} and {size} m");
                        assert!(k.children().iter().all(|c| says(*c) == 0));
                    }
                }
                seen[says(k) as usize] += 1;
            }
        }
    }
    assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
    unsafe { nt_close(bare) };
    unsafe { nt_close(changed) };
}

/// What KSP's camera asks: the cave's air is in the cave; the rock under it and
/// the sky over it are not, nor is a place that is none.
#[test]
fn a_place_is_in_the_cave_or_not() {
    let h = open("Mun", 1);
    let t = Terrain::new(recipe::mun(), Vec::new());
    let mut v = MaybeUninit::uninit();
    assert_eq!(unsafe { nt_volumes(h, v.as_mut_ptr(), 1) }, 1);
    let v: NtVolume = unsafe { v.assume_init() };
    let is = |p: [f64; 3]| unsafe { nt_in_cave(h, p.as_ptr()) };
    let length = v.centre.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = |m: f64| v.centre.map(|c| c * (1.0 + m / length));
    let mut inside = 0;
    for i in -400..400 {
        let p = up(0.5 * i as f64);
        assert_eq!(is(p), t.is_in_volume(p, 0.0), "{} m from its middle", 0.5 * i as f64);
        inside += is(p) as u32;
    }
    assert!(inside > 0, "the middle of the cave is not in it");
    assert!(!is(up(-200.0)) && !is(up(200.0)));
    assert!(!is([f64::NAN; 3]) && !is([0.0; 3]) && !unsafe { nt_in_cave(h, null()) });
    unsafe { nt_close(h) };
}

fn openings(h: *mut Handle) -> Vec<NtKey> {
    let mut keys = vec![key(0, 0, 0, 0); 256];
    let n = unsafe { nt_openings(h, keys.as_mut_ptr(), 256) };
    keys.truncate(n as usize);
    keys
}

/// The cave as KSP is given it, with the patches round its opening: together
/// they have no edge but the skirts' feet and the patches' own sides, on the
/// ground as it was and as it is changed.
#[test]
fn a_cave_closes_with_the_patches_round_its_opening() {
    let h = open("Mun", 6);
    let mut v = MaybeUninit::uninit();
    assert_eq!(unsafe { nt_volumes(h, v.as_mut_ptr(), 1) }, 1);
    let v: NtVolume = unsafe { v.assume_init() };
    let skylight = v.opening;
    for list in [vec![], vec![crater(1, skylight, 30.0)], vec![crater(1, skylight, 30.0), crater(2, nova_terrain::math::direction(5.27, 31.5), 25.0)]] {
        edit(h, &list);
        let cave = key(VOLUME, 0, 0, 0);
        for e in &list {
            assert_eq!(unsafe { nt_touches(h, e.to_bytes().as_ptr(), cave) }, 2);
        }
        let cave = build(h, cave);
        assert!(cave.0.len() > 1 << 16, "the test is of a mesh with many vertices");
        let open = openings(h);
        assert!(!open.is_empty());
        // Places in whole millimetres, in Unity's axes about the volume.
        let centre = v.centre;
        let at = |m: &Mesh, i: u32| -> [i64; 3] {
            let p = m.0[i as usize].position;
            let c = [m.2[0], m.2[2], m.2[1]];
            let o = [centre[0], centre[2], centre[1]];
            std::array::from_fn(|a| ((c[a] - o[a] + p[a] as f64) * 200.0).round() as i64)
        };
        let near = |a: [i64; 3], b: [i64; 3]| (0..3).all(|c| (a[c] - b[c]).abs() <= 1);
        // The cave's own open edges are its rim.
        let edges = |m: &Mesh| {
            let mut n = std::collections::HashMap::new();
            for t in m.1.chunks(3) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *n.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                }
            }
            n.into_iter().filter(|(_, n)| *n == 1).map(|(e, _)| e).collect::<Vec<_>>()
        };
        let rim: Vec<[[i64; 3]; 2]> = edges(&cave).into_iter().map(|(a, b)| [at(&cave, a), at(&cave, b)]).collect();
        assert!(rim.len() > 60, "{} edges", rim.len());
        // Every one of them is a side of a triangle of a patch.
        let patches: Vec<Mesh> = open.iter().map(|k| build(h, *k)).collect();
        // One that is all inside the hole is not one that failed: it has its
        // vertices and no triangle, and the client must not make a mesh of it.
        assert!(patches.iter().all(|m| !m.0.is_empty()));
        assert!(patches.iter().any(|m| m.1.is_empty()), "no patch lies in the hole altogether");
        let mut sides = Vec::new();
        for m in &patches {
            let skirts = m.1.iter().position(|i| *i as usize >= (CELLS + 1) * (CELLS + 1)).unwrap_or(m.1.len()) / 3 * 3;
            for t in m.1[..skirts].chunks(3) {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    sides.push([at(m, a), at(m, b)]);
                }
            }
            // And nothing hangs across the hole: each skirt is under a side.
            let ground: HashSet<(u32, u32)> = m.1[..skirts].chunks(3).flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).flat_map(|(a, b)| [(a, b), (b, a)]).collect();
            for t in m.1[skirts..].chunks(6) {
                assert!(ground.contains(&(t[0], t[1])), "a skirt under no ground");
            }
        }
        for [a, b] in &rim {
            assert!(sides.iter().any(|[c, d]| (near(*a, *c) && near(*b, *d)) || (near(*a, *d) && near(*b, *c))), "the edge {a:?} {b:?} is the cave's alone");
        }
    }
    unsafe { nt_close(h) };
}

fn poll_relief(h: *mut Handle) -> Option<ReliefView> {
    let mut out = MaybeUninit::uninit();
    unsafe { nt_poll_relief(h, out.as_mut_ptr()).then(|| out.assume_init()) }
}
fn wait_relief(h: *mut Handle) -> ReliefView {
    let start = Instant::now();
    loop {
        if let Some(r) = poll_relief(h) {
            return r;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "no answer");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn textures(r: &ReliefView) -> [Vec<u8>; 2] {
    [r.colour, r.lean].map(|p| unsafe { std::slice::from_raw_parts(p, r.bytes as usize) }.to_vec())
}

/// A patch's mesh and its relief are asked for apart, and neither poll takes
/// the other's.
#[test]
fn reliefs_and_meshes_are_answered_each_by_its_own_poll() {
    let h = open("Kerbin", 2);
    let keys: Vec<NtKey> = (0..4).map(|i| key(i, 6, 20 + i, 30)).collect();
    for k in &keys {
        for _ in 0..3 {
            assert!(unsafe { nt_request_relief(h, *k, 1.0) });
        }
        assert!(unsafe { nt_request(h, *k, 0.0) });
    }
    let all: HashSet<_> = keys.iter().map(|k| (k.face, k.x)).collect();
    let meshes: HashSet<_> = keys.iter().map(|_| wait(h)).map(|m| (m.key.face, m.key.x)).collect();
    let mut reliefs = HashSet::new();
    for _ in &keys {
        let r = wait_relief(h);
        assert_eq!(r.bytes as usize, nova_terrain_ffi::relief::BYTES);
        assert!(reliefs.insert((r.key.face, r.key.x)), "answered twice");
        assert!(unsafe { nt_release(h, r.id) });
        assert!(!unsafe { nt_release(h, r.id) }, "released twice");
    }
    assert_eq!((&meshes, &reliefs), (&all, &all));
    assert!(poll(h).is_none() && poll_relief(h).is_none());
    unsafe { nt_close(h) };
}

#[test]
fn meshes_that_wait_are_made_before_reliefs() {
    let h = open("Mun", 1);
    // The one thread is kept busy while the rest is asked for.
    assert!(unsafe { nt_request(h, key(0, 2, 0, 0), 9.0) });
    for i in 0..3 {
        assert!(unsafe { nt_request_relief(h, key(1, 5, i, 0), 100.0) });
    }
    for i in 0..3 {
        assert!(unsafe { nt_request(h, key(2, 5, i, 0), 0.0) });
    }
    // One relief may have been begun before the meshes were asked for.
    let r = wait_relief(h);
    let second = wait_relief(h);
    let made = std::iter::from_fn(|| poll(h)).count();
    assert_eq!(made, 4, "a mesh waited behind reliefs");
    for id in [r.id, second.id] {
        unsafe { nt_release(h, id) };
    }
    unsafe { nt_close(h) };
}

#[test]
fn a_relief_nobody_has_is_refused() {
    let h = open("Kerbin", 1);
    let finest = recipe::by_name("Kerbin").unwrap().max_level as u32;
    for k in [key(0, finest, 0, 0), key(0, finest - 1, 0, 0), key(6, 3, 0, 0), key(0, 3, 8, 0)] {
        assert!(!unsafe { nt_request_relief(h, k, 0.0) }, "{k:?}");
    }
    unsafe { nt_close(h) };
}

/// The relief of ground that has an edit in it is the edited ground's, also
/// when it was asked for before the edit.
#[test]
fn a_relief_is_of_the_ground_as_it_is_now() {
    let mun = recipe::by_name("Mun").unwrap();
    let k = PatchKey { face: 1, level: 7, x: 40, y: 50 };
    let e = crater(1, k.centre(), 2_000.0);
    let nk = key(k.face as u32, k.level as u32, k.x, k.y);
    let after = nova_terrain_ffi::relief::relief(&Terrain::new(mun, vec![e]), k);
    let h = open("Mun", 1);
    assert!(unsafe { nt_request_relief(h, nk, 0.0) });
    let before = wait_relief(h);
    let old = textures(&before);
    unsafe { nt_release(h, before.id) };
    assert!(unsafe { nt_request_relief(h, nk, 0.0) });
    edit(h, &[e]);
    assert!(unsafe { nt_request_relief(h, nk, 0.0) });
    let now = wait_relief(h);
    let new = textures(&now);
    assert_ne!(old, new);
    assert!(new == [after.colour, after.lean], "a relief of ground that is no more");
    unsafe { nt_release(h, now.id) };
    unsafe { nt_close(h) };
}
