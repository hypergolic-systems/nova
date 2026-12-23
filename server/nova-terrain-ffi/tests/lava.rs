//! Lava through the C functions, as the renderer has it.

use std::ffi::CString;
use std::mem::{size_of, MaybeUninit};
use std::ptr::null_mut;

use nova_terrain::{recipe, Edit, EditShape, PatchKey, Terrain, CELLS};
use nova_terrain_ffi::*;

fn open(name: &str) -> *mut Handle {
    let name = CString::new(name).unwrap();
    unsafe { nt_open(name.as_ptr(), 2) }
}
fn mesh(h: *mut Handle, k: PatchKey) -> MeshView {
    assert!(unsafe { nt_request(h, k.into(), 1.0) });
    let mut out = MaybeUninit::uninit();
    while !unsafe { nt_poll(h, out.as_mut_ptr()) } {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    unsafe { out.assume_init() }
}
fn lava(h: *mut Handle, id: u64) -> Option<LavaView> {
    let mut out = MaybeUninit::uninit();
    unsafe { nt_mesh_lava(h, id, out.as_mut_ptr()).then(|| out.assume_init()) }
}
fn nodes(h: *mut Handle) -> Vec<NtLavaNode> {
    let n = unsafe { nt_lava_nodes(h, null_mut(), 0) };
    let mut out = vec![NtLavaNode::default(); n as usize];
    assert_eq!(unsafe { nt_lava_nodes(h, out.as_mut_ptr(), n) }, n);
    out
}

#[test]
fn a_mesh_of_the_flow_brings_its_lava() {
    assert_eq!((size_of::<NtLavaVertex>(), size_of::<NtLavaNode>()), (48, 64));
    let h = open("Kerbin");
    let t = Terrain::new(recipe::kerbin(), Vec::new());
    let line = nodes(h);
    for level in [6, 10, 14] {
        for n in line.iter().step_by(40) {
            let k = PatchKey::containing(n.direction, level);
            let m = mesh(h, k);
            let l = lava(h, m.mesh_id).expect("lava on it");
            assert_eq!(l.vertex_count, m.vertex_count);
            let (of, all, hot) = unsafe { (std::slice::from_raw_parts(l.vertices, l.vertex_count as usize), std::slice::from_raw_parts(m.indices.cast::<u16>(), m.index_count as usize), std::slice::from_raw_parts(l.indices, l.index_count as usize)) };
            let own = unsafe { std::slice::from_raw_parts(m.vertices, m.vertex_count as usize) };
            let made = t.patch_lava(k).unwrap();
            for (a, b) in of.iter().zip(&made) {
                assert_eq!((a.flow, a.edge_m, a.along_m), ([b.flow[0], b.flow[2], b.flow[1]], b.edge_m, b.along_m));
            }
            // A skirt's vertices have what the ground's above them has: the
            // same material marks the same place.
            for (i, v) in own.iter().enumerate().skip((CELLS + 1) * (CELLS + 1)) {
                assert!(own[..(CELLS + 1) * (CELLS + 1)].iter().zip(of).any(|(o, l)| o.normal == v.normal && o.morph == v.morph && *l == of[i]), "a skirt with other lava than its patch");
            }
            // Its triangles are the mesh's, in their order, and none with lava
            // is missing.
            let there = |t: &[u16]| t.iter().any(|i| of[*i as usize].edge_m > 0.0 || of[*i as usize].parents_edge_m > 0.0);
            let want: Vec<u16> = all.chunks(3).filter(|t| there(t)).flatten().copied().collect();
            assert!(!want.is_empty() && want == hot);
            assert!(unsafe { nt_release(h, m.mesh_id) });
            assert!(lava(h, m.mesh_id).is_none(), "lava of a mesh let go");
        }
    }
    unsafe { nt_close(h) };
}

#[test]
fn ground_with_no_lava_says_so() {
    for name in ["Kerbin", "Mun"] {
        let h = open(name);
        let m = mesh(h, PatchKey { face: 2, level: 9, x: 200, y: 311 });
        assert!(lava(h, m.mesh_id).is_none() && lava(h, 999).is_none());
        assert_eq!(nodes(h).is_empty(), name == "Mun");
        assert!(!unsafe { nt_mesh_lava(h, m.mesh_id, null_mut()) } && !unsafe { nt_mesh_lava(null_mut(), 1, null_mut()) });
        assert_eq!(unsafe { nt_lava_nodes(null_mut(), null_mut(), 0) }, 0);
        unsafe { nt_close(h) };
    }
}

#[test]
fn a_short_array_of_nodes_is_not_overrun() {
    let h = open("Kerbin");
    let all = nodes(h);
    let mut few = vec![NtLavaNode { stream: 77, ..Default::default() }; 12];
    assert_eq!(unsafe { nt_lava_nodes(h, few.as_mut_ptr(), 10) } as usize, all.len());
    assert_eq!(few[..10], all[..10]);
    assert!(few[10..].iter().all(|n| n.stream == 77));
    assert!(all.iter().any(|n| n.enters_sea == 1 && n.level_m < 0.0));
    unsafe { nt_close(h) };
}

/// Once the ground says it is made, the nodes are of the newest edits, made
/// or undone, with no mesh asked for.
#[test]
fn nodes_follow_the_edits_once_the_ground_is_made() {
    let h = open("Kerbin");
    assert!(unsafe { nt_is_made(h) } && !unsafe { nt_is_made(null_mut()) });
    let bare = nodes(h);
    let edit = Edit { id: 1, dir: bare[bare.len() / 3].direction, shape: EditShape::Crater { radius_m: 120.0, depth_m: 25.0 } };
    for (edits, gone) in [(vec![edit.to_bytes()].concat(), true), (Vec::new(), false)] {
        assert!(unsafe { nt_edit(h, edits.as_ptr(), edits.len()) });
        while !unsafe { nt_is_made(h) } {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let now = nodes(h);
        assert_eq!(now != bare, gone);
        assert_eq!(now.iter().any(|n| n.marks & 2 != 0), gone);
    }
    unsafe { nt_close(h) };
}

/// From afar the lake is cut where its ground is: what is left of it is what
/// the patches have, and a lake no edit touches is said to be whole.
#[test]
fn the_lake_is_cut_as_its_patches_are() {
    const SIDE: usize = 65;
    let h = open("Kerbin");
    let lake = *nodes(h).iter().find(|n| n.marks & IS_LAKE != 0).unwrap();
    let (up, half) = (lake.direction, f64::from(lake.half_width_m));
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: [f64; 3]| a.map(|c| c / a.iter().map(|c| c * c).sum::<f64>().sqrt());
    let east = unit(cross([0.0, 0.0, 1.0], up));
    let north = cross(up, east);
    let ask = || {
        let mut out = vec![f32::NAN; SIDE * SIDE];
        unsafe { nt_lava_lake(h, &up, &east, &north, half, SIDE as u32, out.as_mut_ptr()) }.then_some(out)
    };
    let place = |e: f64, n: f64| unit(std::array::from_fn(|c| up[c] + (east[c] * e + north[c] * n) / 600_000.0));
    assert!(ask().is_none());
    for (dir, shape, cut) in [
        (up, EditShape::Crater { radius_m: 60.0, depth_m: 12.0 }, true),
        (place(200.0, -90.0), EditShape::Crater { radius_m: 100.0, depth_m: 20.0 }, true),
        (place(-120.0, 40.0), EditShape::Mound { radius_m: 90.0, height_m: 15.0 }, true),
        (up, EditShape::Crater { radius_m: 700.0, depth_m: 90.0 }, true),
        (place(3000.0, 0.0), EditShape::Crater { radius_m: 100.0, depth_m: 20.0 }, false),
    ] {
        let edit = Edit { id: 1, dir, shape };
        assert!(unsafe { nt_edit(h, edit.to_bytes().as_ptr(), Edit::BYTES) });
        while !unsafe { nt_is_made(h) } {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let t = Terrain::new(recipe::kerbin(), vec![edit]);
        let left = ask();
        assert_eq!(left.is_some(), cut, "{shape:?}");
        let Some(left) = left else { continue };
        let (mut gone, mut there) = (0, 0);
        for (i, left) in left.iter().enumerate() {
            let at = |k: usize| (2.0 * k as f64 / (SIDE - 1) as f64 - 1.0) * half;
            let (e, n) = (at(i % SIDE), at(i / SIDE));
            // Its shore is not quite round.
            if e.hypot(n) > 0.75 * half {
                continue;
            }
            let near = t.lava_at(place(e, n), 0.0).is_some_and(|m| m.edge_m > 0.0);
            assert_eq!(*left > 0.0, near, "{e:.0} m east and {n:.0} m north of the middle, {shape:?}");
            if near { there += 1 } else { gone += 1 }
        }
        assert!(gone > 0 && (there > 0) == (edit.reach_m() < 1000.0), "{shape:?}: {gone} gone, {there} left");
    }
    assert!(!unsafe { nt_lava_lake(h, &up, &east, &north, half, SIDE as u32, null_mut()) } && !unsafe { nt_lava_lake(null_mut(), &up, &east, &north, half, 3, null_mut()) });
    unsafe { nt_close(h) };
}

/// Two craters over each other in the lake cut what either does; and with one
/// of them removed the lake, from afar and beside, is as if it had never been.
#[test]
fn a_crater_removed_leaves_the_others_hole() {
    const SIDE: usize = 65;
    let h = open("Kerbin");
    let lake = *nodes(h).iter().find(|n| n.marks & IS_LAKE != 0).unwrap();
    let (up, half) = (lake.direction, f64::from(lake.half_width_m));
    let unit = |a: [f64; 3]| a.map(|c| c / a.iter().map(|c| c * c).sum::<f64>().sqrt());
    let east = unit([-up[1], up[0], 0.0]);
    let north = [up[1] * east[2] - up[2] * east[1], up[2] * east[0] - up[0] * east[2], up[0] * east[1] - up[1] * east[0]];
    let crater = |id: u64, e: f64| Edit { id, dir: unit(std::array::from_fn(|c| up[c] + east[c] * e / 600_000.0)), shape: EditShape::Crater { radius_m: 60.0, depth_m: 12.0 } };
    let with = |edits: &[Edit]| {
        let bytes: Vec<u8> = edits.iter().flat_map(Edit::to_bytes).collect();
        assert!(unsafe { nt_edit(h, bytes.as_ptr(), bytes.len()) });
        while !unsafe { nt_is_made(h) } {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut out = vec![f32::NAN; SIDE * SIDE];
        let cut = unsafe { nt_lava_lake(h, &up, &east, &north, half, SIDE as u32, out.as_mut_ptr()) };
        (cut.then_some(out), nodes(h))
    };
    let (one, two) = (crater(1, -40.0), crater(2, 40.0));
    let (first, second, both) = (with(&[one]), with(&[two]), with(&[one, two]));
    let (f, s, b) = (first.0.unwrap(), second.0.clone().unwrap(), both.0.unwrap());
    for i in 0..b.len() {
        assert!(b[i] <= f[i].min(s[i]) && (b[i] < 0.0) >= (f[i].min(s[i]) < 0.0), "place {i}: {} m with both, {} and {} alone", b[i], f[i], s[i]);
    }
    assert!(f.iter().zip(&s).any(|(f, s)| *f < 0.0 && *s < 0.0) && f != s);
    assert!(with(&[two]) == second, "a crater removed left something");
    assert!(with(&[]).0.is_none());
    unsafe { nt_close(h) };
}
