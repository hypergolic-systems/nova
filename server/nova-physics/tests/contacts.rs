//! A vessel's contacts with its ground (#229): a body that touches down
//! rocks no more than it fell in with, loses energy until it lies flush, and
//! then is still; one dropped straight down on level ground is not thrown
//! sideways. On bases of 4 to 64 sides, narrow ones under tall craft, light
//! and heavy ones, on one and several triangles, across the seams of
//! quads, on slopes in two directions, on ground that is fixed and that
//! turns.
//!
//! Energies are per kilogram and divided by gravity: the height, m, that
//! the body would have to be lifted by to be given it.

mod common;
use common::*;
use nova_physics::*;

/// The ground under a body: how it is triangulated.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mesh {
    /// One triangle far larger than the body.
    One,
    /// A quad of two, the body near the diagonal.
    Two,
    /// Cells of 1.1 m: a base lies over several triangles.
    Fine,
    /// Four meshes meeting under the body, as four PQS quads do, the two to
    /// the east higher at the seam by `radial` and reaching over (or short
    /// of) it by `tangential`, m.
    Seams { radial: f64, tangential: f64 },
}

#[derive(Clone, Debug)]
struct Scene {
    mesh: Mesh,
    /// The ground's rise per metre east and north.
    slope: (f64, f64),
    /// Turning with Kerbin.
    turning: bool,
    /// Gravity at the surface, m/s².
    g: f64,
    parts: Vec<PartSpec>,
    /// Where on the ground its axis is, m east and north.
    at: (f64, f64),
    /// Its axis's lean from the vertical at the start, rad, toward this
    /// heading.
    lean: (f64, f64),
    /// How far its lowest point is above the ground, m, and how fast it
    /// comes down, m/s.
    gap: f64,
    down: f64,
    /// Set down (gravity eases in) rather than dropped.
    eased: bool,
    seconds: f64,
    /// `Params::rocking_damping`.
    damping: f64,
}

/// What a run measured.
#[derive(Clone, Debug, Default)]
struct Run {
    /// The most its energy ever rose above what it had been before, m, once
    /// it had touched.
    gain: f64,
    /// Its lean from the ground's normal at the end, degrees.
    lean: f64,
    /// The fastest its centre of mass went along the ground, m/s, and away
    /// from it after it touched.
    sideways: f64,
    rise: f64,
    /// Over the last 5 s: its centre of mass's fastest speed against the
    /// ground, m/s, the fastest it turned, rad/s, and how far it moved, m.
    speed: f64,
    turn: f64,
    creep: f64,
    crashed: Vec<usize>,
    broken: Vec<usize>,
    /// The most iterations a solve took, and the solves that did not
    /// converge.
    effort: (usize, usize),
}

fn body(hulls: Vec<Vec<V3>>, mass_kg: f64) -> Vec<PartSpec> {
    vec![PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls, mass_kg, joint: None, crash_tolerance_m_s: f64::INFINITY }]
}

fn frustum(sides: usize, bottom: f64, top: f64, r_bottom: f64, r_top: f64) -> Vec<V3> {
    let mut pts = prism(sides, bottom, top, 1.0);
    for p in &mut pts {
        let r = if p.y == bottom { r_bottom } else { r_top };
        *p = V3::new(p.x * r, p.y, p.z * r);
    }
    pts
}

fn ground(world: &mut World, mesh: Mesh, slope: (f64, f64)) {
    let at = |e: f64, n: f64, up: f64| V3::X * (R + slope.0 * e + slope.1 * n + up) + V3::Y * e + V3::Z * n;
    match mesh {
        Mesh::One => world.add_terrain(1, vec![at(-80.0, -60.0, 0.0), at(80.0, -60.0, 0.0), at(0.0, 90.0, 0.0)], vec![[0, 1, 2]]),
        Mesh::Two => world.add_terrain(
            1,
            vec![at(-60.0, -60.0, 0.0), at(60.0, -60.0, 0.0), at(60.0, 60.0, 0.0), at(-60.0, 60.0, 0.0)],
            vec![[0, 1, 2], [0, 2, 3]],
        ),
        Mesh::Fine => {
            let n = 40u32;
            let (mut v, mut t) = (Vec::new(), Vec::new());
            for j in 0..=n {
                for i in 0..=n {
                    v.push(at((i as f64 - n as f64 / 2.0) * 1.1, (j as f64 - n as f64 / 2.0) * 1.1, 0.0));
                }
            }
            for j in 0..n {
                for i in 0..n {
                    let a = j * (n + 1) + i;
                    t.push([a, a + 1, a + n + 1]);
                    t.push([a + 1, a + n + 2, a + n + 1]);
                }
            }
            world.add_terrain(1, v, t);
        }
        Mesh::Seams { radial, tangential } => {
            let l = 60.0;
            for (id, (e, n)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
                let (up, over) = if e > 0.0 { (radial, tangential) } else { (0.0, 0.0) };
                let c = [at(-over, 0.0, up), at(e * l, 0.0, 0.0), at(e * l, n * l, 0.0), at(-over, n * l, up)];
                world.add_terrain(id as u64 + 1, c.to_vec(), vec![[0, 1, 2], [0, 2, 3]]);
            }
        }
    }
}

fn run(s: &Scene) -> Run {
    let w = if s.turning { omega() } else { V3::ZERO };
    let turn = |t: f64| Q::from_scaled_axis(w * t);
    let mut world = World::new(Params { rocking_damping: s.damping, ..params() });
    ground(&mut world, s.mesh, s.slope);
    let normal = V3::new(1.0, -s.slope.0, -s.slope.1).normalize();
    let heading = V3::Y * s.lean.1.cos() + V3::Z * s.lean.1.sin();
    let rotation = Q::from_scaled_axis(V3::X.cross(heading) * s.lean.0) * Q::from_rotation_arc(V3::Y, V3::X);
    // Its lowest point `gap` above the plane, measured along the vertical.
    let clear = s
        .parts
        .iter()
        .flat_map(|p| p.hulls.iter().flatten().map(move |q| p.pose.0 + p.pose.1 * *q))
        .map(|q| {
            let q = rotation * q;
            q.x - s.slope.0 * q.y - s.slope.1 * q.z
        })
        .fold(f64::INFINITY, f64::min);
    let foot = V3::X * (R + s.slope.0 * s.at.0 + s.slope.1 * s.at.1) + V3::Y * s.at.0 + V3::Z * s.at.1;
    let position = foot + V3::X * (s.gap - clear);
    let state = RigidState { position, velocity: w.cross(position) - V3::X * s.down, rotation, angular_velocity: w };
    let v = world.add_vessel(s.parts.clone(), state, s.eased);
    let mass = world.mass(v);
    let dt = 0.02;
    let gravity = |x: V3| -x * (s.g * R * R / x.length().powi(3));
    let start = world.centre_of_mass(v);
    // In the ground's axes, about where it started: height (gravity and the
    // turning's centrifugal pull, to the second order), motion and energy.
    let measure = |world: &World, t: f64| {
        let q = turn(t).inverse();
        let com = q * world.centre_of_mass(v);
        let vel = q * (world.centre_of_mass_velocity(v) - w.cross(world.centre_of_mass(v)));
        let st = world.state(v);
        let rate = st.angular_velocity - w;
        // Its momentum about its centre of mass at the rate against the
        // ground (the planet's own rate is too slow to matter here).
        let spin = world.angular_momentum(v).dot(rate) / st.angular_velocity.length_squared().max(1e-30);
        let spin = if s.turning { spin * rate.length_squared().min(st.angular_velocity.length_squared()) } else { world.angular_momentum(v).dot(rate) };
        let d = com - start;
        let g0 = -(gravity(start) - w.cross(w.cross(start)));
        let energy = (0.5 * vel.length_squared() + 0.5 * spin / mass) / s.g + g0.dot(d) / s.g + 0.5 * (d.y * d.y + d.z * d.z) / R;
        let axis = q * (st.rotation * V3::Y);
        (com, vel, rate.length(), energy, axis.dot(normal).clamp(-1.0, 1.0).acos().to_degrees())
    };
    let mut out = Run::default();
    let steps = (s.seconds / dt) as usize;
    let mut energy = Vec::new();
    let (mut touched, mut settled_at) = (false, None);
    for k in 0..steps {
        let t = k as f64 * dt;
        world.set_planet_rotation(turn(t), w);
        let g = gravity(world.centre_of_mass(v));
        let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: g }]);
        let r = &r.vessels[0];
        let e = world.contact_effort(v);
        out.effort = (out.effort.0.max(e.0), out.effort.1 + e.1);
        out.crashed.extend(&r.crashed);
        out.broken.extend(&r.broken);
        let (com, vel, rate, e, lean) = measure(&world, t + dt);
        touched |= !r.touching.is_empty();
        if !touched || (s.eased && t < 1.0) {
            continue;
        }
        energy.push(e);
        out.sideways = out.sideways.max((vel - normal * vel.dot(normal)).length());
        out.rise = out.rise.max(vel.dot(normal));
        if t > s.seconds - 5.0 {
            let first = *settled_at.get_or_insert(com);
            out.speed = out.speed.max(vel.length());
            out.turn = out.turn.max(rate);
            out.creep = out.creep.max((com - first).length());
        }
        out.lean = lean;
    }
    let mut low = f64::INFINITY;
    for e in energy {
        low = low.min(e);
        out.gain = out.gain.max(e - low);
    }
    out
}

/// A small lander on its engine: a Mk1 pod on an FL-T400 on a Swivel, 3.6 t,
/// standing on the bell's rim.
fn hopper() -> Vec<PartSpec> {
    let joint = |y: f64| Some(JointSpec { at: V3::new(0.0, y, 0.0), axis: V3::Y, node_size: 1, breaking_force_kn: 22.0, breaking_torque_knm: 22.0, surface: false });
    let part = |id: u32, parent: Option<usize>, hull: Vec<V3>, mass_kg: f64, joint, crash: f64| PartSpec {
        id, parent, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![hull], mass_kg, joint, crash_tolerance_m_s: crash,
    };
    vec![
        part(1, None, frustum(24, 3.4, 4.5, 0.625, 0.3), 840.0, None, 14.0),
        part(2, Some(0), prism(24, 1.5, 3.4, 0.625), 1240.0, joint(3.4), 6.0),
        part(3, Some(1), frustum(24, 0.0, 1.5, 0.45, 0.3), 1500.0, joint(1.5), 7.0),
    ]
}


/// Every scene's run, `Run`s in the scenes' order, on as many threads as
/// there are cores to spare.
fn run_all(scenes: &[(String, Scene)]) -> Vec<Run> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(vec![Run::default(); scenes.len()]);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, scene)) = scenes.get(i) else { break };
                let r = run(scene);
                out.lock().unwrap()[i] = r;
            });
        }
    });
    out.into_inner().unwrap()
}

/// A uniform prism 8 m tall on a base of 0.6 m, set down upright on a 1.8°
/// slope on one large triangle.
fn slender(sides: usize) -> Scene {
    Scene {
        mesh: Mesh::One,
        slope: (0.028, 0.015),
        turning: false,
        g: G0,
        parts: body(vec![prism(sides, 0.0, 8.0, 0.6)], 1000.0),
        at: (0.0, 0.0),
        lean: (0.0, 0.0),
        gap: 0.001,
        down: 0.0,
        eased: true,
        seconds: 60.0,
        damping: ROCKING_DAMPING,
    }
}

/// Every scene with no damping, which could hide what the contacts do
/// wrong, and with it.
fn undamped_too(scenes: Vec<(String, Scene)>) -> Vec<(String, Scene)> {
    scenes.into_iter().flat_map(|(name, s)| [(format!("{name}, undamped"), Scene { damping: 0.0, ..s.clone() }), (name, s)]).collect()
}

/// #228, #229: a body set down on ground it does not lie flush with rocks,
/// each impact taking energy, and comes to lie flush and still. Its energy
/// never rises above what it has been (by more than 10 nm of height, what
/// f64 leaves a planet's radius from its centre): so none of its swings
/// has more than the one before. It moves less than 1 µm in the last 5 s.
#[test]
fn rocking_dies_out() {
    let mut scenes = Vec::new();
    for sides in [4, 8, 16, 64] {
        for mesh in [Mesh::One, Mesh::Two, Mesh::Fine, Mesh::Seams { radial: 0.0, tangential: 0.0 }] {
            scenes.push((format!("{sides} sides, {mesh:?}"), Scene { mesh, ..slender(sides) }));
        }
    }
    let base = slender(16);
    scenes.push(("off the diagonal".into(), Scene { mesh: Mesh::Two, at: (10.0, -5.0), ..base.clone() }));
    scenes.push(("sloping the other way".into(), Scene { slope: (-0.01, 0.025), ..base.clone() }));
    scenes.push(("set down leaning".into(), Scene { slope: (0.0, 0.0), lean: (0.06, 0.7), ..base.clone() }));
    scenes.push(("turning with its planet".into(), Scene { turning: true, ..base.clone() }));
    scenes.push(("a lander on its bell".into(), Scene { slope: (0.01, 0.0), eased: false, down: 2.5, gap: 0.5, parts: hopper(), ..base.clone() }));
    scenes.push(("a small one".into(), Scene { parts: body(vec![prism(16, 0.0, 0.8, 0.06)], 5.0), ..base.clone() }));
    scenes.push(("500 t on Eve".into(), Scene { g: 16.7, parts: body(vec![prism(16, 0.0, 40.0, 3.0)], 500e3), seconds: 180.0, ..base.clone() }));
    let scenes = undamped_too(scenes);
    let mut failed = Vec::new();
    for ((name, _), r) in scenes.iter().zip(run_all(&scenes)) {
        println!("{name}: {r:?}");
        if !(r.gain < 1e-8 && r.lean < 1e-3 && r.speed < 1e-6 && r.turn < 1e-6 && r.creep < 1e-6 && r.broken.is_empty() && r.crashed.is_empty()) {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "did not come to rest: {failed:?}");
}

/// #229: a symmetrical body that comes straight down level on level ground
/// gets no sideways speed from it, however fast it lands and however many
/// sides its base has: the contacts are solved together, not in turn. (On
/// a planet that turns under it too: nothing in the ground's motion along
/// itself is lost.)
#[test]
fn a_level_landing_is_not_thrown_sideways() {
    let mut scenes = Vec::new();
    for turning in [false, true] {
        for down in [0.5, 2.5, 15.0] {
            for sides in [4, 5, 16, 64] {
                scenes.push((format!("{sides} sides at {down} m/s, turning {turning}"), Scene { slope: (0.0, 0.0), turning, eased: false, down, gap: 0.5, parts: body(vec![prism(sides, 0.0, 8.0, 0.6)], 1000.0), seconds: 10.0, ..slender(4) }));
            }
            if down < 5.0 {
                scenes.push((format!("a lander at {down} m/s, turning {turning}"), Scene { slope: (0.0, 0.0), turning, eased: false, down, gap: 0.5, parts: hopper(), seconds: 10.0, ..slender(4) }));
            }
        }
    }
    let scenes = undamped_too(scenes);
    let mut failed = Vec::new();
    for ((name, s), r) in scenes.iter().zip(run_all(&scenes)) {
        println!("{name}: {r:?}");
        // While it falls half a metre the planet turns away under it
        // (Coriolis): that is not the ground's doing.
        let coriolis = if s.turning { 2.0 * omega().length() * 0.5 * 1.5 } else { 0.0 };
        if !(r.sideways < 1e-6 + coriolis && r.rise < 1e-6 && r.lean < 1e-3 && r.creep < 1e-6 && r.crashed.is_empty() && r.broken.is_empty()) {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "thrown about by a level landing: {failed:?}");
}

/// Points that would strike within the time an impact takes strike together
/// (#229), so what a landing does to a craft follows smoothly from how it
/// leans: a craft that lands a hair off level is not thrown to the side as
/// one that lands on an edge is. Up to a degree of lean, at speeds up to 3
/// m/s and wherever in a step it lands, it goes sideways no faster than it
/// gets from falling flat from that lean, and it never gains energy.
#[test]
fn a_small_lean_makes_a_small_kick() {
    // Of the hopper about its rim: the pull of gravity on it is g·b per
    // radian, its inertia k² + b² + h².
    let (b, h, k2) = (0.45, 2.02, 1.88);
    let fall = |lean: f64| (2.0 * G0 * b * lean / (k2 + b * b + h * h)).sqrt() * h;
    let mut failed = Vec::new();
    for (down, damping) in [0.5, 2.0, 3.0].into_iter().flat_map(|d| [(d, 0.0), (d, ROCKING_DAMPING)]) {
        for gap in [0.05, 0.0563, 0.0634] {
            let scenes: Vec<(String, Scene)> = (0..=20)
                .map(|i| {
                    let lean = f64::to_radians(i as f64 * 0.05);
                    (format!("{:.2} degrees, {down} m/s from {gap} m, damping {damping}", lean.to_degrees()), Scene { damping, slope: (0.0, 0.0), eased: false, down, gap, lean: (lean, 0.4), parts: hopper(), seconds: 20.0, ..slender(4) })
                })
                .collect();
            let mut last: Option<(f64, f64)> = None;
            for ((name, s), r) in scenes.iter().zip(run_all(&scenes)) {
                let most = fall(s.lean.0);
                let jump = last.map_or(0.0, |(kick, fell)| (r.sideways - kick).abs() - (most - fell));
                println!("{name}: {:.4} m/s sideways of {most:.4}, {jump:.4} beyond the step in lean, gain {:.1e}", r.sideways, r.gain);
                if !(r.sideways <= most * 1.05 + 1e-6 && jump < 0.04 && r.gain < 1e-8 && r.lean < 1e-3 && r.creep < 1e-6) {
                    failed.push(name.clone());
                }
                last = Some((r.sideways, most));
            }
        }
    }
    assert!(failed.is_empty(), "kicked: {failed:?}");
}

/// A craft that lands well over on one edge, its other side too high to
/// strike with it, turns about that edge as one impact without a bounce
/// turns it: its angular momentum about the edge is what it was.
#[test]
fn a_landing_on_an_edge_turns_the_craft_about_it() {
    for (degrees, down) in [(4.0f64, 1.0), (7.0, 3.0), (-7.0, 3.0), (12.0, 5.0)] {
        let mut world = World::new(Params { rocking_damping: 0.0, ..params() });
        ground(&mut world, Mesh::One, (0.0, 0.0));
        // A slab 2 m by 2 m by 1 m, leaning about the north axis.
        let (half, tall) = (1.0, 1.0);
        let slab: Vec<V3> = (0..8).map(|i| V3::new(if i & 1 == 0 { -half } else { half }, if i & 2 == 0 { 0.0 } else { tall }, if i & 4 == 0 { -half } else { half })).collect();
        let lean = degrees.to_radians();
        let rotation = Q::from_scaled_axis(V3::Z * lean) * Q::from_rotation_arc(V3::Y, V3::X);
        let low = slab.iter().map(|p| (rotation * *p).x).fold(f64::INFINITY, f64::min);
        let position = V3::X * (R + 0.21 - low);
        let v = world.add_vessel(body(vec![slab], 1000.0), RigidState { rotation, ..standing(position, -V3::X * down) }, false);
        // No gravity: only the impact changes its motion.
        let mut turned = None;
        for _ in 0..100 {
            let before = world.centre_of_mass(v);
            world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: V3::ZERO }]);
            let rate = world.state(v).angular_velocity;
            if rate != V3::ZERO {
                turned = Some((rate, before));
                break;
            }
        }
        let (rate, _) = turned.expect("it lands");
        // From its centre of mass to the edge: along the ground and down.
        let (along, below) = (half * lean.abs().cos() - tall / 2.0 * lean.abs().sin(), half * lean.abs().sin() + tall / 2.0 * lean.abs().cos());
        let k2 = ((2.0 * half).powi(2) + tall * tall) / 12.0;
        let hand = down * along / (k2 + along * along + below * below);
        println!("{degrees} degrees at {down} m/s: turns at {:.5} rad/s, by hand {hand:.5}", rate.length());
        assert!((rate.length() - hand).abs() < 0.005 * hand, "{degrees} degrees at {down} m/s: {} rad/s, not {hand}", rate.length());
        assert!(rate.z * lean < 0.0, "it turns toward the flat");
    }
}

/// What is on the ground is not falling into it: at the end of every step
/// each of the craft's points there has been stopped, whatever turn the ground
/// gave the craft in stopping it. Feet that trip, sliding at up to 6 m/s,
/// strike with no turn at all and leave with a fast one.
#[test]
fn what_is_on_the_ground_is_not_falling_into_it() {
    let mut worst = 0.0f64;
    for along in [0.0, 1.0, 3.0, 6.0] {
        for down in [0.5, 2.0, 5.0] {
            for lean in [0.0, 0.03, 0.2] {
                for damping in [0.0, ROCKING_DAMPING] {
                    let mut w = World::new(Params { rocking_damping: damping, ..params() });
                    ground(&mut w, Mesh::One, (0.0, 0.0));
                    let points = prism(16, 0.0, 3.0, 0.9);
                    let rotation = Q::from_scaled_axis(V3::Z * -lean) * Q::from_rotation_arc(V3::Y, V3::X);
                    let low = points.iter().map(|&q| (rotation * q).x).fold(f64::INFINITY, f64::min);
                    let state = RigidState { position: V3::X * (R - low + 0.013), velocity: V3::Y * along - V3::X * down, rotation, angular_velocity: V3::ZERO };
                    let v = w.add_vessel(body(vec![points.clone()], 3000.0), state, false);
                    for k in 0..150 {
                        w.step(&[VesselInput { handle: v, loads: vec![], gravity: -V3::X * G0 }]);
                        let s = w.state(v);
                        for &p in &points {
                            let r = s.rotation * p;
                            if (s.position + r).x - R < 1e-7 {
                                let closing = -(s.velocity + s.angular_velocity.cross(r)).x;
                                worst = worst.max(closing);
                                assert!(closing < 1e-3, "{along} m/s along, {down} down, lean {lean}, damping {damping}, step {k}: a point on the ground closes at {closing} m/s");
                            }
                        }
                    }
                }
            }
        }
    }
    println!("closing at no more than {worst:.1e} m/s");
}

/// Feet that differ: one a few millimetres short of the plane of the other
/// three is stopped with them, but it has not struck. It is not reported
/// hit, whatever its tolerance, and at rest it is still off the ground.
#[test]
fn a_foot_that_does_not_reach_the_ground_has_not_struck() {
    for down in [1.0, 3.0, 10.0] {
        let mut world = World::new(params());
        ground(&mut world, Mesh::One, (0.0, 0.0));
        let foot = |id: u32, e: f64, n: f64, up: f64| PartSpec {
            id, parent: None, pose: (V3::ZERO, Q::IDENTITY), mass_kg: 500.0, joint: None, crash_tolerance_m_s: 0.0,
            hulls: vec![prism(8, up, 1.0, 0.1).into_iter().map(|p| p + V3::new(e, 0.0, n)).collect()],
        };
        // The fourth is inside the triangle of the others.
        let parts = vec![foot(1, 2.0, 0.0, 0.0), foot(2, -1.0, 1.7, 0.0), foot(3, -1.0, -1.7, 0.0), foot(4, 0.1, 0.1, 0.005)];
        let v = world.add_vessel(parts, standing(V3::X * (R + 0.3), -V3::X * down), false);
        let mut struck = std::collections::BTreeMap::new();
        for _ in 0..250 {
            let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: -V3::X * G0 }]);
            let r = &r.vessels[0];
            struck.extend(r.crashed.iter().copied().zip(r.impact_speeds.iter().copied()));
        }
        let closing = (down * down + 2.0 * G0 * 0.3).sqrt();
        println!("{down} m/s: struck {struck:?}, closing at {closing}");
        assert_eq!(struck.keys().copied().collect::<Vec<_>>(), [0, 1, 2], "at {down} m/s");
        assert!(struck.values().all(|s| (s - closing).abs() < 0.25), "at {down} m/s: {struck:?}, not {closing}");
        assert!(world.contacts(v).iter().filter(|c| c.part == 3).all(|c| c.impulse_n_s == 0.0 && c.depth_m < -0.0049), "the short foot carries nothing at rest");
    }
}

/// What a short foot bears of a landing (the test above) is no more than it
/// would if it were as long as the others and really struck, at the same
/// speed: stopping it with them cannot break it. Whether it stands inside
/// the others or is a corner that comes down after them, however short it
/// is, and wherever in a step the landing falls. And while it is off the
/// ground it is not reported touching, nor any point of it.
#[test]
fn a_short_foot_bears_no_more_than_one_that_strikes() {
    // The most the fourth foot's joint bears in a landing: pull or push,
    // shear, N, and bending, N·m.
    let land = |place: (f64, f64), short: f64, down: f64, gap: f64| {
        let mut world = World::new(params());
        ground(&mut world, Mesh::One, (0.0, 0.0));
        let slab: Vec<V3> = (0..8).map(|i| V3::new(if i & 1 == 0 { -1.7 } else { 1.7 }, if i & 2 == 0 { 1.0 } else { 2.0 }, if i & 4 == 0 { -1.7 } else { 1.7 })).collect();
        let hub = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![slab], mass_kg: 3000.0, joint: None, crash_tolerance_m_s: 1e9 };
        let foot = |id: u32, (e, n): (f64, f64), up: f64| PartSpec {
            id, parent: Some(0), pose: (V3::ZERO, Q::IDENTITY), mass_kg: 100.0, crash_tolerance_m_s: 1e9,
            hulls: vec![prism(8, up, 1.0, 0.1).into_iter().map(|p| p + V3::new(e, 0.0, n)).collect()],
            joint: Some(JointSpec { at: V3::new(e, 1.0, n), axis: V3::Y, node_size: 1, breaking_force_kn: 1e9, breaking_torque_knm: 1e9, surface: false }),
        };
        let parts = vec![hub, foot(2, (1.5, -1.5), 0.0), foot(3, (-1.5, -1.5), 0.0), foot(4, (-1.5, 1.5), 0.0), foot(5, place, short)];
        let feet: Vec<V3> = parts[4].hulls[0].iter().copied().filter(|p| p.y == short).collect();
        let v = world.add_vessel(parts, standing(V3::X * (R + gap), -V3::X * down), false);
        let mut most = [0.0f64; 3];
        for _ in 0..100 {
            let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: -V3::X * G0 }]);
            let l = world.joint_loads(v)[3];
            assert_eq!(l.part, 4);
            for (m, l) in most.iter_mut().zip([l.axial_n.abs(), l.shear_n, l.bending_n_m]) {
                *m = m.max(l);
            }
            // How far it is off the ground after the step.
            let s = world.state(v);
            let off = feet.iter().map(|&p| (s.position + s.rotation * p).x - R).fold(f64::INFINITY, f64::min);
            let points = world.contacts(v).iter().filter(|c| c.part == 4).count();
            if off > 2e-4 {
                assert!(!r.vessels[0].touching.contains(&4) && points == 0, "{short} m short at {down} m/s: {off} m off the ground, but reported on it at {points} points");
            }
        }
        most
    };
    let mut worst = [0.0f64; 3];
    for place in [(0.2, -0.3), (1.5, 1.5)] {
        for down in [1.0, 3.0, 10.0] {
            for gap in [0.05, 0.063, 0.071, 0.088] {
                let struck = land(place, 0.0, down, gap);
                for short in [0.0005, 0.002, 0.005, 0.01, 0.02, 0.04, 0.08] {
                    let bore = land(place, short, down, gap);
                    // A level strike has nothing sideways in it. One that slid
                    // has friction's 0.8 of its push, 1 m from the joint.
                    let of = [bore[0] / struck[0], bore[1] / (0.8 * struck[0]), bore[2] / (0.8 * struck[0] * 1.0)];
                    println!("foot at {place:?}, {:.1} mm short, {down} m/s from {gap}: bore {bore:.0?} of {struck:.0?} ({of:.2?})", short * 1e3);
                    for (w, o) in worst.iter_mut().zip(of) {
                        *w = w.max(o);
                    }
                }
            }
        }
    }
    println!("at most {worst:.3?} of a real strike's push, and of the shear and bending friction could have given it");
    assert!(worst.iter().all(|&w| w <= 1.001), "a foot that fell short bore more than one that struck: {worst:?}");
}

/// A tall craft set down on a slope stands while its weight falls inside its
/// base and goes over when it does not: nothing in the contacts holds it up
/// or helps it over.
#[test]
fn it_tips_where_its_weight_leaves_its_base() {
    // A post 1 m square and 6 m tall: over its downhill edge at 1 in 6.
    let post: Vec<V3> = (0..8).map(|i| V3::new(if i & 1 == 0 { -0.5 } else { 0.5 }, if i & 2 == 0 { 0.0 } else { 6.0 }, if i & 4 == 0 { -0.5 } else { 0.5 })).collect();
    for (rise, stands, damping) in [(0.15, true), (0.165, true), (0.168, false), (0.18, false)].into_iter().flat_map(|(r, s)| [0.0, ROCKING_DAMPING, 5.0].map(|d| (r, s, d))) {
        let scene = Scene { damping, slope: (rise, 0.0), parts: body(vec![post.clone()], 2000.0), lean: (f64::atan(rise), std::f64::consts::PI), gap: 0.0005, seconds: 40.0, ..slender(4) };
        let r = run(&scene);
        println!("1 in {:.2}, damping {damping}: {r:?}", 1.0 / rise);
        assert_eq!(r.lean < 0.1, stands, "on a rise of {rise}: {r:?}");
    }
}

/// At rest is at rest, with nothing carried from step to step to hold it: on
/// a slope inside friction's cone (31° of its 38.7°), on ground that turns
/// or not, a body moves less than a millimetre in a minute.
#[test]
fn a_slope_within_friction_holds() {
    let mut scenes = Vec::new();
    for turning in [false, true] {
        for sides in [4, 16] {
            scenes.push((format!("{sides} sides, turning {turning}"), Scene { slope: (0.5, 0.33), turning, mesh: Mesh::Fine, parts: body(vec![prism(sides, 0.0, 1.0, 1.5)], 4000.0), seconds: 65.0, ..slender(4) }));
            // Set down in the slope's own plane.
            let s = &mut scenes.last_mut().unwrap().1;
            s.lean = ((0.5f64 * 0.5 + 0.33 * 0.33).sqrt().atan(), (-0.33f64).atan2(-0.5));
        }
    }
    let mut failed = Vec::new();
    for ((name, _), r) in scenes.iter().zip(run_all(&scenes)) {
        println!("{name}: {r:?}");
        // The creep of 5 s, twelve times over.
        if !(12.0 * r.creep < 1e-3 && r.lean < 1e-3) {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "crept: {failed:?}");
}

/// The state of a body with its +Y up on the ground under +X.
fn standing(position: V3, velocity: V3) -> RigidState {
    RigidState { position, velocity, rotation: Q::from_rotation_arc(V3::Y, V3::X), angular_velocity: V3::ZERO }
}

/// Friction is Coulomb's, and not a relaxed cone's (which would lift what
/// slides so that it opens the contact): a sliding body stays down, is
/// slowed by exactly µ·g, stops in v²/2µg, and in no step does the ground
/// hold it by more than µ times what it bears.
#[test]
fn a_sliding_body_is_slowed_by_friction_alone() {
    let mu = 0.8;
    for (speed, sides) in [(4.0, 4), (12.0, 16)] {
        let mut world = World::new(params());
        ground(&mut world, Mesh::One, (0.0, 0.0));
        let parts = body(vec![prism(sides, 0.0, 0.3, 1.5)], 2000.0);
        let v = world.add_vessel(parts, standing(V3::X * R, V3::Y * speed), false);
        let start = world.centre_of_mass(v);
        let (mut rise, mut over) = (0.0f64, 0.0f64);
        for _ in 0..200 {
            let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: -V3::X * G0 }]);
            let f = r.vessels[0].contact_force;
            rise = rise.max(world.centre_of_mass_velocity(v).x);
            over = over.max((f - V3::X * f.x).length() - mu * f.x);
        }
        let went = (world.centre_of_mass(v) - start).y;
        let stop = speed * speed / (2.0 * mu * G0);
        println!("{speed} m/s: went {went:.4} m of {stop:.4}, rose at {rise:.2e} m/s, friction over its limit by {over:.2e} N");
        assert!(world.centre_of_mass_velocity(v).length() < 1e-6, "it stopped");
        // To a step's motion at its speed: it stops within a substep.
        assert!((went - stop).abs() < speed * 0.02 / 8.0, "went {went} m, not {stop}");
        assert!(rise < 1e-6, "lifted at {rise} m/s");
        assert!(over < 1e-2, "held by {over} N more than friction has");
    }
}

/// Looking ahead of a fast vessel changes nothing until it touches: one that
/// skims a ridge at 200 m/s a centimetre clear of it, or falls past a
/// wall's edge as near, keeps its velocity to the last digit but for
/// gravity's, and no part of it is reported pressed, touching or crashed
/// at the closing speed of a surface it never reached.
#[test]
fn a_near_miss_is_a_miss() {
    // A roof of 30°, its ridge along north at the surface.
    let roof = |world: &mut World| {
        let s = 0.5f64;
        let v = |e: f64, n: f64| V3::X * (R - s * e.abs()) + V3::Y * e + V3::Z * n;
        world.add_terrain(1, vec![v(-50.0, -50.0), v(0.0, -50.0), v(50.0, -50.0), v(-50.0, 50.0), v(0.0, 50.0), v(50.0, 50.0)], vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]]);
    };
    // A wall 0.2 m thick and 10 m high, its face at east = 0.
    let wall = |world: &mut World| {
        let (v, t) = block(V3::new(R, 0.1, 0.0), V3::new(10.0, 0.1, 10.0));
        world.add_scenery(1, v, t);
    };
    let cube = body(vec![prism(4, 0.0, 1.0, 0.7)], 500.0);
    for (name, build, from, velocity) in [
        ("over a ridge", &roof as &dyn Fn(&mut World), V3::new(R + 0.0107, -10.1, 0.0), V3::Y * 200.0),
        ("over a ridge, askew", &roof, V3::new(R + 0.0107, -10.1, -3.0), V3::new(0.0, 200.0, 60.0)),
        ("down past a wall", &wall, V3::new(R + 14.0, -0.71, 0.0), -V3::X * 60.0),
    ] {
        let mut world = World::new(params());
        build(&mut world);
        let mut parts = cube.clone();
        parts[0].crash_tolerance_m_s = 0.0;
        let v = world.add_vessel(parts, standing(from, velocity), false);
        // It passes without gravity, so that its path is a line.
        for k in 0..20 {
            let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: V3::ZERO }]);
            assert_eq!(r.vessels[0].contact_force, V3::ZERO, "{name}: pushed at step {k}");
            assert!(r.vessels[0].crashed.is_empty(), "{name}: crashed at step {k}");
            assert_eq!(world.centre_of_mass_velocity(v), velocity, "{name}: slowed at step {k}");
            assert_eq!(world.state(v).angular_velocity, V3::ZERO, "{name}: turned at step {k}");
        }
    }
}

/// A part strikes at the speed it closes on the ground at, whatever the
/// distance it was seen from, and in the step it arrives, not before.
#[test]
fn crash_speeds_are_closing_speeds() {
    for (down, along, turning) in [(3.0, 0.0, false), (30.0, 0.0, true), (80.0, 40.0, true)] {
        let w = if turning { omega() } else { V3::ZERO };
        let mut world = World::new(params());
        ground(&mut world, Mesh::Two, (0.0, 0.0));
        let mut parts = body(vec![prism(16, 0.0, 2.0, 0.6)], 1000.0);
        parts[0].crash_tolerance_m_s = 1.0;
        let position = V3::X * (R + 7.0);
        let v = world.add_vessel(parts, RigidState { velocity: w.cross(position) - V3::X * down + V3::Y * along, ..standing(position, V3::ZERO) }, false);
        let mut struck = None;
        for k in 0..200 {
            let t = k as f64 * 0.02;
            world.set_planet_rotation(Q::from_scaled_axis(w * t), w);
            let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: V3::ZERO }]);
            if let Some(&speed) = r.vessels[0].impact_speeds.first() {
                struck = Some((t, speed));
                break;
            }
        }
        let (t, speed) = struck.expect("it lands");
        println!("{down} m/s down, {along} along: struck at {speed} m/s in the step from {t:.2} s");
        assert!((speed - down).abs() < 0.02, "struck at {speed} m/s, not {down}");
        assert!((t..=t + 0.0201).contains(&(7.0 / down)), "arrived in the step from {t} s, not at {}", 7.0 / down);
    }
}

/// Vessels on vessels: the ground's contacts are Nova's and those between
/// vessels Rapier's, solved in turn in each substep, and they agree. One
/// stands on another, and one leans over both the ground and a third: all
/// come to rest and stay, on ground that turns.
#[test]
fn vessels_rest_on_each_other_and_the_ground() {
    let w = omega();
    let turn = |t: f64| Q::from_scaled_axis(w * t);
    let mut world = World::new(params());
    ground(&mut world, Mesh::Two, (0.0, 0.0));
    let block = |h: f64, r: f64, kg: f64| body(vec![prism(4, 0.0, h, r)], kg);
    let still = |x: V3| RigidState { velocity: w.cross(x), angular_velocity: w, ..standing(x, V3::ZERO) };
    let at = |up: f64, e: f64, n: f64| V3::new(R + up, e, n);
    // A light one under a heavy one; and a plank from the ground to the
    // top of a block.
    let mut vessels = vec![
        world.add_vessel(block(1.0, 1.4, 1000.0), still(at(0.001, 0.0, 0.0)), true),
        world.add_vessel(block(2.0, 1.0, 3000.0), still(at(1.003, 0.0, 0.0)), true),
        world.add_vessel(block(0.5, 1.4, 1000.0), still(at(0.001, 10.0, 0.0)), true),
    ];
    let plank: Vec<V3> = (0..8).map(|i| V3::new(if i & 1 == 0 { -0.5 } else { 0.5 }, if i & 2 == 0 { 0.0 } else { 0.1 }, if i & 4 == 0 { -2.0 } else { 2.0 })).collect();
    let tilt = Q::from_scaled_axis(V3::Z * 0.17);
    let lie = tilt * Q::from_rotation_arc(V3::Y, V3::X);
    // Its foot on the ground beside the block, which it leans on.
    let mut s = still(at(0.0, 0.0, 0.0));
    s.rotation = lie * Q::from_scaled_axis(V3::Y * std::f64::consts::FRAC_PI_2);
    let low = plank.iter().map(|p| (s.rotation * *p).x).fold(f64::INFINITY, f64::min);
    s.position = at(0.02 - low, 7.5, 0.0);
    s.velocity = w.cross(s.position);
    vessels.push(world.add_vessel(body(vec![plank], 200.0), s, true));
    let place = |world: &World, t: f64| -> Vec<V3> { vessels.iter().map(|&v| turn(t).inverse() * world.centre_of_mass(v)).collect() };
    let mut settled = Vec::new();
    let mut last = StepReport::default();
    for k in 0..2000 {
        let t = k as f64 * 0.02;
        world.set_planet_rotation(turn(t), w);
        let inputs: Vec<_> = vessels.iter().map(|&v| VesselInput { handle: v, loads: Vec::new(), gravity: gravity(world.centre_of_mass(v)) }).collect();
        last = world.step(&inputs);
        if k == 500 {
            settled = place(&world, t + 0.02);
        }
    }
    let end = place(&world, 40.0);
    // Which stands on the ground and which on which, each told of the other.
    let [low, high, prop, plank] = vessels[..] else { unreachable!() };
    let told: Vec<_> = last.vessels.iter().map(|r| (r.handle, r.on_ground, r.against.clone())).collect();
    assert_eq!(told, [(low, true, vec![high]), (high, false, vec![low]), (prop, true, vec![plank]), (plank, true, vec![prop])]);
    for (i, (a, b)) in settled.iter().zip(&end).enumerate() {
        let speed = (world.centre_of_mass_velocity(vessels[i]) - w.cross(world.centre_of_mass(vessels[i]))).length();
        println!("vessel {i}: moved {:.2e} m in 30 s, {speed:.2e} m/s, touching {}", (*b - *a).length(), world.contacts(vessels[i]).len());
        assert!((*b - *a).length() < 5e-3, "vessel {i} crept {} m", (*b - *a).length());
        assert!(speed < 1e-3, "vessel {i} moves at {speed} m/s");
        assert!(end[i].x > R, "vessel {i} is above the ground");
    }
    let on_vessels = |v: VesselHandle| world.contacts(v).iter().filter(|c| c.impulse_n_s > 0.0).count();
    assert!(vessels.iter().all(|&v| on_vessels(v) > 0));
}

/// A closed box of half-extents `h` about `at`.
fn block(at: V3, h: V3) -> (Vec<V3>, Vec<[u32; 3]>) {
    let v = (0..8).map(|i| at + V3::new(if i & 1 == 0 { -h.x } else { h.x }, if i & 2 == 0 { -h.y } else { h.y }, if i & 4 == 0 { -h.z } else { h.z })).collect();
    let quads: [[u32; 4]; 6] = [[0, 2, 6, 4], [1, 5, 7, 3], [0, 4, 5, 1], [2, 3, 7, 6], [0, 1, 3, 2], [4, 6, 7, 5]];
    let t = quads.iter().flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]]).collect();
    (v, t)
}

/// What stands on the ground carries nothing in its contacts: taken out and
/// put into another world with what `carried` gives, it takes the same
/// steps bit for bit, rocking on it or at rest.
#[test]
fn a_vessel_on_the_ground_carries_on_the_same() {
    let s = Scene { gap: 0.3, eased: false, down: 1.0, slope: (0.01, 0.0), parts: hopper(), ..slender(4) };
    let mut a = World::new(params());
    ground(&mut a, s.mesh, s.slope);
    let v = a.add_vessel(s.parts.clone(), standing(V3::X * (R + 0.3), -V3::X), false);
    let step = |w: &mut World, v: VesselHandle| {
        let g = gravity(w.centre_of_mass(v));
        w.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: g }]);
    };
    for k in 0..1500 {
        step(&mut a, v);
        if k % 300 == 40 {
            let mut b = World::new(params());
            ground(&mut b, s.mesh, s.slope);
            let u = b.add_vessel_carried(s.parts.clone(), a.state(v), &a.carried(v));
            for _ in 0..100 {
                step(&mut a, v);
                step(&mut b, u);
                assert_eq!(a.state(v), b.state(u), "after step {k}");
            }
        }
    }
}
