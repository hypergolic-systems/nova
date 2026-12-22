//! What holds of changes to the ground.

use nova_terrain::math::{add, cross, direction, hash, normalize, scale, unit, V};
use nova_terrain::{recipe, Edit, EditError, EditShape, PatchKey, Terrain};

fn mun(edits: Vec<Edit>) -> Terrain {
    Terrain::new(recipe::mun(), edits)
}
fn crater(id: u64, dir: V, radius_m: f64, depth_m: f64) -> Edit {
    Edit { id, dir, shape: EditShape::Crater { radius_m, depth_m } }
}
fn flatten(id: u64, dir: V, radius_m: f64, height_m: f64) -> Edit {
    Edit { id, dir, shape: EditShape::Flatten { radius_m, height_m } }
}
fn mound(id: u64, dir: V, radius_m: f64, height_m: f64) -> Edit {
    Edit { id, dir, shape: EditShape::Mound { radius_m, height_m } }
}
/// The place `east`, `north` metres from `dir`.
fn beside(t: &Terrain, dir: V, east: f64, north: f64) -> V {
    let e = normalize([-dir[1], dir[0], 0.0]);
    let r = t.planet().radius_m;
    normalize(add(dir, add(scale(e, east / r), scale(cross(dir, e), north / r))))
}
fn apart(t: &Terrain, a: V, b: V) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() * t.planet().radius_m
}
/// Inside a face, on a cube's edge, at its corner, and by the pole.
fn places() -> [V; 4] {
    [direction(6.0, 20.0), normalize([1.0, 1.0, 0.2]), normalize([1.0, -1.0, 1.0]), normalize([1e-4, 0.0, 1.0])]
}
fn shapes(t: &Terrain, dir: V) -> [Edit; 3] {
    [crater(1, dir, 40.0, 15.0), flatten(1, dir, 90.0, t.height(dir) + 10.0), mound(1, dir, 80.0, 25.0)]
}

#[test]
fn an_edit_changes_nothing_beyond_its_reach() {
    let bare = mun(vec![]);
    for dir in places() {
        for e in shapes(&bare, dir) {
            let t = mun(vec![e]);
            assert_ne!(t.height(dir), bare.height(dir), "{e:?} does nothing");
            let mut before = 0.0;
            for i in 0..=600 {
                let d = e.reach_m() * i as f64 / 400.0;
                let at = beside(&bare, dir, 0.6 * d, 0.8 * d);
                let change = t.height(at) - bare.height(at);
                if apart(&bare, at, dir) >= e.reach_m() {
                    assert_eq!(t.sample(at, 0.0).material, bare.sample(at, 0.0).material);
                    assert_eq!(change, 0.0, "{e:?} at {d} m");
                }
                if i > 0 {
                    // No step anywhere, and least of all where it ends.
                    let step = (change - before) as f64;
                    let slope = step.abs() / (e.reach_m() / 400.0);
                    assert!(slope < 6.0, "{e:?} steps by {step} m at {d} m");
                    if (0.996..1.004).contains(&(d / e.reach_m())) {
                        assert!(slope < 0.08, "{e:?} is not smooth where it ends: {slope}");
                    }
                }
                before = change;
            }
        }
    }
}

#[test]
fn edits_make_what_they_say() {
    let bare = mun(vec![]);
    let dir = direction(3.0, 25.0);
    let h = bare.height(dir);
    assert!((mun(vec![crater(1, dir, 50.0, 20.0)]).height(dir) - (h - 20.0)).abs() < 1e-9);
    assert!((mun(vec![mound(1, dir, 50.0, 20.0)]).height(dir) - (h + 20.0)).abs() < 1e-9);
    let flat = mun(vec![flatten(1, dir, 100.0, -900.0)]);
    for (e, n) in [(0.0, 0.0), (55.0, 0.0), (-30.0, 45.0)] {
        assert!((flat.height(beside(&bare, dir, e, n)) + 900.0).abs() < 1e-9);
    }
}

#[test]
fn edits_apply_in_id_order_whatever_order_they_came_in() {
    let bare = mun(vec![]);
    let dir = direction(6.0, 20.0);
    let h = bare.height(dir);
    let edits = [mound(3, dir, 300.0, 50.0), flatten(5, dir, 100.0, h), crater(9, dir, 20.0, 8.0), crater(12, dir, 1_000.0, 100.0)];
    let there = beside(&bare, dir, 14.0, -9.0);
    let sorted = mun(edits.to_vec());
    assert!((sorted.height(dir) - (h - 108.0)).abs() < 1e-9, "flat, then dug twice");
    for order in [[3, 1, 0, 2], [1, 0, 3, 2], [2, 3, 1, 0]] {
        let all = mun(order.map(|i| edits[i]).to_vec());
        let one_by_one = order.iter().fold(bare.clone(), |t, i| t.with_edit(edits[*i]).0);
        for t in [all, one_by_one] {
            assert_eq!(t.edits(), sorted.edits());
            assert_eq!(t.height(there).to_bits(), sorted.height(there).to_bits());
        }
    }
    // With ids the other way about it is other ground.
    assert_ne!(mun(vec![crater(1, dir, 20.0, 8.0), flatten(5, dir, 100.0, h)]).height(dir), mun(vec![crater(9, dir, 20.0, 8.0), flatten(5, dir, 100.0, h)]).height(dir));
}

/// Edits of every size, close enough together to overlap.
fn many(t: &Terrain, n: u64) -> Vec<Edit> {
    (0..n)
        .map(|i| {
            let u = |k| unit(hash(77, i as i64, 0, 0), k);
            let dir = beside(t, places()[(i % 4) as usize], 4_000.0 * (u(0) - 0.5), 4_000.0 * (u(1) - 0.5));
            let size = 2.0 * libm::pow(500.0, u(2));
            match i % 3 {
                0 => crater(i, dir, size, 0.3 * size),
                1 => flatten(i, dir, size, t.height(dir) + 20.0 * (u(3) - 0.5)),
                _ => mound(i, dir, size, 0.3 * size),
            }
        })
        .collect()
}

#[test]
fn finding_edits_by_place_misses_none() {
    let bare = mun(vec![]);
    let edits = many(&bare, 400);
    let all = mun(edits.clone());
    let mut met = 0;
    for i in 0..400 {
        let u = |k| unit(hash(5, i, 0, 0), k);
        let at = beside(&bare, places()[(i % 4) as usize], 4_500.0 * (u(0) - 0.5), 4_500.0 * (u(1) - 0.5));
        let here: Vec<Edit> = edits.iter().copied().filter(|e| apart(&bare, at, e.dir) < e.reach_m()).collect();
        met += here.len();
        // Each by itself is found there, however near a patch's side.
        for e in here.iter().filter(|e| apart(&bare, at, e.dir) < 0.9 * e.reach_m()) {
            assert_ne!(mun(vec![*e]).height(at), bare.height(at), "{e:?} is not found {} m away", apart(&bare, at, e.dir));
        }
        // Those that reach the place, each given to a terrain of its own
        // order: the same bits.
        for spacing in [0.0, 40.0] {
            assert_eq!(all.sample(at, spacing).height_m.to_bits(), mun(here.clone()).sample(at, spacing).height_m.to_bits());
        }
    }
    assert!(met > 400, "only {met}: nothing overlapped");
}

#[test]
fn what_a_coarse_level_leaves_out_of_an_edit_is_counted() {
    let bare = mun(vec![]);
    let edits = many(&bare, 200);
    let t = mun(edits.clone());
    for e in &edits {
        for (x, y) in [(0.0, 0.0), (0.4, 0.3), (-0.9, 0.2)] {
            let at = beside(&bare, e.dir, x * e.reach_m(), y * e.reach_m());
            let fine = t.height(at);
            for spacing in [3.0, 12.0, 100.0, 900.0, 20_000.0] {
                let s = t.sample(at, spacing);
                assert!((s.height_m - fine).abs() <= s.omitted_m + 1e-6, "{e:?} at {spacing} m: {} off, {} left out", s.height_m - fine, s.omitted_m);
            }
        }
    }
    // Smaller than the spacing: not drawn, and said to be left out, even
    // where it falls between a patch's vertices.
    let dir = direction(6.0, 20.02);
    let t = mun(vec![crater(1, dir, 20.0, 700.0)]);
    let k = PatchKey::containing(dir, 5);
    let (with, without) = (t.patch(k), bare.patch(k));
    assert_eq!(with.positions, without.positions);
    assert!(with.error_m >= 700.0 && with.error_m > without.error_m, "{} and {}", with.error_m, without.error_m);
}

fn check_changes(bare: &Terrain, e: Edit) {
    let finest = bare.planet().max_level;
    let (t, changed) = bare.with_edit(e);
    assert!(changed.windows(2).all(|w| w[0] < w[1]) && changed.iter().all(|k| k.is_valid() && k.level == finest));
    let mut idle = 0;
    for level in [finest, finest - 1, finest - 3, 6, 0] {
        // Half as far again as it reaches.
        let mut near: Vec<PatchKey> = Vec::new();
        for i in -9..=9 {
            for j in -9..=9 {
                let step = e.reach_m() / 6.0;
                near.push(PatchKey::containing(beside(bare, e.dir, i as f64 * step, j as f64 * step), level));
            }
        }
        if level == finest {
            near.extend(&changed);
        }
        near.sort_unstable();
        near.dedup();
        for k in near {
            let (a, b) = (bare.patch(k), t.patch(k));
            let differs = a.positions != b.positions || a.normals != b.normals || a.material != b.material || a.morph != b.morph;
            assert!(!differs || t.edit_touches(&e, k), "{e:?} changes {k:?}");
            if level == finest {
                assert_eq!(t.edit_touches(&e, k), changed.contains(&k));
                idle += (changed.contains(&k) && !differs) as usize;
            }
        }
    }
    // And not many that it does not change.
    assert!(idle * 4 <= changed.len(), "{e:?}: {idle} of {} are as they were", changed.len());
}

#[test]
fn every_patch_an_edit_changes_is_told() {
    let bare = mun(vec![]);
    let work: Vec<Edit> = places().iter().flat_map(|dir| shapes(&bare, *dir)).collect();
    std::thread::scope(|s| {
        for e in &work {
            s.spawn(|| check_changes(&bare, *e));
        }
    });
    let small = crater(1, places()[0], 10.0, 4.0);
    assert!(!bare.edit_touches(&small, PatchKey::containing(small.dir, 4)), "ten metres on a patch 25 km wide");
}

#[test]
fn an_edit_with_a_known_id_replaces_it() {
    let bare = mun(vec![]);
    let (a, b) = (crater(4, places()[0], 40.0, 15.0), crater(4, beside(&bare, places()[0], 900.0, 0.0), 30.0, 9.0));
    let (t, first) = bare.with_edit(a);
    let (t, both) = t.with_edit(b);
    assert_eq!(t.edits(), [b]);
    assert_eq!(t.height(a.dir), bare.height(a.dir));
    assert!(first.iter().all(|k| both.contains(k)) && bare.with_edit(b).1.iter().all(|k| both.contains(k)));
}

#[test]
fn edits_keep_the_ground_within_the_planets_relief() {
    let bare = mun(vec![]);
    let dir = places()[0];
    let t = mun((0..5).map(|i| mound(i, dir, 4_000.0, 9_000.0)).collect());
    assert!(t.height(dir) <= t.planet().max_relief_m);
    assert!(t.height(dir) > bare.height(dir));
}

#[test]
fn bytes_come_back_as_the_same_edit() {
    let bare = mun(vec![]);
    for e in many(&bare, 60) {
        assert_eq!(Edit::from_bytes(&e.to_bytes()), Some(e));
    }
}

#[test]
fn malformed_bytes_are_refused_and_never_panic() {
    let bare = mun(vec![]);
    let good = shapes(&bare, places()[0]);
    for e in good {
        let bytes = e.to_bytes();
        for n in 0..bytes.len() {
            assert_eq!(Edit::from_bytes(&bytes[..n]), None);
        }
        assert_eq!(Edit::from_bytes(&[&bytes[..], &[0]].concat()), None);
        for tag in [0, 4, 255] {
            let mut b = bytes;
            b[0] = tag;
            assert_eq!(Edit::from_bytes(&b), None);
        }
        for at in (9..Edit::BYTES).step_by(8) {
            for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300] {
                let mut b = bytes;
                b[at..at + 8].copy_from_slice(&v.to_le_bytes());
                assert_eq!(Edit::from_bytes(&b), None);
            }
        }
    }
    for e in [crater(1, [0.0; 3], 5.0, 1.0), crater(1, [2.0, 0.0, 0.0], 5.0, 1.0), crater(1, [1.0, 0.0, 0.0], 0.0, 1.0), crater(1, [1.0, 0.0, 0.0], -5.0, 1.0), mound(1, [1.0, 0.0, 0.0], 5.0, -1.0), crater(1, [1.0, 0.0, 0.0], 1e6, 1.0)] {
        assert_eq!(Edit::from_bytes(&e.to_bytes()), None, "{e:?}");
        // And if one reaches a terrain some other way, it is no ground.
        let (t, changed) = bare.with_edit(e);
        assert!(t.edits().is_empty() && changed.is_empty() && mun(vec![e]).edits().is_empty());
    }
    // Whatever bytes come, the answer is a usable edit or none.
    for i in 0..50_000i64 {
        let mut b = good[i as usize % 3].to_bytes();
        for k in 0..3 {
            let h = hash(9, i, k, 0);
            b[(h % 49) as usize] = (h >> 32) as u8;
        }
        if let Some(e) = Edit::from_bytes(&b) {
            assert!(e.is_valid() && e.reach_m().is_finite());
        }
    }
}

#[test]
fn an_edit_too_small_to_draw_is_refused_with_a_reason() {
    let t = mun(vec![]);
    let dir = places()[0];
    let least = t.least_edit_radius_m();
    let small = t.check_edit(&crater(1, dir, least * 0.99, 1.0));
    assert_eq!(small, Err(EditError::TooSmall { least_m: least }));
    assert!(small.unwrap_err().to_string().contains(&format!("{least:.1} m")));
    assert_eq!(t.check_edit(&crater(1, dir, -4.0, 1.0)), Err(EditError::Malformed));
    // The least that is allowed is wholly drawn.
    for e in [crater(1, dir, least, 1.0), mound(1, dir, least, 1.0), flatten(1, dir, least, t.height(dir) + 1.0)] {
        assert_eq!(t.check_edit(&e), Ok(()));
        assert!(((mun(vec![e]).height(dir) - t.height(dir)).abs() - 1.0).abs() < 1e-9);
    }
}

#[test]
fn a_patch_counts_every_edit_it_leaves_out_of_one_place() {
    let bare = mun(vec![]);
    let dir = direction(6.0, 20.02);
    let k = PatchKey::containing(dir, 5);
    let t = mun(vec![crater(1, dir, 20.0, 700.0), crater(2, dir, 25.0, 900.0), flatten(3, dir, 30.0, bare.height(dir) + 4_000.0)]);
    let off = (t.height(dir) - bare.height(dir)).abs();
    assert!(off > 3_999.0 && t.patch(k).error_m as f64 >= off);
    // And no more than they could make together with what the recipe does.
    assert!((t.patch(k).error_m - bare.patch(k).error_m) < 700.0 + 900.0 + 8_000.0);
    let dug = mun(vec![crater(1, dir, 20.0, 700.0), crater(2, dir, 25.0, 900.0)]);
    assert!(dug.patch(k).error_m >= 1_600.0);
}
