//! Joint loads, the contact split, breakage and crash (design §5.2 "Joint
//! loads and breakage"): every joint's load is the inverse dynamics of the
//! rigid vessel over its part tree, the contact total is what its motion
//! needs beyond the known forces, shared among the touching parts by the
//! structure's and the ground's stiffness; a joint breaks when its load,
//! smoothed over 40 ms, passes its strength, and a part is destroyed when it
//! first touches faster than its crash tolerance.

mod common;
use common::*;
use nova_physics::*;

/// The largest gauge (force or torque share) in a report.
fn max_gauge(r: &StepReport) -> f64 {
    r.vessels
        .iter()
        .flat_map(|v| &v.joints)
        .map(|j| j.force.max(j.torque) as f64)
        .fold(0.0, f64::max)
}

/// A stack falling freely, in orbit, carries nothing at its joints: every
/// part accelerates as gravity alone would move it.
#[test]
fn free_fall_carries_nothing() {
    let mut world = World::new(params());
    let r0 = R + 100_000.0;
    let state = RigidState {
        position: V3::new(r0, 0.0, 0.0),
        velocity: V3::new(0.0, (MU / r0).sqrt(), 0.0),
        rotation: Q::from_rotation_arc(V3::Y, V3::X),
        angular_velocity: V3::ZERO,
    };
    let v = world.add_vessel(stack(&heavy()), state, false);
    let mut worst = 0.0f64;
    for _ in 0..500 {
        let g = gravity(world.centre_of_mass(v));
        let r = world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: g,
        }]);
        assert_eq!(r.vessels[0].joints.len(), heavy().len() - 1);
        assert!(r.vessels[0].touching.is_empty());
        worst = worst.max(max_gauge(&r));
    }
    println!("free_fall_carries_nothing: worst gauge {worst:.3e} of strength over 10 s");
    assert!(
        worst < 1e-6,
        "a joint in free fall carries {worst} of its strength"
    );
}

/// On the pad, each joint carries in compression the weight felt of
/// everything above it (on Kerbin's turning pad the weight felt is gravity
/// less the pad's centripetal acceleration).
#[test]
fn stack_at_rest_carries_weight_above() {
    let defs = heavy();
    let mut world = World::new(params());
    add_pad(&mut world, 1);
    let position = V3::new(R + stack_depth(&defs) + 0.002, 0.0, 0.0);
    let state = RigidState {
        position,
        velocity: omega().cross(position),
        rotation: Q::from_rotation_arc(V3::Y, V3::X),
        angular_velocity: omega(),
    };
    let v = world.add_vessel(stack(&defs), state, true);
    let mut worst = 0.0f64;
    for k in 0..500 {
        let t = k as f64 * 0.02;
        world.set_planet_rotation(planet_rotation(t), omega());
        let com = world.centre_of_mass(v);
        let g = gravity(com);
        world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: g,
        }]);
        if t < 5.0 {
            continue;
        }
        let felt = (omega().cross(omega().cross(com)) - g).length();
        let loads = world.joint_loads(v);
        assert_eq!(loads.len(), defs.len() - 1);
        for l in loads {
            let above: f64 = defs[..l.part].iter().map(|d| d.mass).sum::<f64>() * felt;
            let err = (l.axial_n + above).abs() / above;
            if k == 499 {
                println!(
                    "stack_at_rest_carries_weight_above: joint above {} carries {:.1} kN axial, weight above {:.1} kN (error {:.2e}), shear {:.2e} N, bending {:.2e} N·m",
                    defs[l.part].name,
                    l.axial_n / 1e3,
                    above / 1e3,
                    err,
                    l.shear_n,
                    l.bending_n_m
                );
            }
            worst = worst.max(err);
        }
    }
    assert!(worst < 0.005, "axial load off the weight above by {worst}");
}

/// On soft ground the joints are as good as rigid, so the rocket lying on
/// its side is a rigid beam on a uniform elastic foundation: the pressure
/// is linear along the length it rests on, and each joint's bending moment
/// follows by statics (the rapier spike's `winkler_check`). "Soft" is
/// against the joints: the Jumbos' patches (7.5 m by 0.6 m) on 1e4 N/m³
/// are 1e-5 of the joint between them, so the closed form's rigid beam
/// holds to 0.01 %; the joints' share of the split grows with the ground's
/// stiffness (0.4 kN·m at 1e5, 3.8 at 1e6).
#[test]
fn winkler_split_matches_closed_form() {
    let defs = heavy();
    let mut world = World::new(Params {
        ground_stiffness_n_m3: 1e4,
        ..params()
    });
    add_flat_ground(&mut world, 1);
    // On its side along +X, root at -X, a face of every prism down.
    let face = std::f64::consts::PI / 16.0;
    let rotation = Q::from_rotation_z(std::f64::consts::FRAC_PI_2) * Q::from_rotation_y(face);
    let state = RigidState {
        position: V3::new(-12.0, 1.25 * face.cos() + 0.002, 0.0),
        velocity: V3::ZERO,
        rotation,
        angular_velocity: V3::ZERO,
    };
    let parts = stack(&defs);
    let v = world.add_vessel(parts.clone(), state, true);
    for _ in 0..250 {
        world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: V3::new(0.0, -G0, 0.0),
        }]);
    }
    let s = world.state(v);
    let to_world = |p: V3| s.position + s.rotation * p;
    // Along the rocket: each part's mass centre and weight, and where it
    // rests (the Jumbos: the only parts as wide as the contact).
    let centre = |i: usize| {
        to_world(parts[i].pose.0 + V3::new(0.0, (defs[i].top + defs[i].bottom) / 2.0, 0.0)).x
    };
    let mass: Vec<(f64, f64)> = (0..defs.len())
        .map(|i| (centre(i), defs[i].mass * G0))
        .collect();
    let wsum: f64 = mass.iter().map(|m| m.1).sum();
    let xg = mass.iter().map(|m| m.0 * m.1).sum::<f64>() / wsum;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (i, d) in defs.iter().enumerate() {
        if d.radius >= 1.25 {
            for y in [d.top, d.bottom] {
                let x = to_world(parts[i].pose.0 + V3::new(0.0, y, 0.0)).x;
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    // p(x) = p0 + p1 (x - xm) over [lo, hi]: total wsum, centre xg.
    let len = hi - lo;
    let xm = 0.5 * (lo + hi);
    let p0 = wsum / len;
    let p1 = wsum * (xg - xm) / (len.powi(3) / 12.0);
    let loads = world.joint_loads(v);
    assert_eq!(loads.len(), defs.len() - 1);
    for l in loads {
        let i = l.part;
        let xj = to_world(parts[i].joint.unwrap().at).x;
        // The child's side of the joint: the parts after it (a stack).
        let child_side = |x: f64| if centre(i) > xj { x > xj } else { x < xj };
        let mut m = -mass[i..].iter().map(|(x, w)| w * (x - xj)).sum::<f64>();
        let n = 20000;
        for k in 0..n {
            let x = lo + len * (k as f64 + 0.5) / n as f64;
            if child_side(x) {
                m += (p0 + p1 * (x - xm)) * (len / n as f64) * (x - xj);
            }
        }
        println!(
            "winkler_split_matches_closed_form: joint above {}: solve {:.2} kN·m, rigid beam on foundation {:.2} kN·m",
            defs[i].name,
            l.bending_n_m / 1e3,
            m.abs() / 1e3
        );
        assert!(
            (l.bending_n_m - m.abs()).abs() < 100.0,
            "joint above {}: {} N·m against {} N·m",
            defs[i].name,
            l.bending_n_m,
            m.abs()
        );
    }
}

/// The heavy stack dropped upright onto flat ground at `speed`: which
/// joints broke and which parts were destroyed over 3 s.
fn drop(speed: f64) -> (Vec<usize>, Vec<usize>) {
    let defs = heavy();
    let mut world = World::new(params());
    add_flat_ground(&mut world, 1);
    let state = RigidState {
        position: V3::new(0.0, stack_depth(&defs) + 0.02, 0.0),
        velocity: V3::new(0.0, -speed, 0.0),
        rotation: Q::IDENTITY,
        angular_velocity: V3::ZERO,
    };
    let v = world.add_vessel(stack(&defs), state, false);
    let (mut broken, mut crashed) = (Vec::new(), Vec::new());
    let mut worst = 0.0f64;
    for _ in 0..150 {
        let r = world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: V3::new(0.0, -G0, 0.0),
        }]);
        broken.extend(&r.vessels[0].broken);
        crashed.extend(&r.vessels[0].crashed);
        worst = worst.max(max_gauge(&r));
    }
    let names = |v: &[usize]| v.iter().map(|&i| defs[i].name).collect::<Vec<_>>();
    println!(
        "hard_landing_breaks_and_crashes: at {speed} m/s broken {:?}, crashed {:?}, worst gauge {:.3}",
        names(&broken),
        names(&crashed),
        worst
    );
    (broken, crashed)
}

#[test]
fn hard_landing_breaks_and_crashes() {
    let (broken, crashed) = drop(15.0);
    assert!(
        !broken.is_empty() || !crashed.is_empty(),
        "a 15 m/s landing broke and destroyed nothing"
    );
    let (broken, crashed) = drop(2.0);
    assert!(broken.is_empty(), "a 2 m/s landing broke {broken:?}");
    assert!(crashed.is_empty(), "a 2 m/s landing destroyed {crashed:?}");
}

/// The step a hard landing stops the stack is carried by its joints: the
/// joint above the part that hits is in compression, the stack above it
/// stopped through it, also when the solver stops the part from its
/// prediction distance and it ends the step clear of the ground.
#[test]
fn impact_compresses_the_joint_above() {
    let defs = heavy();
    let mut world = World::new(params());
    add_flat_ground(&mut world, 1);
    let speed = 15.0;
    let state = RigidState {
        position: V3::new(0.0, stack_depth(&defs) + 0.02, 0.0),
        velocity: V3::new(0.0, -speed, 0.0),
        rotation: Q::IDENTITY,
        angular_velocity: V3::ZERO,
    };
    let v = world.add_vessel(stack(&defs), state, false);
    let bottom = defs.len() - 1;
    for k in 0..50 {
        let before = world.state(v).velocity;
        let r = world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: V3::new(0.0, -G0, 0.0),
        }]);
        if !r.vessels[0].crashed.contains(&bottom) {
            continue;
        }
        // The stack above the engine was stopped through its joint: at
        // least its weight, and as much as its momentum's change.
        let dv = world.state(v).velocity.y - before.y;
        let above: f64 = defs[..bottom].iter().map(|d| d.mass).sum();
        let stopping = above * (dv / 0.02 + G0);
        let l = world
            .joint_loads(v)
            .into_iter()
            .find(|l| l.part == bottom)
            .unwrap();
        println!(
            "impact_compresses_the_joint_above: step {k}, Δv {dv:.2} m/s; joint above {} axial {:.2} MN, the stack above stopped by {:.2} MN; touching {:?}",
            defs[bottom].name,
            l.axial_n / 1e6,
            stopping / 1e6,
            r.vessels[0].touching
        );
        assert!(stopping > 0.0);
        assert!(
            l.axial_n < 0.0,
            "the joint above the impact is in tension: {} N",
            l.axial_n
        );
        assert!(
            (l.axial_n + stopping).abs() < 0.01 * stopping,
            "axial {} N against {} N",
            l.axial_n,
            -stopping
        );
        return;
    }
    panic!("the engine never hit");
}

/// The rapier spike's pancake (202 parts, eight radial stacks on surface
/// joints) let go 15° from upright on flat ground topples, and breaks
/// joints by the time it hits: tipped, it stands on one radial stack's
/// engine, whose joints carry the whole craft's weight across them; and
/// as it lands, the radial stacks above the core hang off their decouplers.
/// Standing upright for as long, it breaks nothing.
///
/// (The spike's `heavy` and `lifter` stacks are marginal: they land on
/// their widest tanks and the stack above is stopped in one step, which
/// the 40 ms smoothing holds under the threshold. The lifter's TD-12 takes
/// 33.6 MN·m for a step, 2.7 times its strength, against the spike's
/// 40.6 MN·m on analytic cylinders, which broke it.)
#[test]
fn topple_breaks_a_joint() {
    let fall = |tilt_deg: f64| {
        let (parts, _) = pancake();
        let mut world = World::new(params());
        add_flat_ground(&mut world, 1);
        let rotation = Q::from_rotation_z(tilt_deg.to_radians());
        let low = parts
            .iter()
            .flat_map(|p| {
                p.hulls[0]
                    .iter()
                    .map(move |q| (rotation * (p.pose.0 + *q)).y)
            })
            .fold(f64::INFINITY, f64::min);
        let state = RigidState {
            position: V3::new(0.0, -low + 0.01, 0.0),
            velocity: V3::ZERO,
            rotation,
            angular_velocity: V3::ZERO,
        };
        let v = world.add_vessel(parts, state, false);
        let (mut broke, mut first_break, mut landed) = (0, None, None);
        for k in 0..750 {
            let r = world.step(&[VesselInput {
                handle: v,
                loads: Vec::new(),
                gravity: V3::new(0.0, -G0, 0.0),
            }]);
            let rv = &r.vessels[0];
            let t = (k + 1) as f64 * 0.02;
            if !rv.broken.is_empty() {
                first_break.get_or_insert(t);
            }
            broke += rv.broken.len();
            // It has landed once its top is lying down.
            let s = world.state(v);
            if (s.rotation * V3::Y).y < 0.1 {
                landed.get_or_insert(t);
            }
        }
        (broke, first_break, landed)
    };
    let (broke, first, landed) = fall(15.0);
    println!(
        "topple_breaks_a_joint: from 15°: {broke} joints broken, the first at {first:?} s; lying from {landed:?} s"
    );
    assert!(broke > 0, "a 15° topple broke nothing");
    assert!(landed.is_some(), "the pancake did not topple");
    assert!(
        first.unwrap() <= landed.unwrap(),
        "nothing broke before or at the landing"
    );
    let (broke, first, _) = fall(0.0);
    assert_eq!(
        broke, 0,
        "standing broke {broke} joints, the first at {first:?} s"
    );
}

/// The rapier spike's crude atmosphere on each part of a stack (1.225 kg/m³,
/// 5.6 km scale height; cross-flow drag on the side, Cd 1.2 ∝ sin²α; and on
/// the exposed top, the root's, Cd 0.5), against air turning with the planet
/// plus `wind`. Returns the loads and the largest dynamic pressure, Pa.
fn air(
    world: &World,
    v: VesselHandle,
    defs: &[Def],
    parts: &[PartSpec],
    wind: V3,
) -> (Vec<PartLoad>, f64) {
    let s = world.state(v);
    let mut out = Vec::new();
    let mut q_max = 0.0f64;
    for (i, d) in defs.iter().enumerate() {
        let c = s.position
            + s.rotation * (parts[i].pose.0 + V3::new(0.0, (d.top + d.bottom) / 2.0, 0.0));
        let air = omega().cross(c) + wind;
        let rel = s.velocity + s.angular_velocity.cross(c - s.position) - air;
        let speed = rel.length();
        if speed < 1.0 {
            continue;
        }
        let rho = 1.225 * (-(c.length() - R).max(0.0) / 5600.0).exp();
        let q = 0.5 * rho * speed * speed;
        let axis = s.rotation * V3::Y;
        let vh = rel / speed;
        let cos_a = vh.dot(axis);
        let lat = vh - axis * cos_a;
        let sin_a = lat.length();
        let side = 2.0 * d.radius * (d.top - d.bottom);
        let mut f = -lat * (q * side * 1.2 * sin_a);
        if i == 0 && cos_a > 0.0 {
            f -= axis * (q * std::f64::consts::PI * d.radius * d.radius * 0.5 * cos_a * cos_a);
        }
        out.push(PartLoad {
            part: i,
            force: f,
            at: c,
            torque: V3::ZERO,
        });
        q_max = q_max.max(q);
    }
    (out, q_max)
}

/// The lifter flown off Kerbin's pad for 60 s (the rapier spike's `flight`
/// section): both engines at full thrust after a second on the pad,
/// gimballed (at most 2°) to follow a pitch program to 40° from 8 s to
/// 45 s, through a 25 m/s crosswind from 20 s. Nothing breaks, and no gauge
/// reaches its strength.
#[test]
fn gravity_turn_breaks_nothing() {
    let defs = lifter();
    let parts = stack(&defs);
    let mass: f64 = defs.iter().map(|d| d.mass).sum();
    let mut world = World::new(params());
    add_pad(&mut world, 1);
    let position = V3::new(R + stack_depth(&defs) + 0.002, 0.0, 0.0);
    let v = world.add_vessel(
        parts.clone(),
        RigidState {
            position,
            velocity: omega().cross(position),
            rotation: Q::from_rotation_arc(V3::Y, V3::X),
            angular_velocity: omega(),
        },
        true,
    );
    // The stack's moment of inertia across its axis, for the controller.
    let y = stack_origins(&defs);
    let yc = (0..defs.len())
        .map(|i| (y[i] + (defs[i].top + defs[i].bottom) / 2.0) * defs[i].mass)
        .sum::<f64>()
        / mass;
    let inertia: f64 = (0..defs.len())
        .map(|i| {
            let d = &defs[i];
            let h = d.top - d.bottom;
            let dy = y[i] + (d.top + d.bottom) / 2.0 - yc;
            d.mass * ((3.0 * d.radius * d.radius + h * h) / 12.0 + dy * dy)
        })
        .sum();
    let engines: Vec<usize> = (0..defs.len())
        .filter(|&i| defs[i].thrust_n > 0.0)
        .collect();

    let dt = 0.02;
    let (mut worst, mut q_max, mut alt) = (0.0f64, 0.0f64, 0.0);
    for k in 0..3000 {
        let t = k as f64 * dt;
        world.set_planet_rotation(planet_rotation(t), omega());
        let s = world.state(v);
        let com = world.centre_of_mass(v);
        alt = com.length() - R;
        // Up and east at the launch site, turning with the planet.
        let (up, east) = (planet_rotation(t) * V3::X, planet_rotation(t) * V3::Y);
        let pitch = 40f64.to_radians() * ((t - 8.0) / (45.0 - 8.0)).clamp(0.0, 1.0);
        let target = up * pitch.cos() + east * pitch.sin();
        let axis = s.rotation * V3::Y;
        // A PD on the attitude, ω_n 0.7 rad/s, as gimbal angle.
        let rate = s.angular_velocity - omega();
        let want = (axis.cross(target) * 0.5 - (rate - axis * rate.dot(axis)) * 1.0) * inertia;
        let mut loads = Vec::new();
        if t >= 1.0 {
            let lever_thrust: f64 = engines
                .iter()
                .map(|&i| {
                    let base = s.position
                        + s.rotation * (parts[i].pose.0 + V3::new(0.0, defs[i].bottom, 0.0));
                    (com - base).length() * defs[i].thrust_n
                })
                .sum();
            let sin_max = defs[engines[0]].gimbal_deg.to_radians().sin();
            let sin_d = (want.length() / lever_thrust).min(sin_max);
            let u = axis.cross(want.normalize_or_zero());
            for &i in &engines {
                let base =
                    s.position + s.rotation * (parts[i].pose.0 + V3::new(0.0, defs[i].bottom, 0.0));
                let dir = axis * (1.0 - sin_d * sin_d).sqrt() + u * sin_d;
                loads.push(PartLoad {
                    part: i,
                    force: dir * defs[i].thrust_n,
                    at: base,
                    torque: V3::ZERO,
                });
            }
        }
        let gust = ((t - 20.0) / 2.0).clamp(0.0, 1.0) * if t < 50.0 { 1.0 } else { 0.0 };
        let (aero, q) = air(&world, v, &defs, &parts, V3::new(0.0, 0.0, -25.0 * gust));
        q_max = q_max.max(q);
        loads.extend(aero);
        let r = world.step(&[VesselInput {
            handle: v,
            loads,
            gravity: gravity(com),
        }]);
        let rv = &r.vessels[0];
        assert_eq!(rv.joints.len(), defs.len() - 1);
        assert!(rv.broken.is_empty(), "at {t:.2} s broke {:?}", rv.broken);
        assert!(
            rv.crashed.is_empty(),
            "at {t:.2} s destroyed {:?}",
            rv.crashed
        );
        worst = worst.max(max_gauge(&r));
    }
    let s = world.state(v);
    let tilt = (s.rotation * V3::Y)
        .dot(planet_rotation(60.0) * V3::X)
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    println!(
        "gravity_turn_breaks_nothing: {:.0} t to {:.1} km, {:.0}° from vertical, max q {:.1} kPa; worst gauge {:.1} % of strength",
        mass / 1e3,
        alt / 1e3,
        tilt,
        q_max / 1e3,
        worst * 100.0
    );
    assert!(alt > 1000.0, "the lifter did not fly ({alt} m)");
    assert!(worst < 1.0, "a gauge reached {worst} of its strength");
}

/// What a step costs (`cargo test --release -p nova-physics --test loads
/// step_cost -- --ignored --nocapture`): the 202-part pancake standing and
/// lying on flat ground.
#[test]
#[ignore]
fn step_cost() {
    let (parts, _) = pancake();
    for lying in [false, true] {
        let mut world = World::new(params());
        add_flat_ground(&mut world, 1);
        // Lowest point under the root, turned.
        let rotation = if lying {
            Q::from_rotation_z(std::f64::consts::FRAC_PI_2)
        } else {
            Q::IDENTITY
        };
        let low = parts
            .iter()
            .flat_map(|p| {
                p.hulls[0]
                    .iter()
                    .map(move |q| (rotation * (p.pose.0 + *q)).y)
            })
            .fold(f64::INFINITY, f64::min);
        let state = RigidState {
            position: V3::new(0.0, -low + 0.002, 0.0),
            velocity: V3::ZERO,
            rotation,
            angular_velocity: V3::ZERO,
        };
        let v = world.add_vessel(parts.clone(), state, true);
        let mut total = 0.0;
        let (mut touching, mut broke) = (0, 0);
        for k in 0..300 {
            let t0 = std::time::Instant::now();
            let r = world.step(&[VesselInput {
                handle: v,
                loads: Vec::new(),
                gravity: V3::new(0.0, -G0, 0.0),
            }]);
            if k >= 100 {
                total += t0.elapsed().as_secs_f64();
            }
            touching = r.vessels[0].touching.len();
            broke += r.vessels[0].broken.len();
        }
        println!(
            "step_cost: pancake ({} parts) {}: {} touching, {} joints broken (a lying pancake's upper radial stacks are cantilevers), {:.0} µs per step (Rapier and loads)",
            parts.len(),
            if lying { "lying" } else { "standing" },
            touching,
            broke,
            total / 200.0 * 1e6
        );
    }
}

/// Progressive failure (design §5.2): one load solution can overload a
/// whole chain of joints that the first break would unload, so a step
/// breaks only the most overloaded joint along each path to the root and
/// leaves the rest for the next step's load to decide. The four-part
/// stack in free space, its engine (the foot) pulled away from the stack
/// hard enough that every joint is several times over its strength: each
/// step breaks one joint, the first the foot's, which carries the most
/// (everything above it is pulled through it).
#[test]
fn progressive_failure_breaks_the_worst_joint_first_one_per_step() {
    let (parts, _) = small();
    let foot = parts.len() - 1;
    let mut world = World::new(params());
    let state = RigidState {
        position: V3::new(R + 100_000.0, 0.0, 0.0),
        velocity: V3::ZERO,
        rotation: Q::IDENTITY,
        angular_velocity: V3::ZERO,
    };
    let v = world.add_vessel(parts.clone(), state, false);
    // Down the stack (-Y), through the engine's centre: tension only.
    let pull = 3e9;
    let mut per_step = Vec::new();
    for _ in 0..10 {
        let s = world.state(v);
        let at = s.position + s.rotation * parts[foot].pose.0;
        let r = world.step(&[VesselInput {
            handle: v,
            loads: vec![PartLoad {
                part: foot,
                force: s.rotation * V3::new(0.0, -pull, 0.0),
                at,
                torque: V3::ZERO,
            }],
            gravity: V3::ZERO,
        }]);
        per_step.push(r.vessels[0].broken.clone());
    }
    println!("progressive failure: broken per step {per_step:?}");
    let all: Vec<usize> = per_step.iter().flatten().copied().collect();
    assert!(
        per_step.iter().all(|b| b.len() <= 1),
        "more than one joint of one path broke in a step: {per_step:?}"
    );
    assert_eq!(
        all.first(),
        Some(&foot),
        "the foot's joint carries the most"
    );
    let mut sorted = all.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        sorted,
        (1..parts.len()).collect::<Vec<_>>(),
        "every overloaded joint goes in the end, once"
    );
}
