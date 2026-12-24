//! What holds of the ground everywhere, whatever the recipe.

use nova_terrain::{math, recipe, PatchKey, Side, Terrain};

/// Directions spread evenly over the sphere, with the places a cube-sphere
/// goes wrong at: poles, face centres, cube edges and corners.
fn directions(n: usize) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for x in [-1.0, 0.0, 1.0] {
        for y in [-1.0, 0.0, 1.0] {
            for z in [-1.0, 0.0, 1.0f64] {
                let l = (x * x + y * y + z * z).sqrt();
                if l > 0.0 {
                    out.push([x / l, y / l, z / l]);
                }
            }
        }
    }
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    for i in 0..n {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
        let r = (1.0 - z * z).sqrt();
        let a = golden * i as f64;
        out.push([r * a.cos(), r * a.sin(), z]);
    }
    out
}

fn terrains() -> Vec<Terrain> {
    recipe::all().into_iter().map(|p| Terrain::new(p, Vec::new())).collect()
}

#[test]
fn noise_is_continuous() {
    // Across cell boundaries as well as inside cells, no steeper than its
    // own gradient bound.
    for i in 0..4000 {
        let x = i as f64 * 0.013 - 26.0;
        let a = math::noise(7, [x, 0.37 * x, -1.7 + 0.11 * x]);
        let b = math::noise(7, [x + 1e-6, 0.37 * x, -1.7 + 0.11 * x]);
        assert!((a - b).abs() < 1e-5, "a jump at {x}: {a} to {b}");
        assert!(a.abs() <= 1.0, "{a} is beyond noise's range");
    }
}

#[test]
fn sample_is_finite_everywhere() {
    for t in terrains() {
        for d in directions(10_000) {
            let s = t.sample(d, 0.0);
            assert!(s.height_m.is_finite(), "{} at {d:?}", t.planet().name);
            assert!(s.height_m.abs() <= t.planet().max_relief_m, "{} is {} m at {d:?}", t.planet().name, s.height_m);
            let sum: f32 = s.material.iter().sum();
            assert!((sum - 1.0).abs() < 1e-4 && s.material.iter().all(|w| *w >= 0.0), "materials {:?}", s.material);
        }
    }
}

#[test]
fn a_coarse_sample_is_within_its_omitted_amplitude() {
    for t in terrains() {
        for d in directions(1500) {
            let fine = t.height(d);
            for spacing in [5.0, 50.0, 500.0, 5_000.0, 50_000.0] {
                let s = t.sample(d, spacing);
                let off = (s.height_m - fine).abs();
                assert!(off <= s.omitted_m + 1e-6, "{} at {d:?}, spacing {spacing}: {off} m off, {} m left out", t.planet().name, s.omitted_m);
            }
        }
    }
}

#[test]
fn neighbours_are_mutual_on_every_side_and_face() {
    for face in 0..6 {
        for level in 0..4u8 {
            let n = 1u32 << level;
            for x in 0..n {
                for y in 0..n {
                    let k = PatchKey { face, level, x, y };
                    for side in Side::ALL {
                        let o = k.neighbour(side);
                        assert_ne!(o, k);
                        assert_eq!(o.level, level);
                        assert!(o.x < n && o.y < n && o.face < 6);
                        assert!(Side::ALL.iter().any(|s| o.neighbour(*s) == k), "{k:?} over {side:?} is {o:?}, which does not lead back");
                    }
                }
            }
        }
    }
}

#[test]
fn a_patch_is_its_childrens_parent() {
    let k = PatchKey { face: 3, level: 5, x: 17, y: 30 };
    for c in k.children() {
        assert_eq!(c.parent(), Some(k));
    }
    assert_eq!(PatchKey { face: 0, level: 0, x: 0, y: 0 }.parent(), None);
}
