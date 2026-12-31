//! Landing legs in the rigid-body physics (specs/design/landing-legs.md):
//! a craft on its legs stands still, each bearing its share (LEG-7 to
//! LEG-11); it lands where its engine bell alone would tip, takes energy out
//! and never gets any (LEG-10); a leg pressed too hard bottoms out and then
//! breaks (LEG-14); one coming out lifts the craft or stalls, and in flight
//! disturbs nothing (LEG-4, LEG-6).

mod common;
use common::*;
use nova_physics::*;

const G: f64 = 9.81;
const DT: f64 = 0.02;

/// A leg's design, as data/Parts/Stock has them.
#[derive(Clone, Copy, Debug)]
struct Model {
    travel: f64,
    preload: f64,
    spring: f64,
    damp_in: f64,
    damp_out: f64,
    strength: f64,
    rated: f64,
    mass: f64,
    lift: f64,
}

const LT1: Model = Model { travel: 0.75, preload: 30e3, spring: 60e3, damp_in: 6e3, damp_out: 90e3, strength: 120e3, rated: 20e3, mass: 50.0, lift: 40e3 };
const LT2: Model = Model { travel: 0.95, preload: 60e3, spring: 100e3, damp_in: 12e3, damp_out: 180e3, strength: 240e3, rated: 40e3, mass: 100.0, lift: 80e3 };
const LT05: Model = Model { travel: 0.8, preload: 4.5e3, spring: 9e3, damp_in: 0.8e3, damp_out: 13e3, strength: 18e3, rated: 3e3, mass: 15.0, lift: 6e3 };

/// A capsule, a tank and an engine on `n` legs round the tank.
#[derive(Clone, Debug)]
struct Craft {
    leg: Model,
    n: usize,
    /// Mass of capsule, tank and engine, kg.
    masses: [f64; 3],
    /// The feet's distance from the axis and how far below the bell they
    /// are, m, fully out.
    spread: f64,
    clear: f64,
    /// The legs' lean outward from the axis, rad.
    splay: f64,
    out: bool,
    short: f64,
}

/// Mk1 pod, FL-T400, Swivel: the owner's.
fn hopper(leg: Model) -> Craft {
    Craft { leg, n: 4, masses: [920.0, 2330.0, 1500.0], spread: 0.95, clear: 0.45, splay: 0.0, out: true, short: 0.0 }
}

/// Where the bell ends below the root's origin.
const BELL: f64 = 0.55 + 1.9 + 1.7;

impl Craft {
    fn build(&self) -> (Vec<PartSpec>, Vec<(usize, LegSpec)>) {
        let joint = |at: V3, axis: V3, surface: bool| Some(JointSpec { at, axis, node_size: 1, breaking_force_kn: 50.0, breaking_torque_knm: 50.0, surface });
        let mut parts = Vec::new();
        for (i, (top, bottom, r)) in [(0.55, -0.55, 0.625), (0.95, -0.95, 0.625), (0.0, -1.7, 0.5)].into_iter().enumerate() {
            let y = [0.0, -1.5, -2.45][i];
            parts.push(PartSpec {
                id: i as u32 + 1,
                parent: i.checked_sub(1),
                pose: (V3::new(0.0, y, 0.0), Q::IDENTITY),
                hulls: vec![prism(16, bottom, top, r)],
                mass_kg: self.masses[i],
                joint: (i > 0).then(|| joint(V3::new(0.0, y + top, 0.0), V3::Y, false).unwrap()),
                crash_tolerance_m_s: 7.0,
            });
        }
        let mut legs = Vec::new();
        for k in 0..self.n {
            let a = std::f64::consts::TAU * (k as f64 + 0.5) / self.n as f64;
            let turn = Q::from_rotation_y(a);
            let at = turn * V3::new(0.0, -2.2, 0.625);
            // The part's frame: +Z out, +Y up.
            let foot = V3::new(0.0, -(BELL - 2.2) - self.clear, self.spread - 0.625);
            let up = V3::new(0.0, self.splay.cos(), -self.splay.sin());
            let bar = |from: V3, to: V3, w: f64| -> Vec<V3> {
                [V3::X, -V3::X, V3::Z, -V3::Z].into_iter().flat_map(|d| [from + d * w, to + d * w]).collect()
            };
            let mut strut = bar(foot + up * 0.1, foot + up * (self.leg.travel + 0.3), 0.06);
            strut.push(foot);
            parts.push(PartSpec {
                id: 10 + k as u32,
                parent: Some(1),
                pose: (at, turn),
                hulls: vec![bar(V3::new(0.0, -0.4, 0.15), V3::new(0.0, 0.6, 0.15), 0.12)],
                mass_kg: self.leg.mass,
                joint: joint(at, turn * -V3::Z, true),
                crash_tolerance_m_s: 12.0,
            });
            let top = foot + up * (self.leg.travel + 0.3);
            legs.push((
                3 + k,
                LegSpec {
                    foot,
                    up,
                    strut,
                    housing: vec![bar(top, V3::new(0.0, 0.6, 0.15), 0.1)],
                    travel_m: self.leg.travel,
                    preload_n: self.leg.preload,
                    spring_n_m: self.leg.spring,
                    damping_in_n_s_m: self.leg.damp_in,
                    damping_out_n_s_m: self.leg.damp_out,
                    strength_n: self.leg.strength,
                    stop_m: 0.05,
                    out: self.out,
                    short_m: self.short,
                    up_m: self.short,
                },
            ));
        }
        (parts, legs)
    }
}

const X: V3 = V3::X;

struct Sim {
    world: World,
    h: VesselHandle,
    turning: bool,
    mass: f64,
    craft: Craft,
    parts: Vec<PartSpec>,
    legs: Vec<(usize, LegSpec)>,
    broken: Vec<usize>,
    crashed: Vec<(usize, f64)>,
    last: VesselReport,
}

/// How a craft arrives: the least height of its feet over the ground, its
/// speed down and sideways (downhill), and its lean downhill, rad.
#[derive(Clone, Copy, Debug, Default)]
struct Arrival {
    gap: f64,
    down: f64,
    side: f64,
    lean: f64,
    eased: bool,
}

fn sim(craft: &Craft, slope: f64, turning: bool, a: Arrival) -> Sim {
    let mut world = World::new(params());
    // The ground falls by `slope` per metre north (+Z).
    let at = |e: f64, n: f64| X * (R - slope * n) + V3::Y * e + V3::Z * n;
    world.add_terrain(1, vec![at(-90.0, -90.0), at(90.0, -90.0), at(90.0, 90.0), at(-90.0, 90.0)], vec![[0, 1, 2], [0, 2, 3]]);
    let (parts, legs) = craft.build();
    let rotation = Q::from_scaled_axis(X.cross(V3::Z) * a.lean) * Q::from_rotation_arc(V3::Y, X);
    let height = |q: V3| {
        let q = rotation * q;
        q.x + slope * q.z
    };
    let hulls = parts.iter().filter(|p| !(craft.out && p.id >= 10)).flat_map(|p| p.hulls.iter().flatten().map(move |q| p.pose.0 + p.pose.1 * *q));
    let feet = legs.iter().filter(|_| craft.out).map(|(i, l)| parts[*i].pose.0 + parts[*i].pose.1 * (l.foot + l.up * l.short_m));
    let low = hulls.chain(feet).map(height).fold(f64::INFINITY, f64::min);
    let position = X * (R + a.gap - low);
    let w = if turning { omega() } else { V3::ZERO };
    let state = RigidState { position, velocity: w.cross(position) - X * a.down + V3::Z * a.side, rotation, angular_velocity: w };
    let h = world.add_vessel(parts.clone(), state, a.eased);
    world.fit_legs(h, legs.clone(), None);
    let mass = total_mass(&parts);
    let mut s = Sim { world, h, turning, mass, craft: craft.clone(), parts, legs, broken: vec![], crashed: vec![], last: VesselReport { handle: h, touching: vec![], on_ground: false, against: vec![], cut: false, joints: vec![], broken: vec![], crashed: vec![], impact_speeds: vec![], gravity_force: V3::ZERO, contact_force: V3::ZERO, contact_torque: V3::ZERO } };
    s.world.set_planet_rotation(Q::IDENTITY, w);
    s
}

impl Sim {
    fn spin(&self) -> V3 {
        if self.turning {
            omega()
        } else {
            V3::ZERO
        }
    }
    fn step(&mut self) {
        let t = self.world.steps() as f64 * DT;
        self.world.set_planet_rotation(Q::from_scaled_axis(self.spin() * t), self.spin());
        // The fixed ground has a uniform field; Kerbin's has its own.
        let gravity = if self.turning { gravity(self.world.centre_of_mass(self.h)) } else { -X * G };
        let r = self.world.step(&[VesselInput { handle: self.h, loads: vec![], gravity }]);
        self.last = r.vessels[0].clone();
        self.broken.extend(&self.last.broken);
        self.crashed.extend(self.last.crashed.iter().copied().zip(self.last.impact_speeds.iter().copied()));
    }
    fn run(&mut self, seconds: f64) {
        (0..(seconds / DT).round() as usize).for_each(|_| self.step());
    }
    fn whole(&self) -> bool {
        self.broken.is_empty() && self.crashed.is_empty()
    }
    fn com(&self) -> V3 {
        let t = self.world.steps() as f64 * DT;
        Q::from_scaled_axis(-self.spin() * t) * self.world.centre_of_mass(self.h)
    }
    fn up(&self) -> V3 {
        let t = self.world.steps() as f64 * DT;
        Q::from_scaled_axis(-self.spin() * t) * (self.world.state(self.h).rotation * V3::Y)
    }
    fn lean(&self) -> f64 {
        self.up().x.clamp(-1.0, 1.0).acos().to_degrees()
    }
    /// Motion's energy, with height's and the springs', J (fixed ground).
    fn energy(&self) -> f64 {
        assert!(!self.turning);
        let s = self.world.state(self.h);
        let v = self.world.centre_of_mass_velocity(self.h);
        let l = self.world.angular_momentum(self.h);
        let springs: f64 = self.world.legs(self.h).iter().filter(|l| l.out).map(|l| {
            let (x, m) = (l.up_m.min(self.craft.leg.travel), self.craft.leg);
            0.5 * m.spring * x * x + if x < 0.005 { m.preload * x * x / 0.01 } else { m.preload * (x - 0.0025) }
        }).sum();
        0.5 * self.mass * v.length_squared() + 0.5 * l.dot(s.angular_velocity) + self.mass * G * (self.world.centre_of_mass(self.h).x - R) + springs
    }
    fn loads(&self) -> Vec<f64> {
        self.world.legs(self.h).iter().map(|l| l.load_n).collect()
    }
    /// The angle it can lean before its weight passes over the line between
    /// two feet, at its feet's present lengths, degrees, by its geometry.
    fn static_limit(&self) -> f64 {
        let s = self.world.state(self.h);
        let com = s.rotation.inverse() * (self.world.centre_of_mass(self.h) - s.position);
        let height = com.y + BELL + self.craft.clear;
        let across = (self.craft.spread) * (std::f64::consts::PI / self.craft.n as f64).cos();
        (across / height).atan().to_degrees()
    }
}

fn dropped(gap: f64) -> Arrival {
    Arrival { gap, ..Default::default() }
}

/// LEG-7, LEG-10, LEG-11: set down on level ground it comes to rest within
/// a few seconds, stands on its feet alone, each bearing a quarter, and does
/// not move for a minute; on fixed ground and on Kerbin's.
#[test]
fn stands_on_level_ground() {
    for leg in [LT1, LT2] {
        for turning in [false, true] {
            for eased in [true, false] {
                let mut s = sim(&hopper(leg), 0.0, turning, Arrival { eased, ..dropped(0.05) });
                s.run(5.0);
                let (com, up) = (s.com(), s.up());
                let weight = s.mass * if turning { gravity(com).length() - omega().length_squared() * com.length() } else { G };
                let loads = s.loads();
                println!("{turning} {eased}: loads {loads:?} weight {weight} up {:?}", s.world.legs(s.h)[0].up_m);
                assert!((loads.iter().sum::<f64>() - weight).abs() < 1e-3 * weight);
                assert!(loads.iter().all(|l| (l - weight / 4.0).abs() < 0.01 * weight));
                assert_eq!(s.last.touching, vec![3, 4, 5, 6], "on its feet");
                s.run(60.0);
                assert!(s.whole());
                println!("  creep {:.2e} turned {:.2e}", (s.com() - com).length(), s.up().angle_between(up));
                assert!((s.com() - com).length() < 1e-4 && s.up().angle_between(up) < 1e-4);
            }
        }
    }
}

/// LEG-10: with no thrust its energy (of its motion, height and springs)
/// never rises, however it comes down.
#[test]
fn takes_energy_and_gives_none() {
    for (down, side, lean, slope) in [(0.5, 0.0, 0.0, 0.0), (3.0, 1.0, 0.1, 0.0), (5.9, 1.45, 0.05, 0.0), (4.0, -1.0, -0.15, 0.1), (2.0, 2.5, 0.2, 0.17), (12.0, 0.0, 0.1, 0.0)] {
        for leg in [LT1, LT2] {
            let mut s = sim(&hopper(leg), slope, false, Arrival { down, side, lean, ..dropped(0.05) });
            let (mut last, mut worst) = (s.energy(), 0.0f64);
            for _ in 0..500 {
                s.step();
                if s.crashed.iter().any(|c| c.0 >= 3) || !s.broken.is_empty() {
                    break;
                }
                let e = s.energy();
                worst = worst.max(e - last);
                last = last.min(e);
            }
            println!("{down} {side} {lean} {slope}: gained {:.2e} m of height", worst / (s.mass * G));
            assert!(worst < 2e-3 * s.mass * G, "gained {} J", worst);
        }
    }
}

/// LEG-11: it lands with drift and lean and stands, wherever a solid craft
/// that stops dead on its feet would have too little left to go over them.
#[test]
fn lands_with_drift_and_lean() {
    for leg in [LT1, LT2] {
        for spread in [0.95, 1.6] {
            for (down, side, lean) in [(1.0, 0.5, 2.0), (3.0, 0.7, 2.0), (3.0, 1.0, 3.0), (5.9, 1.45, 0.0), (5.9, 1.45, 2.0), (4.0, 0.0, 5.0), (4.0, 2.0, 5.0)] {
                let craft = Craft { spread, ..hopper(leg) };
                let lean = f64::to_radians(lean);
                let mut s = sim(&craft, 0.0, true, Arrival { down, side, lean, ..dropped(0.05) });
                // What it takes to lift its centre of mass over two feet.
                let across = spread * std::f64::consts::FRAC_1_SQRT_2;
                let tall = across / s.static_limit().to_radians().tan();
                let reach = across.hypot(tall);
                let rise = reach - reach * ((across / tall).atan() - lean).cos();
                let tips = (2.0 * G * rise).sqrt();
                let mut most = 0.0f64;
                for _ in 0..500 {
                    s.step();
                    most = s.world.legs(s.h).iter().map(|l| l.up_m).fold(most, f64::max);
                }
                let stands = s.whole() && s.lean() < 0.1;
                println!("spread {spread}: {down} down, {side} aside, {:.0} deg: stands {stands}, tips by geometry at {tips:.2} m/s, travel used {most:.3} {:?}", lean.to_degrees(), s.crashed);
                assert!(stands || side > 0.75 * tips);
            }
        }
    }
}

/// LEG-11: on a slope it stands while its geometry lets it.
#[test]
fn stands_on_slopes_to_its_static_limit() {
    let limit = sim(&hopper(LT2), 0.0, false, dropped(0.0)).static_limit();
    for wide in [0.95, 1.6] {
        let craft = Craft { spread: wide, ..hopper(LT2) };
        for deg in [5.0f64, 10.0, 15.0, 20.0, 25.0, 30.0] {
            let slope = deg.to_radians().tan();
            // Set down square to the slope: only its weight decides.
            let mut s = sim(&craft, slope, false, Arrival { lean: deg.to_radians(), eased: true, ..dropped(0.0) });
            s.run(10.0);
            let com = s.com();
            s.run(20.0);
            let stands = s.lean() < deg + 6.0;
            println!("spread {wide}: {deg} deg: stands {stands}, lean {:.2}, crept {:.2e}, limit by geometry {:.1}", s.lean(), (s.com() - com).length(), s.static_limit());
            let bound = s.static_limit();
            if deg < bound - 4.0 {
                assert!(stands && s.whole() && (s.com() - com).length() < 1e-3, "{deg} deg");
            }
            if deg > bound + 0.5 {
                assert!(!stands, "{deg} deg is past {bound}");
            }
        }
    }
    println!("limit {limit}");
}

/// LEG-12, LEG-14: harder and harder landings: the springs, then the stop,
/// then the legs break, and not the tank above them.
#[test]
fn hard_landings_break_the_leg() {
    for (name, leg, clear, splay) in [("LT-1", LT1, 0.45, 0.0), ("LT-2", LT2, 0.45, 0.0), ("LT-05", LT05, 0.45, f64::to_radians(15.8))] {
        let per = leg.rated / G * 4.0 - 4.0 * leg.mass;
        let k = per / 4750.0;
        // Clear by more than the travel: the legs' own limits.
        let craft = Craft { masses: [920.0 * k, 2330.0 * k, 1500.0 * k], clear: clear + 0.6, splay, ..hopper(leg) };
        let mut bottoms = None;
        let mut breaks = None;
        let mut last = 0.0;
        for i in 1..=60 {
            let down = i as f64 * 0.25;
            let mut s = sim(&craft, 0.0, false, Arrival { down, ..dropped(0.01) });
            let mut most = 0.0f64;
            for _ in 0..200 {
                s.step();
                most = s.world.legs(s.h).iter().map(|l| l.up_m).fold(most, f64::max);
                if !s.crashed.is_empty() || !s.broken.is_empty() {
                    break;
                }
            }
            assert!(s.broken.is_empty(), "{name} at {down}: a joint broke: {:?}", s.broken);
            if s.crashed.is_empty() && breaks.is_none() {
                assert!(most + 1e-9 >= last, "more speed, less travel");
                last = most;
                if most > leg.travel && bottoms.is_none() {
                    bottoms = Some(down);
                }
                if down == 4.0 {
                    println!("{name} at 4 m/s, rated load: uses {most:.3} of {}", leg.travel);
                    assert!(most < leg.travel, "LEG-12");
                }
            } else if breaks.is_none() {
                assert!(s.crashed.iter().all(|c| c.0 >= 3), "{name}: the leg first: {:?}", s.crashed);
                breaks = Some(down);
            }
        }
        println!("{name} at rated load: bottoms out at {bottoms:?}, breaks at {breaks:?}");
        assert!(bottoms.unwrap() < breaks.unwrap());
    }
}

/// LEG-4: a craft on its bell is lifted by its legs coming out, at the
/// motor's pace, and let down again; the motor of a leg that bears more
/// than it can lift waits.
#[test]
fn legs_lift_a_standing_craft_and_let_it_down() {
    // Its feet are on their axis above the ground.
    let craft = Craft { clear: 0.35, out: false, short: 0.5, ..hopper(LT1) };
    let mut s = sim(&craft, 0.0, false, Arrival { eased: true, ..dropped(0.0) });
    s.run(3.0);
    let stood = s.world.state(s.h).position.x;
    let mut short = 0.5;
    let pace = 0.4;
    let mut fastest = 0.0f64;
    let mut drive = |s: &mut Sim, dir: f64| {
        let load = s.loads().into_iter().fold(0.0, f64::max);
        let rate = if dir < 0.0 { -pace * (1.0 - load / LT1.lift).clamp(0.0, 1.0) } else { pace };
        let rate = (rate * DT).clamp(-short, 0.5 - short) / DT;
        let d: Vec<LegDrive> = (3..7).map(|part| LegDrive { part, out: true, short_m: short, rate_m_s: rate, give_m: 0.375 }).collect();
        s.world.drive_legs(s.h, &d);
        s.step();
        short += rate * DT;
        fastest = fastest.max(s.world.centre_of_mass_velocity(s.h).length());
        short
    };
    for _ in 0..400 {
        drive(&mut s, -1.0);
    }
    let lifted = s.world.state(s.h).position.x - stood;
    println!("lifted {lifted:.3} m, loads {:?}, fastest {fastest:.2}", s.loads());
    assert!((lifted - (0.35 - s.world.legs(s.h)[0].up_m)).abs() < 5e-3);
    assert!(lifted > 0.15 && fastest < 0.5 && s.whole() && s.lean() < 0.1);
}

#[test]
fn legs_let_a_craft_down_onto_its_bell() {
    let craft = Craft { clear: 0.35, ..hopper(LT1) };
    let mut s = sim(&craft, 0.0, false, Arrival { eased: true, ..dropped(0.0) });
    s.run(4.0);
    let mut fastest = 0.0f64;
    for i in 0..100 {
        let short = (i as f64 * 0.4 * DT).min(0.75);
        let d: Vec<LegDrive> = (3..7).map(|part| LegDrive { part, out: true, short_m: short, rate_m_s: 0.4, give_m: 0.0 }).collect();
        s.world.drive_legs(s.h, &d);
        s.step();
        fastest = fastest.max(s.world.centre_of_mass_velocity(s.h).length());
    }
    let d: Vec<LegDrive> = (3..7).map(|part| LegDrive { part, out: false, short_m: 0.75, rate_m_s: 0.0, give_m: 0.0 }).collect();
    s.world.drive_legs(s.h, &d);
    s.run(3.0);
    println!("fastest {fastest}, touching {:?}, lean {}", s.last.touching, s.lean());
    // A foot drawn from under it lets it fall until it has caught it up: at
    // most twice the motor's pace.
    assert!(fastest < 0.81 && s.whole() && s.last.touching == vec![2] && s.lean() < 0.05);
}

/// LEG-6: legs swinging out in free flight keep the craft's centre of mass,
/// momentum and angular momentum; one that swings alone turns it only as its
/// moved mass does.
#[test]
fn swinging_out_in_flight_keeps_momentum() {
    let craft = Craft { out: false, short: 0.5, ..hopper(LT1) };
    let mut s = sim(&craft, 0.0, false, Arrival { gap: 500.0, side: 3.0, ..dropped(0.0) });
    s.run(0.1);
    let (com, v, l) = (s.world.centre_of_mass(s.h), s.world.centre_of_mass_velocity(s.h), s.world.angular_momentum(s.h));
    let w = s.world.state(s.h).angular_velocity;
    s.world.drive_legs(s.h, &[LegDrive { part: 3, out: true, short_m: 0.5, rate_m_s: -0.4, give_m: 0.0 }]);
    assert!((s.world.centre_of_mass(s.h) - com).length() < 1e-9);
    assert!((s.world.centre_of_mass_velocity(s.h) - v).length() < 1e-12);
    assert!((s.world.angular_momentum(s.h) - l).length() < 1e-6 * (1.0 + l.length()));
    assert!((s.world.state(s.h).angular_velocity - w).length() < 1e-3);
    assert!(s.world.legs(s.h)[0].out);
}

/// LEG-3: a leg with no room to swing stays in.
#[test]
fn a_leg_with_no_room_stays_folded() {
    // Its foot would be on its axis 0.4 m under the ground.
    let craft = Craft { clear: 0.9, out: false, short: 0.5, ..hopper(LT1) };
    let mut s = sim(&craft, 0.0, false, Arrival { eased: true, ..dropped(0.0) });
    s.run(2.0);
    let com = s.com();
    for _ in 0..50 {
        let d: Vec<LegDrive> = (3..7).map(|part| LegDrive { part, out: true, short_m: 0.5, rate_m_s: 0.0, give_m: 0.375 }).collect();
        s.world.drive_legs(s.h, &d);
        s.step();
    }
    assert!(s.world.legs(s.h).iter().all(|l| !l.out));
    assert!((s.com() - com).length() < 1e-4);
}

/// LEG-18: built again from what it carries it takes the same steps, bit
/// for bit, in the middle of a landing.
#[test]
fn carries_on_the_same() {
    let mut a = sim(&hopper(LT1), 0.05, true, Arrival { down: 3.0, side: 1.0, lean: 0.05, ..dropped(0.05) });
    a.run(0.3);
    let mut b = sim(&hopper(LT1), 0.05, true, dropped(0.0));
    b.world.remove_vessel(b.h);
    let carried = a.world.carried(a.h);
    b.h = b.world.add_vessel_carried(a.parts.clone(), a.world.state(a.h), &carried);
    let mut legs = a.legs.clone();
    for ((_, spec), l) in legs.iter_mut().zip(a.world.legs(a.h)) {
        (spec.out, spec.up_m) = (l.out, l.up_m);
    }
    b.world.fit_legs(b.h, legs, Some(&carried));
    let t0 = a.world.steps();
    for i in 0..200 {
        for s in [&mut a, &mut b] {
            let t = (t0 + i) as f64 * DT;
            s.world.set_planet_rotation(Q::from_scaled_axis(omega() * t), omega());
            let gravity = gravity(s.world.centre_of_mass(s.h));
            s.world.step(&[VesselInput { handle: s.h, loads: vec![], gravity }]);
        }
        assert_eq!(a.world.state(a.h), b.world.state(b.h), "step {i}");
        let ups = |s: &Sim| s.world.legs(s.h).iter().map(|l| l.up_m.to_bits()).collect::<Vec<_>>();
        assert_eq!(ups(&a), ups(&b));
    }
}

/// LEG-16: what the ground does to a foot is what the leg's joint carries.
#[test]
fn a_legs_joint_carries_its_load() {
    let mut s = sim(&hopper(LT1), 0.0, false, Arrival { eased: true, ..dropped(0.0) });
    s.run(5.0);
    let joints = s.world.joint_loads(s.h);
    for l in s.world.legs(s.h) {
        let j = joints.iter().find(|j| j.part == l.part).unwrap();
        // Attached on the tank's side: along its axis the foot's push is
        // shear, less the leg's own weight.
        assert!((j.shear_n - (l.load_n - LT1.mass * G)).abs() < 1.0, "{j:?} {l:?}");
        assert!((l.force.x - l.load_n).abs() < 1.0);
    }
    // The tank carries the capsule: compression, its weight.
    let tank = joints.iter().find(|j| j.part == 1).unwrap();
    assert!((tank.axial_n + 920.0 * G).abs() < 1.0, "{tank:?}");
}

/// LEG-13: on another vessel's deck its legs are solid at the length they
/// have, and it stands on them.
#[test]
fn stands_on_another_vessel() {
    let mut s = sim(&hopper(LT1), 0.0, false, dropped(2.05));
    let deck = PartSpec {
        id: 100,
        parent: None,
        pose: (V3::ZERO, Q::IDENTITY),
        hulls: vec![vec![V3::new(-4.0, -1.0, -4.0), V3::new(4.0, -1.0, -4.0), V3::new(-4.0, -1.0, 4.0), V3::new(4.0, -1.0, 4.0), V3::new(-4.0, 1.0, -4.0), V3::new(4.0, 1.0, -4.0), V3::new(-4.0, 1.0, 4.0), V3::new(4.0, 1.0, 4.0)]],
        mass_kg: 40e3,
        joint: None,
        crash_tolerance_m_s: 50.0,
    };
    let state = RigidState { position: X * (R + 1.0), velocity: V3::ZERO, rotation: Q::from_rotation_arc(V3::Y, X), angular_velocity: V3::ZERO };
    let d = s.world.add_vessel(vec![deck], state, false);
    let mut com = V3::ZERO;
    for i in 0..1000 {
        let g = -X * G;
        s.world.step(&[VesselInput { handle: s.h, loads: vec![], gravity: g }, VesselInput { handle: d, loads: vec![], gravity: g }]);
        if i == 500 {
            com = s.world.centre_of_mass(s.h);
        }
    }
    println!("lean {} creep {}", s.lean(), (s.com() - com).length());
    assert!(s.lean() < 0.5 && (s.com() - com).length() < 5e-3);
    assert!(s.world.contacts(s.h).iter().all(|c| c.part >= 3));
}

/// What meets another vessel is a leg as it stands: its foot where its strut
/// has it when it is out, its folded shape when it is folded, and never the
/// other shape.
#[test]
fn a_leg_meets_what_it_would_touch() {
    let slab = |x: f64| -> Vec<V3> { prism(8, x - 0.5, x, 6.0) };
    for (out, short) in [(true, 0.0), (true, 0.3), (false, 0.0)] {
        // Its lowest is `gap` over the deck: the foot, or the bell.
        for gap in [0.01, 0.1, 0.4] {
            let craft = Craft { out, short, ..hopper(LT1) };
            let mut s = sim(&craft, 0.0, false, dropped(5.0));
            let deck = PartSpec { id: 100, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![slab(0.0)], mass_kg: 1e4, joint: None, crash_tolerance_m_s: 50.0 };
            let state = RigidState { position: X * (R + 5.0 - gap), velocity: V3::ZERO, rotation: Q::from_rotation_arc(V3::Y, X), angular_velocity: V3::ZERO };
            let d = s.world.add_vessel(vec![deck], state, false);
            let what = format!("out {out}, drawn in {short}, {gap} m over the deck");
            assert_eq!(s.world.meet(s.h, d, V3::ZERO, 0.02), gap < 0.02, "{what}");
            assert!(s.world.meet(s.h, d, -X * gap, 0.02), "{what}, moved onto it");
            assert_eq!(s.world.meet(s.h, d, -X * (gap / 2.0), 0.02), gap / 2.0 < 0.02, "{what}, moved half way");
            // Shifted onto it, it stands there with its legs as they were.
            s.world.shift(s.h, -X * (gap - 0.01));
            assert!(s.world.meet(s.h, d, V3::ZERO, 0.02), "{what}, shifted onto it");
            assert!(!s.world.meet(s.h, d, X * 0.1, 0.0), "{what}, shifted and clear of it");
        }
    }
}

impl Sim {
    /// The energy of its motion alone, J, and what gravity gives it in the
    /// next step.
    fn motion(&self) -> (f64, f64) {
        let u = self.world.centre_of_mass_velocity(self.h);
        let turning = 0.5 * self.world.angular_momentum(self.h).dot(self.world.state(self.h).angular_velocity);
        (0.5 * self.mass * u.length_squared() + turning, self.mass * (G * DT * -u.x + 0.5 * (G * DT).powi(2)))
    }

    /// What the parts destroyed can take out of a motion (VES-3), J.
    fn worth(&self, gone: &[usize]) -> f64 {
        gone.iter().map(|&i| 0.5 * self.parts[i].mass_kg * self.parts[i].crash_tolerance_m_s.powi(2)).sum()
    }

    /// Until something is destroyed: that step's report, and the speed
    /// down before it.
    fn until_a_loss(&mut self) -> Option<(VesselReport, (f64, f64), f64)> {
        for _ in 0..150 {
            let (motion, down) = (self.motion(), -self.world.centre_of_mass_velocity(self.h).x);
            self.step();
            if !self.last.crashed.is_empty() {
                return Some((self.last.clone(), motion, down));
            }
        }
        None
    }
}

/// VES-3, LEG-15: a craft that comes down on its side wrecks the legs under
/// it. They take no more out of its motion than they are worth, the rest
/// keeps the rest of its speed, and what the wrecked legs bore, and so what
/// they pulled on the tank with, is only what slowed it.
#[test]
fn a_leg_wrecked_by_a_strike_takes_what_it_is_worth() {
    for out in [true, false] {
        for down in [14.0, 20.0, 50.0, 90.0] {
            let what = format!("out {out}, {down} m/s");
            let craft = Craft { out, ..hopper(LT1) };
            let mut s = sim(&craft, 0.0, false, Arrival { down, lean: std::f64::consts::FRAC_PI_2, ..dropped(0.05) });
            let (r, (before, given), speed) = s.until_a_loss().expect("the legs strike");
            assert!(r.crashed.iter().any(|&i| i >= 3), "{what}: a leg: {:?}", r.crashed);
            let (after, worth) = (s.motion().0, s.worth(&r.crashed));
            let took = before + given - after;
            println!("{what}: {:?} destroyed took {took:.0} J of {worth:.0}", r.crashed);
            assert!(took > 0.99 * worth && took < 1.01 * worth + 1e-6 * before, "{what}: took {took} J, worth {worth}");
            let left = -s.world.centre_of_mass_velocity(s.h).x;
            let force = s.mass * ((speed - left) / DT + G);
            for l in s.world.joint_loads(s.h).iter().filter(|l| r.crashed.contains(&l.part)) {
                let on = (l.axial_n.powi(2) + l.shear_n.powi(2)).sqrt();
                assert!(on < 1.05 * force + 1e3, "{what}: {on} N on leg {}'s joint by {force} N", l.part);
            }
            assert!(r.broken.iter().all(|i| r.crashed.contains(i)), "{what}: joints broken: {:?}", r.broken);
        }
    }
}

/// VES-3 with LEG-14: a bell that crumples while the legs still press takes
/// what it is worth and no more, besides what the legs give in the same
/// step, which is theirs: they go on bearing what they report.
#[test]
fn a_bell_crumples_between_standing_legs() {
    let mut seen = 0;
    for down in [9.0, 10.0, 12.0, 15.0, 25.0, 50.0] {
        for leg in [LT1, LT2, LT05] {
            let craft = Craft { clear: 0.3, ..hopper(leg) };
            let mut s = sim(&craft, 0.0, false, Arrival { down, ..dropped(0.01) });
            let Some((r, _, speed)) = s.until_a_loss() else { continue };
            if r.crashed != [2] {
                continue;
            }
            seen += 1;
            let left = -s.world.centre_of_mass_velocity(s.h).x;
            let legs: f64 = s.loads().iter().sum::<f64>() * DT / s.mass;
            assert!(legs > 0.0);
            let on_legs = speed + G * DT - legs;
            let took = 0.5 * s.mass * (on_legs * on_legs - left * left);
            let worth = s.worth(&[2]);
            println!("{down} m/s on {} kg legs: {speed:.2} to {left:.2} m/s, the legs {legs:.2}; the bell took {took:.0} J of {worth:.0}", leg.mass);
            assert!(took > 0.98 * worth && took < 1.02 * worth, "{down} m/s: took {took} J, worth {worth}");
        }
    }
    assert!(seen > 6, "{seen}");
}

/// LEG-14: legs pressed through their stops have slowed the craft by their
/// strength and no more, and it goes on with the rest of its speed.
#[test]
fn legs_pressed_through_pass_on_no_more_than_their_strength() {
    for leg in [LT1, LT2, LT05] {
        for down in [15.0, 25.0, 50.0, 90.0] {
            let mut s = sim(&Craft { clear: 1.5, ..hopper(leg) }, 0.0, false, Arrival { down, ..dropped(0.01) });
            let mut fell = 0.0;
            while s.last.crashed.is_empty() && fell < 100.0 {
                s.step();
                fell += 1.0;
            }
            if s.last.crashed.is_empty() {
                assert!(down < 25.0, "the legs hold {down} m/s");
                continue;
            }
            let r = s.last.clone();
            assert!(r.crashed.iter().all(|&i| i >= 3), "{down} m/s: {:?}", r.crashed);
            let left = -s.world.centre_of_mass_velocity(s.h).x;
            let most = fell * DT * (4.0 * leg.strength / s.mass - G);
            println!("{down} m/s on {} kg legs: goes on at {left:.2} m/s", leg.mass);
            assert!(left >= down - most - 0.01 && left < down + G * DT * fell, "{down} m/s: left at {left}, {most} at most taken");
        }
    }
}
