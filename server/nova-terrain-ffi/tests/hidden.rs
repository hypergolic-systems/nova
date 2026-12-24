//! A patch told to be hidden is: between the eye and every point of it there
//! is ground that is drawn, whichever shapes the patches are drawn in.

use std::collections::HashMap;
use std::ffi::CString;
use std::mem::MaybeUninit;

#[path = "../../nova-terrain/tests/common/mod.rs"]
mod common;

use nova_terrain::math::{add, cross, dot, length as len, normalize as norm, scale, sub, V};
use nova_terrain::{recipe, Edit, EditShape, PatchKey, Terrain, CELLS};
use nova_terrain_ffi::*;

struct Drawn {
    key: PatchKey,
    outline: Box<Outline>,
    /// From the planet's centre, in its own shape and in its parent's.
    shapes: [Vec<V>; 2],
    triangles: Vec<[usize; 3]>,
    middle: V,
    reach: f64,
}

/// About what PatchTree draws: fine near the eye, all there is within the
/// horizon. And how near the nearest ground is that is left out, radians.
fn choose(t: &Terrain, eye: V, split: f64) -> (Vec<PatchKey>, f64) {
    let (r, relief) = (t.planet().radius_m, t.planet().max_relief_m);
    let (d, low, high) = (len(eye), r - relief, r + relief);
    let horizon = (d * d - low * low).max(0.0).sqrt() + (high * high - low * low).sqrt();
    let (mut todo, mut out, mut known) = ((0..6).map(PatchKey::root).collect::<Vec<_>>(), Vec::new(), f64::MAX);
    while let Some(k) = todo.pop() {
        let side = PatchKey::side(k.level) * r;
        let dir = k.centre();
        let away = len(sub(eye, scale(dir, r + t.height(dir))));
        if away - side * 0.75 - 2000.0 > horizon {
            known = known.min(dot(dir, norm(eye)).clamp(-1.0, 1.0).acos() - 0.75 * side / r);
        } else if k.level < 2 || (k.level < t.planet().max_level && away < side * split) {
            todo.extend(k.children());
        } else {
            out.push(k);
        }
    }
    (out, known)
}

fn build(h: *mut Handle, keys: &[PatchKey]) -> Vec<Drawn> {
    let mut out = Vec::new();
    unsafe {
        for &k in keys {
            assert!(nt_request(h, k.into(), 0.0));
        }
        let by: HashMap<_, _> = keys.iter().map(|&k| ((k.face as u32, k.level as u32, k.x, k.y), k)).collect();
        while out.len() < keys.len() {
            let mut m = MaybeUninit::<MeshView>::uninit();
            if !nt_poll(h, m.as_mut_ptr()) {
                std::thread::sleep(std::time::Duration::from_micros(100));
                continue;
            }
            let m = m.assume_init();
            let v = std::slice::from_raw_parts(m.vertices, m.vertex_count as usize);
            let place = |morph: f64| v.iter().map(|v| add([0, 2, 1].map(|c| v.position[c] as f64 + morph * v.morph[c] as f64), m.centre)).collect::<Vec<V>>();
            let shapes = [place(0.0), place(1.0)];
            // The skirts too: they close the cracks between shapes.
            let triangles = std::slice::from_raw_parts(m.indices.cast::<u16>(), m.index_count as usize).chunks(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
            let reach = shapes.iter().flatten().map(|&p| len(sub(p, m.centre))).fold(0.0, f64::max);
            out.push(Drawn { key: by[&(m.key.face, m.key.level, m.key.x, m.key.y)], outline: Box::new(*m.outline), shapes, triangles, middle: m.centre, reach });
            nt_release(h, m.mesh_id);
        }
    }
    out
}

fn told(h: *mut Handle, eye: V, about: f64, known: f64, top: f32, drawn: &[Drawn]) -> Vec<bool> {
    let outlines: Vec<*const Outline> = drawn.iter().map(|d| &*d.outline as *const Outline).collect();
    let mut out = vec![9u8; drawn.len()];
    let n = unsafe { nt_hidden(h, eye.as_ptr(), about, known, top, outlines.as_ptr(), drawn.len() as u32, out.as_mut_ptr()) };
    assert_eq!(out.iter().map(|&o| o as u32).sum::<u32>(), n);
    out.into_iter().map(|o| o == 1).collect()
}

/// Whether a triangle, a millimetre larger, is between the two: no nearer to
/// `to` than a centimetre, or a vertex would be behind its own triangles.
fn between(from: V, to: V, [a, b, c]: [V; 3]) -> bool {
    let ray = sub(to, from);
    let (e, f) = (sub(b, a), sub(c, a));
    let p = cross(ray, f);
    let det = dot(e, p);
    if det.abs() < 1e-12 {
        return false;
    }
    let s = sub(from, a);
    let u = dot(s, p) / det;
    let q = cross(s, e);
    let v = dot(ray, q) / det;
    let t = dot(f, q) / det;
    let slack = 1e-3 / len(e).min(len(f)).max(1e-3);
    u > -slack && v > -slack && u + v < 1.0 + slack && t > 0.0 && t < 1.0 - 0.01 / len(ray)
}

/// A triangle as drawn, its front towards the eye: no other is.
fn faces(eye: V, [a, b, c]: [V; 3]) -> bool {
    dot(cross(sub(b, a), sub(c, a)), sub(eye, a)) < 0.0
}

/// Every hidden patch, at `points` of its vertices: what of it is turned to
/// the eye has ground before it that is turned to the eye too, or the rock of
/// a cave: from any place within `about` m of the one it is judged from.
/// Returns how many patches there are, and are hidden.
fn check(planet: &str, h: *mut Handle, t: &Terrain, caves: &[[V; 3]], eye: V, about: f64, points: usize, what: &str) -> [usize; 2] {
    let (keys, known) = choose(t, eye, 1.3);
    let drawn = build(h, &keys);
    let hidden = told(h, eye, about, known, f32::NEG_INFINITY, &drawn);
    let n = hidden.iter().filter(|&&h| h).count();
    println!("{planet} {what}: {n} of {} hidden", drawn.len());
    // Nothing within the eye's own reach is hidden.
    for (d, &is) in drawn.iter().zip(&hidden) {
        assert!(!is || len(sub(d.middle, eye)) > d.reach * 0.5, "{:?} is under the eye", d.key);
    }
    // Water on a hidden patch would show over a low rise.
    let wet = told(h, eye, about, known, 1e5, &drawn);
    assert!(wet.iter().zip(&hidden).all(|(w, h)| !w || *h));
    // Aside, up and down.
    let (up, side) = (norm(eye), norm(cross(eye, [0.3, 0.5, 0.7])));
    let ways = [side, scale(side, -1.0), cross(up, side), cross(side, up), up, scale(up, -1.0)];
    const ALL: usize = (CELLS + 1) * (CELLS + 1);
    for (i, d) in drawn.iter().enumerate().filter(|(i, _)| hidden[*i]) {
        let from = add(eye, scale(ways[i % 6], about));
        let eye = if t.is_open(from, 1.0) { from } else { eye };
        let corners = [(0, 0), (0, CELLS), (1, CELLS * (CELLS + 1)), (1, ALL - 1)];
        for (shape, k) in corners.into_iter().chain((0..points).map(|n| (n % 2, (i * 37 + n * 211) % ALL))) {
            if !d.triangles.iter().any(|t| t.contains(&k) && faces(eye, t.map(|i| d.shapes[shape][i]))) {
                continue;
            }
            let p = d.shapes[shape][k];
            let away = len(sub(p, eye));
            let way = norm(sub(p, eye));
            for ground in 0..2 {
                let blocked = drawn.iter().any(|o| {
                    let to = sub(o.middle, eye);
                    let along = dot(to, way).clamp(0.0, away);
                    len(sub(to, scale(way, along))) <= o.reach
                        && o.triangles.iter().any(|t| {
                            let t = t.map(|i| o.shapes[ground][i]);
                            faces(eye, t) && between(eye, p, t)
                        })
                });
                assert!(blocked || caves.iter().any(|&t| between(eye, p, t)), "{planet} {what}: {:?} is told to be hidden, and vertex {k} in shape {shape} is seen, {away:.0} m away", d.key);
            }
        }
    }
    [drawn.len(), n]
}

fn open(planet: &str) -> (*mut Handle, Terrain) {
    (unsafe { nt_open(CString::new(planet).unwrap().as_ptr(), 0) }, Terrain::new(recipe::by_name(planet).unwrap(), Vec::new()))
}

fn caves(t: &Terrain) -> Vec<[V; 3]> {
    let each = (0..t.volumes().len()).map(|i| t.volume_mesh(i));
    each.flat_map(|m| m.triangles.iter().map(|t| t.map(|v| add(m.positions[v as usize].map(f64::from), m.centre))).collect::<Vec<_>>()).collect()
}

/// The eye in and over the opening of the Mun's cave: the patches with a hole
/// in them hide nothing seen through it.
#[test]
fn ground_is_seen_out_of_a_skylight() {
    let (h, t) = open("Mun");
    let v = &t.volumes()[0];
    let (r, up) = (t.planet().radius_m, v.opening);
    let across = norm(cross(up, [0.0, 0.0, 1.0]));
    let beside = |a: f64, m: f64| norm(add(scale(up, r), add(scale(across, m * a.cos()), scale(cross(up, across), m * a.sin()))));
    // The ground round the hole, where it is lowest.
    let rim = (0..32).map(|k| t.height(beside(k as f64 * 0.196, v.opening_m))).fold(f64::MAX, f64::min);
    let rock = caves(&t);
    let off = 0.3 * v.opening_m;
    for (above, a, m) in [(10.0, 0.0, 0.0), (2.0, 0.0, 0.0), (0.2, 0.0, 0.0), (-0.5, 0.0, 0.0), (-1.0, 0.0, off), (-1.0, 3.0, off), (-3.0, 0.0, 0.0), (-25.0, 0.0, 0.0)] {
        let eye = scale(beside(a, m), r + rim + above);
        assert!(t.is_open(eye, 0.0), "in the rock");
        check("Mun", h, &t, &rock, eye, 0.1, 16, &format!("{above} m over the skylight's rim, {m:.0} m from its middle"));
    }
    unsafe { nt_close(h) };
}

#[test]
fn what_is_told_to_be_hidden_is_behind_drawn_ground() {
    let mut places = 0;
    let all = [("Kerbin", -1.651, -130.329), ("Kerbin", -0.0972, -74.52), ("Mun", 28.602, 142.412), ("Duna", -8.621, -35.292)];
    // And two places of every planet, whatever is there.
    let all = all.into_iter().chain(common::planets().iter().flat_map(|p| [(p.name, 37.0, 101.0), (p.name, -52.0, -12.0)])).collect::<Vec<_>>();
    for (planet, lat, lon) in all {
        let (h, t) = open(planet);
        let (la, lo) = (f64::to_radians(lat), f64::to_radians(lon));
        let dir = [la.cos() * lo.cos(), la.cos() * lo.sin(), la.sin()];
        let rock = caves(&t);
        for (above, about) in [(2.0, 0.0), (2.0, 0.5), (300.0, 0.1), (3000.0, 0.1), (3000.0, 2500.0)] {
            let eye = scale(dir, t.planet().radius_m + t.height(dir) + above);
            let [all, hidden] = check(planet, h, &t, &rock, eye, about, if about > 1.0 { 24 } else { 4 }, &format!("{lat} {lon} from {above} m, give or take {about}"));
            places += (about == 0.5 && hidden * 5 > all) as usize;
        }
        unsafe { nt_close(h) };
    }
    // And it is worth telling: in mountains a good part of the ground is.
    assert!(places >= 3, "a fifth is hidden at only {places} places");
}

/// A mesh's memory is the caller's until it is released, whatever is
/// collected after it.
#[test]
fn an_outline_stays_until_its_mesh_is_released() {
    let h = unsafe { nt_open(c"Mun".as_ptr(), 2) };
    let mut views = Vec::new();
    unsafe {
        for face in 0..6 {
            assert!(nt_request(h, PatchKey::root(face).into(), 0.0));
        }
        while views.len() < 6 {
            let mut m = MaybeUninit::<MeshView>::uninit();
            if nt_poll(h, m.as_mut_ptr()) {
                views.push(m.assume_init());
            }
        }
        for m in &views {
            for b in &*m.outline {
                assert!(dot(b.dir.map(f64::from), norm(m.centre)) > 0.5 && b.low < b.high, "{:?}: {b:?}", m.key);
            }
        }
        nt_close(h);
    }
}

/// The cave, a patch it is open within and one that is all opening, with
/// vertices and no triangle: each has an outline, and it hides nothing.
#[test]
fn a_cave_and_its_opening_hide_nothing() {
    let (h, t) = open("Mun");
    let (mut whole, mut holed, mut empty) = (0, 0, 0);
    let dug = Edit { id: 1, dir: t.volumes()[0].opening, shape: EditShape::Crater { radius_m: 90.0, depth_m: 70.0 } };
    for edits in [Vec::new(), dug.to_bytes().to_vec()] {
        unsafe {
            assert!(nt_edit(h, edits.as_ptr(), edits.len()));
            while !nt_is_made(h) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let mut keys = vec![NtKey { face: 0, level: 0, x: 0, y: 0 }; 4096];
            let n = nt_openings(h, keys.as_mut_ptr(), 4096) as usize;
            keys.truncate(n);
            keys.push(NtKey { face: VOLUME, level: 0, x: 0, y: 0 });
            for &k in &keys {
                assert!(nt_request(h, k, 0.0));
            }
            let mut left = keys.len();
            while left > 0 {
                let mut m = MaybeUninit::<MeshView>::uninit();
                if !nt_poll(h, m.as_mut_ptr()) {
                    std::thread::sleep(std::time::Duration::from_micros(100));
                    continue;
                }
                let m = m.assume_init();
                left -= 1;
                let triangles = std::slice::from_raw_parts(m.indices.cast::<u16>(), if m.key.face == VOLUME { 0 } else { m.index_count as usize });
                let own = triangles.chunks(3).filter(|t| t.iter().all(|&i| (i as usize) < (CELLS + 1) * (CELLS + 1))).count();
                let all = own == CELLS * CELLS * 2;
                (whole, holed, empty) = (whole + all as usize, holed + (own > 0 && !all) as usize, empty + (own == 0 && m.key.face != VOLUME) as usize);
                for b in &*m.outline {
                    assert!(b.high.is_finite() && b.wide.is_finite() && (b.low == f32::NEG_INFINITY) != all, "{:?}, {own} triangles: {b:?}", m.key);
                }
                nt_release(h, m.mesh_id);
            }
        }
    }
    println!("{whole} whole, {holed} with a hole, {empty} all opening");
    assert!(holed > 0 && empty > 0);
    unsafe { nt_close(h) };
}

#[test]
fn a_bad_question_hides_nothing() {
    let h = unsafe { nt_open(c"Mun".as_ptr(), 1) };
    let outline: Outline = Default::default();
    let mut out = [7u8];
    let at = [&outline as *const Outline];
    unsafe {
        assert_eq!(nt_hidden(h, [f64::NAN; 3].as_ptr(), 0.0, 1.0, 0.0, at.as_ptr(), 1, out.as_mut_ptr()), 0);
        assert_eq!(out, [0]);
        assert_eq!(nt_hidden(h, [3e5, 0.0, 0.0].as_ptr(), 0.0, 1.0, 0.0, [std::ptr::null()].as_ptr(), 1, out.as_mut_ptr()), 0);
        assert_eq!(nt_hidden(std::ptr::null(), [3e5, 0.0, 0.0].as_ptr(), 0.0, 1.0, 0.0, at.as_ptr(), 1, out.as_mut_ptr()), 0);
        assert_eq!(nt_hidden(h, std::ptr::null(), 0.0, 1.0, 0.0, at.as_ptr(), 1, out.as_mut_ptr()), 0);
        nt_close(h);
    }
}
