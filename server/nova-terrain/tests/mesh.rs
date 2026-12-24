//! What holds of a patch's mesh, and between patches.

use nova_terrain::{recipe, PatchKey, PatchMesh, Side, Terrain, CELLS};

const N: usize = CELLS + 1;

fn terrains() -> Vec<Terrain> {
    recipe::all().into_iter().map(|p| Terrain::new(p, Vec::new())).collect()
}
fn world(m: &PatchMesh, i: usize) -> [f64; 3] {
    std::array::from_fn(|k| m.centre[k] + m.positions[i][k] as f64)
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}
fn edge(side: Side) -> Vec<usize> {
    (0..N)
        .map(|t| match side {
            Side::XMinus => t * N,
            Side::XPlus => t * N + N - 1,
            Side::YMinus => t,
            Side::YPlus => (N - 1) * N + t,
        })
        .collect()
}
/// Patches at a cube's corner, on its edge, inside a face, at every depth.
fn keys(t: &Terrain) -> Vec<PatchKey> {
    let mut out = Vec::new();
    for level in [0, 1, 4, t.planet().max_level] {
        let n = 1u32 << level;
        for face in 0..6 {
            for (x, y) in [(0, 0), (n - 1, n - 1), (n / 2, 0), (0, n / 3), (n / 2, n / 3)] {
                out.push(PatchKey { face, level, x, y });
            }
        }
    }
    out
}

/// `check` on every one of the keys of every planet, shared out over threads.
fn everywhere(check: impl Fn(&Terrain, PatchKey) + Sync) {
    let work: Vec<(Terrain, PatchKey)> = terrains().into_iter().flat_map(|t| keys(&t).into_iter().map(move |k| (t.clone(), k)).collect::<Vec<_>>()).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().min(12)) {
            s.spawn(|| {
                while let Some((t, k)) = work.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    check(t, *k);
                }
            });
        }
    });
}

#[test]
fn shared_edges_are_the_same_points() {
    everywhere(|t, k| {
        let a = t.patch(k);
        for side in Side::ALL {
            let b = t.patch(k.neighbour(side));
            // Both are stored in single precision about their centres.
            let tolerance = 4.0 * f32::EPSILON as f64 * (a.bounds_m + b.bounds_m) as f64;
            let rims: Vec<[f64; 3]> = Side::ALL.iter().flat_map(|s| edge(*s)).map(|i| world(&b, i)).collect();
            for i in edge(side) {
                let p = world(&a, i);
                let nearest = rims.iter().map(|q| distance(p, *q)).fold(f64::MAX, f64::min);
                assert!(nearest <= tolerance, "{} {k:?} over {side:?}: {nearest} m apart", t.planet().name);
            }
        }
    });
}

#[test]
fn morph_lies_on_the_parent() {
    everywhere(|t, k| {
        if k.level == 0 {
            return;
        }
        let (child, parent) = (t.patch(k), t.patch(k.parent().unwrap()));
        let (ox, oy) = ((k.x % 2) as usize * CELLS / 2, (k.y % 2) as usize * CELLS / 2);
        let tolerance = 4.0 * f32::EPSILON as f64 * (child.bounds_m + parent.bounds_m) as f64;
        for j in (0..N).step_by(2) {
            for i in (0..N).step_by(2) {
                let m = child.morph[j * N + i];
                let at = std::array::from_fn(|c| child.centre[c] + m[c] as f64);
                let d = distance(at, world(&parent, (oy + j / 2) * N + ox + i / 2));
                assert!(d <= tolerance, "{k:?} ({i}, {j}): {d} m off its parent");
                // Lit as its parent too, so that nothing shows at a swap.
                let (n, own) = (child.morph_normals[j * N + i], parent.normals[(oy + j / 2) * N + ox + i / 2]);
                let off = distance(n.map(f64::from), own.map(f64::from));
                assert!(off < 1e-3, "{k:?} ({i}, {j}): its normal is {off} from its parent's");
            }
        }
    });
}

#[test]
fn a_patch_is_the_same_on_any_thread() {
    let t = &terrains()[1];
    let k = PatchKey { face: 2, level: 9, x: 200, y: 311 };
    let here = t.patch(k);
    std::thread::scope(|s| {
        for h in (0..8).map(|_| s.spawn(|| t.patch(k))).collect::<Vec<_>>() {
            assert_eq!(h.join().unwrap(), here);
        }
    });
}

#[test]
fn finest_vertices_are_the_height_query() {
    for t in terrains() {
        let level = t.planet().max_level;
        assert!(t.spacing(level) <= 2.5, "{}: {} m between the finest vertices", t.planet().name, t.spacing(level));
        let k = PatchKey { face: 4, level, x: 1234, y: 777 };
        let m = t.patch(k);
        for (i, j) in [(0, 0), (7, 21), (32, 32)] {
            let p = world(&m, j * N + i);
            let r = distance(p, [0.0; 3]);
            let h = t.height(k.direction(i as i64, j as i64));
            assert!((r - t.planet().radius_m - h).abs() < 1e-3);
        }
    }
}

#[test]
fn triangles_and_normals_face_the_sky() {
    everywhere(|t, k| {
        let m = t.patch(k);
        for tri in &m.triangles {
            let [a, b, c] = tri.map(|i| world(&m, i as usize));
            let (u, v): ([f64; 3], [f64; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            assert!((0..3).map(|i| n[i] * a[i]).sum::<f64>() > 0.0, "{k:?} has a triangle facing down");
        }
        for (i, n) in m.normals.iter().enumerate() {
            let p = world(&m, i);
            assert!((0..3).map(|c| n[c] as f64 * p[c]).sum::<f64>() > 0.0);
            assert!((n.iter().map(|c| c * c).sum::<f32>() - 1.0).abs() < 1e-3);
        }
    });
}
