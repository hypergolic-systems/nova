//! Terrain as triangle meshes, one per quad of the body's lattice (design
//! §5.8, architecture §5.10): where a quad's vertices land, a vessel
//! resting on the quads (Review Focus 1: no creep, support equal to the
//! weight, no bounce), and a vessel sliding over the seam between two
//! quads without catching on it.

mod common;
use common::*;
use nova_physics::*;

/// Vertices a side of a quad: stock's (PQS.cacheSideVertCount).
const SIDE: usize = 15;
/// Kerbin's finest quads: about 150 m between vertices.
const SPACING_M: f64 = 150.0;

/// Stock's triangulation of a quad of `SIDE` by `SIDE` vertices
/// (PQS.CreateIndexCache, its full state): two triangles a cell.
fn stock_triangles() -> Vec<[u32; 3]> {
    let n = SIDE as u32;
    let mut t = Vec::new();
    for row in 0..n - 1 {
        for col in 0..n - 1 {
            let v = row * n + col;
            t.push([v, v + n, v + 1]);
            t.push([v + 1, v + n, v + n + 1]);
        }
    }
    t
}

/// Ground of `count` by `count` quads round the point under body-fixed +X:
/// each quad `SIDE` by `SIDE` vertices `SPACING_M` apart on a plane tangent
/// there, every vertex put on the sphere `R + height(east, north)` along
/// its own direction, as stock's quads are. Vertex (i, j) of the whole
/// ground is at (east, north) = ((i − c)·s, (j − c)·s) from the centre,
/// `c` half the ground's side in vertices, so quads share the vertices of
/// their seams exactly, unless `seam_m` lifts the vertices of one side of
/// each seam by that much (as single precision can put two quads' copies
/// of an edge apart). Each quad is its own mesh.
fn add_quads(world: &mut World, count: usize, height: &dyn Fn(f64, f64) -> f64, seam_m: f64) {
    let up = V3::X;
    let (east, north) = (V3::Y, V3::Z);
    let half = (count * (SIDE - 1)) as f64 / 2.0;
    let mut id = 100;
    for qy in 0..count {
        for qx in 0..count {
            let mut vertices = Vec::new();
            for j in 0..SIDE {
                for i in 0..SIDE {
                    let (gi, gj) = (qx * (SIDE - 1) + i, qy * (SIDE - 1) + j);
                    let (e, n) = ((gi as f64 - half) * SPACING_M, (gj as f64 - half) * SPACING_M);
                    let dir = (up * R + east * e + north * n).normalize();
                    // The quad to the east or north of a seam has its copy
                    // of the seam's vertices lifted.
                    let lifted = (i == 0 && qx > 0) || (j == 0 && qy > 0);
                    vertices.push(dir * (R + height(e, n) + if lifted { seam_m } else { 0.0 }));
                }
            }
            id += 1;
            world.add_terrain(id, vertices, stock_triangles());
        }
    }
}

/// Design §5.8: a quad's mesh is where its vertices are, whichever way its
/// triangles were wound: a ray down onto each vertex meets the ground
/// there (a millimetre off it), and between quads the ground has no gap.
#[test]
fn quad_vertices_land_where_sent() {
    let mut world = World::new(params());
    let height = |e: f64, n: f64| 3.0 * (e / 400.0).sin() + 0.002 * n;
    add_quads(&mut world, 2, &height, 0.0);
    let half = (2 * (SIDE - 1)) as f64 / 2.0;
    for gj in 0..2 * (SIDE - 1) + 1 {
        for gi in 0..2 * (SIDE - 1) + 1 {
            let (e, n) = ((gi as f64 - half) * SPACING_M, (gj as f64 - half) * SPACING_M);
            // A millimetre off the vertex, inward (a ray exactly through a
            // vertex where six triangles meet can slip between them by
            // rounding).
            let (e, n) = (e - e.signum() * 7e-4, n - n.signum() * 1.1e-3);
            let dir = (V3::X * R + V3::Y * e + V3::Z * n).normalize();
            let want = R + height(e, n);
            let from = dir * (want + 100.0);
            let d = world.cast_ground(from, -dir, 200.0).unwrap_or_else(|| panic!("vertex ({gi}, {gj}) is ground"));
            assert!((100.0 - d).abs() < 1e-4, "vertex ({gi}, {gj}): ground {} m off", 100.0 - d);
        }
    }
    // Wound the other way, the same ground.
    let mut flipped = World::new(params());
    let dir = V3::new(R, 37.0, -61.0).normalize();
    let tri = [dir * R + V3::Y * 300.0, dir * R - V3::Y * 300.0 + V3::Z * 300.0, dir * R - V3::Z * 300.0];
    for (id, t) in [(1, [0u32, 1, 2]), (2, [0, 2, 1])] {
        flipped.add_terrain(id, tri.to_vec(), vec![t]);
        let d = flipped.cast_ground(dir * (R + 50.0), -dir, 100.0).expect("the triangle");
        assert!((d - 50.0).abs() < 0.1, "wound {t:?}: {d}");
        flipped.remove_ground(id);
    }
}

/// What resting measured after the first 5 s (gravity eases in over the
/// first second): the largest speed against the ground, m/s, the largest
/// support error (a fraction of the weight), the most it turned against
/// the ground, degrees, how far it wandered, m, and its largest speed away
/// from the ground, m/s.
#[derive(Debug)]
struct Rest {
    drift: f64,
    support_err: f64,
    tilt: f64,
    moved: f64,
    rise: f64,
}

/// The stack of `rest.rs` resting on four quads, turning with Kerbin if
/// `spin`, its axis `offset` (east, north, m) from the corner where the
/// four meet.
fn rest_on_quads(offset: (f64, f64), seconds: f64, spin: bool, seam_m: f64) -> Rest {
    let w = if spin { omega() } else { V3::ZERO };
    let turn = |t: f64| Q::from_scaled_axis(w * t);
    let mut world = World::new(params());
    add_quads(&mut world, 2, &|_, _| 0.0, seam_m);
    let (parts, mut state) = stack_on_pad(0.002);
    let mass = total_mass(&parts);
    // Stood on the ground under `offset`: its root moved there along the
    // surface, the stack still along its own up.
    let at = (V3::X * R + V3::Y * offset.0 + V3::Z * offset.1).normalize();
    let ground = world.cast_ground(at * (R + 10.0), -at, 20.0).expect("ground under the stack");
    let lift = Q::from_rotation_arc(V3::X, at);
    state.position = lift * (state.position - V3::X * R) + at * (R + 10.0 - ground);
    state.rotation = lift * state.rotation;
    state.velocity = w.cross(state.position);
    state.angular_velocity = w;
    let v = world.add_vessel(parts, state, true);
    let dt = 0.02;
    let mut r = Rest { drift: 0.0, support_err: 0.0, tilt: 0.0, moved: 0.0, rise: 0.0 };
    let mut at5 = None;
    let mut settled = None;
    let mut prev_v: Option<V3> = None;
    for k in 0..(seconds / dt) as usize {
        let t = k as f64 * dt;
        world.set_planet_rotation(turn(t), w);
        let com = world.centre_of_mass(v);
        let g = gravity(com);
        world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: g }]);
        let after = t + dt;
        let s = world.state(v);
        let com_after = world.centre_of_mass(v);
        // Its axis in the ground's (body-fixed) axes, against where it
        // stood at 5 s (the ground's facets are not level: it stands as
        // they lean).
        let axis = turn(after).inverse() * (s.rotation * (lift * V3::Y));
        let rel = (turn(after).inverse() * com_after - turn(t).inverse() * com) / dt;
        let v_com = s.velocity + s.angular_velocity.cross(com_after - s.position);
        if after > 5.0 {
            let first = *settled.get_or_insert(axis);
            r.tilt = r.tilt.max(axis.dot(first).clamp(-1.0, 1.0).acos().to_degrees());
            r.rise = r.rise.max(rel.dot(at));
            let fixed = turn(after).inverse() * com_after;
            let start = *at5.get_or_insert(fixed);
            r.moved = r.moved.max((fixed - start).length());
            r.drift = r.drift.max(rel.length());
            if let Some(pv) = prev_v {
                let support = ((v_com - pv) / dt - g) * mass;
                let needed = (w.cross(w.cross(com)) - g) * mass;
                r.support_err = r.support_err.max((support - needed).length() / (mass * g.length()));
            }
        }
        prev_v = Some(v_com);
    }
    r
}

/// Review Focus 1 on the lattice's ground: the stack rests on four quads
/// (each its own mesh) for a minute, still or turning with Kerbin, where
/// the four meet, across a seam between two, near a vertex inside one and
/// within a triangle, with the seams' vertices shared exactly or a
/// centimetre apart: it neither creeps (within the 1 mm/s and 0.01° that
/// `rest.rs` holds the pad to, and 1 cm of wander over the minute), nor
/// bounces (never rising faster than 1 mm/s), and the ground carries its
/// weight within half a percent, as on the pad. Where the four meet its
/// centre of mass is a few centimetres to one side, its base over all four:
/// exactly over the corner it is not at rest but balanced
/// (`balances_on_a_ridge`). So too across a seam: it stands 4 cm to the
/// east or west of the line, and its foot, 0.6 m in radius, is on both
/// quads and on the step between them
/// (`a_balance_on_a_seam_ends_flush_on_one_side` is on the line itself).
#[test]
fn rests_on_quads() {
    let mut failed = Vec::new();
    let places = [((0.04, 0.03), "where four quads meet, to the north-east"), ((-0.05, 0.02), "where four quads meet, to the west"), ((0.04, 37.0), "across a seam, to the east"), ((-0.04, 37.0), "across a seam, to the west"), ((-150.3, 150.2), "near a vertex"), ((-40.0, 61.0), "within a triangle")];
    for (offset, place) in places {
        for spin in [false, true] {
            for seam in [0.0, 0.01] {
                let r = rest_on_quads(offset, 60.0, spin, seam);
                println!("{place} ({}, seam {seam} m): {r:?}", if spin { "turning" } else { "still" });
                if !(r.drift < 1e-3 && r.tilt < 0.01 && r.moved < 0.01 && r.rise < 1e-3 && r.support_err < 0.005) {
                    failed.push((place, spin, seam, r));
                }
            }
        }
    }
    assert!(failed.is_empty(), "not at rest: {failed:?}");
}

/// The stack's base centred exactly on a vertex inside a quad, or on one of
/// its edges, balances on a ridge: the sphere's quads meet there at a
/// slight angle (0.014° for Kerbin's 150 m facets), and the solver rocks the
/// flat base between the facets by micrometres (measured: 3 to 6 mm/s of
/// jitter, a support error of 1.5 to 3.5 % of the weight step to step, a
/// tilt as large as the facets' own angle, and 1 to 4 mm of wander over a
/// minute; a few centimetres from it, as above, none). It stays on the
/// ground and in place: bounded at 1 cm/s, 5 % of the weight, 0.03° and
/// 5 mm.
#[test]
fn balances_on_a_ridge() {
    let mut failed = Vec::new();
    for (offset, place) in [((-150.0, 150.0), "a vertex"), ((0.0, 0.0), "the corner of four quads"), ((-149.5, 150.0), "an edge")] {
        for spin in [false, true] {
            let r = rest_on_quads(offset, 60.0, spin, 0.0);
            println!("on {place} ({}): {r:?}", if spin { "turning" } else { "still" });
            if !(r.drift < 0.01 && r.tilt < 0.03 && r.moved < 0.005 && r.rise < 0.01 && r.support_err < 0.05) {
                failed.push((place, spin, r));
            }
        }
    }
    assert!(failed.is_empty(), "not at rest: {failed:?}");
}

/// The same over a seam whose far side is higher by a centimetre, or not at
/// all: the stack's centre of mass exactly over the line is over the edge of
/// what holds it up. It may stand there a while; then it goes over to one
/// side, no faster than falling so far makes it, gaining no energy and
/// breaking nothing, and lies on three points or more with its weight
/// between them.
#[test]
fn a_balance_on_a_seam_ends_flush_on_one_side() {
    for seam in [0.0, 0.01] {
        for east in [-1e-4, 0.0, 1e-4] {
            let mut world = World::new(params());
            add_quads(&mut world, 2, &|_, _| 0.0, seam);
            let (parts, mut state) = stack_on_pad(0.002);
            let at = (V3::X * R + V3::Y * east + V3::Z * 37.0).normalize();
            let lift = Q::from_rotation_arc(V3::X, at);
            // Let go 2 mm over the higher side.
            let over = (V3::X * R + V3::Y * 1e-3 + V3::Z * 37.0).normalize();
            let ground = world.cast_ground(over * (R + 10.0), -over, 20.0).expect("ground under the stack");
            state.position = lift * (state.position - V3::X * R) + at * (R + 10.0 - ground);
            state.rotation = lift * state.rotation;
            state.velocity = V3::ZERO;
            state.angular_velocity = V3::ZERO;
            let mass = total_mass(&parts);
            let v = world.add_vessel(parts, state, false);
            let start = world.centre_of_mass(v);
            let g = gravity(start);
            let mut energy = 0.0f64;
            let (mut gain, mut excess, mut fastest, mut settled) = (0.0f64, f64::NEG_INFINITY, 0.0f64, V3::ZERO);
            for k in 0..6000 {
                let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: g }]);
                assert!(r.vessels[0].broken.is_empty() && r.vessels[0].crashed.is_empty(), "it broke");
                let (vel, w) = (world.centre_of_mass_velocity(v), world.state(v).angular_velocity);
                let fell = g.dot(world.centre_of_mass(v) - start);
                let now = 0.5 * vel.length_squared() + 0.5 * world.angular_momentum(v).dot(w) / mass - fell;
                gain = gain.max(now - energy);
                energy = energy.min(now);
                let sideways = (vel - at * vel.dot(at)).length();
                fastest = fastest.max(sideways);
                excess = excess.max(sideways - (2.0 * fell.max(0.0)).sqrt());
                if k == 5000 {
                    settled = world.state(v).rotation * V3::Y;
                }
            }
            let end = world.state(v).rotation * V3::Y;
            let com = world.centre_of_mass(v);
            // Its weight between the points it lies on: from its centre of
            // mass they are to be seen all round.
            let mut headings: Vec<f64> = world.contacts(v).iter().filter(|c| c.impulse_n_s > 0.0).map(|c| (c.point - com).dot(V3::Z).atan2((c.point - com).dot(V3::Y))).collect();
            headings.sort_by(f64::total_cmp);
            let widest = (0..headings.len()).map(|i| if i + 1 < headings.len() { headings[i + 1] - headings[i] } else { headings[0] + std::f64::consts::TAU - headings[i] }).fold(0.0, f64::max);
            let lean = end.dot(at).clamp(-1.0, 1.0).acos().to_degrees();
            println!("seam {seam} m, {east} m east of it: lies at {lean:.4}° on {} points, {:.0}° at most between them, sideways {fastest:.2e} m/s ({excess:.1e} beyond its fall), gain {gain:.1e} J/kg", headings.len(), widest.to_degrees());
            assert!(headings.len() >= 3 && widest <= std::f64::consts::PI + 1e-3, "not lying on its foot: {headings:?}");
            assert!(settled.cross(end).length() < 1e-7, "still moving after 100 s");
            assert!(gain < 1e-6, "gained {gain} J/kg");
            assert!(excess < 1e-4, "{excess} m/s faster than its fall");
        }
    }
}

/// What a balance on a corner is: with its centre of mass a tenth of a
/// millimetre to one side of a vertex (inside a quad, or the corner of
/// four), the stack leans over that way onto one of the facets that meet
/// there, slowly and once: no further than flush, never back past where it
/// began, and there it stays.
#[test]
fn a_balance_ends_flush_on_a_facet() {
    let at = |e: f64, n: f64| (V3::X * R + V3::Y * e + V3::Z * n).normalize() * R;
    // The triangles round a vertex, as `stock_triangles` cuts the cells.
    let round = [(1.0, 0.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, -1.0)];
    for corner in [(0.0, 0.0), (-150.0, 150.0)] {
        let c = at(corner.0, corner.1);
        let vertex = |k: usize| at(corner.0 + round[k % 6].0 * SPACING_M, corner.1 + round[k % 6].1 * SPACING_M);
        let facets: Vec<V3> = (0..6).map(|k| (vertex(k) - c).cross(vertex(k + 1) - c).normalize()).collect();
        for heading in [0.4f64, 2.0, 4.5] {
            let mut world = World::new(params());
            add_quads(&mut world, 2, &|_, _| 0.0, 0.0);
            let (parts, mut state) = stack_on_pad(0.0);
            let up = c.normalize();
            let lift = Q::from_rotation_arc(V3::X, up);
            state.position = lift * (state.position - V3::X * R) + c + (V3::Y * heading.cos() + V3::Z * heading.sin()) * 1e-4;
            state.rotation = lift * state.rotation;
            state.velocity = V3::ZERO;
            state.angular_velocity = V3::ZERO;
            let v = world.add_vessel(parts, state, true);
            let degrees = |a: V3, b: V3| a.cross(b).length().atan2(a.dot(b)).to_degrees();
            let axis = |world: &World| world.state(v).rotation * V3::Y;
            let mut leans = Vec::new();
            let mut settled = V3::ZERO;
            for k in 0..3000 {
                let com = world.centre_of_mass(v);
                world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: gravity(com) }]);
                leans.push(degrees(axis(&world), up));
                if k == 1500 {
                    settled = axis(&world);
                }
            }
            let end = axis(&world);
            let (off, facet) = facets.iter().map(|&f| (degrees(end, f), degrees(f, up))).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let most = leans.iter().copied().fold(0.0, f64::max);
            // The most it came back from a lean it had reached.
            let mut reached = 0.0f64;
            let back = leans.iter().map(|&l| { reached = reached.max(l); reached - l }).fold(0.0, f64::max);
            println!("at {corner:?} toward {heading}: {off:.2e}° from a facet of {facet:.5}°, leaned at most {most:.5}°, came back {back:.2e}°, turned {:.2e}° from 30 s to 60 s", degrees(settled, end));
            assert!(off < 1e-4, "ends {off}° from flush");
            assert!(most < facet + 1e-4, "leaned {most}°, past flush on {facet}°");
            assert!(back < 1e-3, "swung back by {back}°");
            assert!(degrees(settled, end) < 1e-5, "still turning after 30 s");
        }
    }
}

/// A 2 m cube sliding east over the ground, pushed by a force that keeps it
/// sliding against friction, from `start_e` m for `seconds`: its largest
/// speed away from the ground, m/s, its lowest and highest speed east after
/// the first 2 s (while gravity eases in it speeds up), m/s, and how far
/// east it got, m.
fn slide(seam_m: f64, start_e: f64, seconds: f64) -> (f64, f64, f64, f64) {
    let mut world = World::new(params());
    add_quads(&mut world, 2, &|_, _| 0.0, seam_m);
    let mass = 1000.0;
    let cube: Vec<V3> = (0..8).map(|i| V3::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { 0.0 } else { 2.0 }, if i & 4 == 0 { -1.0 } else { 1.0 })).collect();
    let part = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![cube], mass_kg: mass, joint: None, crash_tolerance_m_s: f64::INFINITY };
    let at = (V3::X * R + V3::Y * start_e + V3::Z * 30.0).normalize();
    let lift = Q::from_rotation_arc(V3::Y, at);
    let ground = world.cast_ground(at * (R + 10.0), -at, 20.0).expect("ground");
    let state = RigidState { position: at * (R + 10.0 - ground + 0.001), velocity: V3::Y * 5.0, rotation: lift, angular_velocity: V3::ZERO };
    let v = world.add_vessel(vec![part], state, true);
    let dt = 0.02;
    let (mut rise, mut slowest, mut fastest) = (0.0f64, f64::INFINITY, 0.0f64);
    let mut prev = world.centre_of_mass(v);
    for k in 0..(seconds / dt) as usize {
        let com = world.centre_of_mass(v);
        let g = gravity(com);
        let up = com.normalize();
        let east = V3::Z.cross(up).normalize();
        // Friction (0.8 of the weight) and a little more, so it keeps on
        // at about the speed it started with.
        let push = east * (0.8 * mass * g.length());
        world.step(&[VesselInput { handle: v, loads: vec![PartLoad { part: 0, force: push, at: com, torque: V3::ZERO }], gravity: g }]);
        let now = world.centre_of_mass(v);
        let vel = (now - prev) / dt;
        prev = now;
        rise = rise.max(vel.dot(up));
        if k as f64 * dt > 2.0 {
            slowest = slowest.min(vel.dot(east));
            fastest = fastest.max(vel.dot(east));
        }
    }
    let went = (prev - state.position).dot(V3::Y);
    (rise, slowest, fastest, went)
}

/// Design §5.8, quad seams: a cube pushed east across the seam between two
/// quads (each its own mesh), the seam's vertices shared exactly or 1, 3 or
/// 5 cm higher on the far side (as single precision can put two quads'
/// copies of an edge apart), and across the quads' internal edges, slides
/// on without catching: it neither hops (rising at most 5 cm/s, the step
/// climbed over about a step's time) nor is held back (its speed east,
/// steady with the push matching friction, varies by under 1 %).
#[test]
fn slides_across_a_seam() {
    for seam in [0.0, 0.01, 0.03, 0.05] {
        let (rise, slowest, fastest, went) = slide(seam, -20.0, 8.0);
        println!("seam {seam} m: rose at most {rise:.4} m/s, east between {slowest:.3} and {fastest:.3} m/s, {went:.1} m");
        assert!(went > 25.0, "seam {seam}: it crossed the seam (went {went} m)");
        assert!(rise < 0.05, "seam {seam}: hopped at {rise} m/s");
        assert!(fastest - slowest < 0.01 * fastest, "seam {seam}: caught (east between {slowest} and {fastest} m/s)");
    }
}

/// Design §8 (at rest, no bounce) on sloping ground (#228): a slender body
/// (a uniform 16-sided prism 8 m tall, 0.6 m in radius) set down upright on
/// a 1.8° slope rocks onto it and comes to rest flush. Each impact of a
/// rocking rigid body on its other edge keeps only part of its energy (by
/// its angular momentum about the new edge, about 0.97 of its swing for
/// this one; tipping it over needs 40 % more than its first fall gives), so
/// the rocking dies out.
#[test]
fn a_slender_body_set_upright_on_a_gentle_slope_settles() {
    let (a, b) = (0.028, 0.015);
    let ground = |e: f64, n: f64| (V3::X * R + V3::Y * e + V3::Z * n).normalize() * (R + a * e + b * n);
    let mut failed = Vec::new();
    for (at, mesh) in [((0.0, 0.0), "two triangles"), ((10.0, -5.0), "two triangles"), ((0.0, 0.0), "one triangle"), ((10.0, -5.0), "one triangle")] {
        let mut world = World::new(params());
        if mesh == "one triangle" {
            world.add_terrain(1, vec![ground(-60.0, -60.0), ground(60.0, -60.0), ground(0.0, 60.0)], vec![[0, 1, 2]]);
        } else {
            world.add_terrain(1, vec![ground(-30.0, -30.0), ground(30.0, -30.0), ground(30.0, 30.0), ground(-30.0, 30.0)], vec![[0, 1, 2], [0, 2, 3]]);
        }
        let part = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![prism(16, 0.0, 8.0, 0.6)], mass_kg: 1000.0, joint: None, crash_tolerance_m_s: f64::INFINITY };
        // Upright (its +Y along the radius), its base just clear of the
        // slope's highest point under it.
        let up = (V3::X * R + V3::Y * at.0 + V3::Z * at.1).normalize();
        let clear = 0.6 * (a * a + b * b).sqrt() + 0.001;
        let state = RigidState { position: up * (R + a * at.0 + b * at.1 + clear), velocity: V3::ZERO, rotation: Q::from_rotation_arc(V3::Y, up), angular_velocity: V3::ZERO };
        let v = world.add_vessel(vec![part], state, true);
        let mut tilt = 0.0f64;
        for _ in 0..3000 {
            let com = world.centre_of_mass(v);
            world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: gravity(com) }]);
            tilt = (world.state(v).rotation * V3::Y).dot(up).clamp(-1.0, 1.0).acos().to_degrees();
        }
        println!("{mesh} at {at:?}: {tilt:.3}° after 60 s");
        if !(tilt < 2.5) {
            failed.push((mesh, at, tilt));
        }
    }
    assert!(failed.is_empty(), "not lying on the slope (1.8°): {failed:?}");
}
