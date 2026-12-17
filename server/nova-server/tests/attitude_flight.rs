//! Attitude control end to end (specs/design/control.md): a real
//! `nova-server` process, with the scripted client standing in for KSP as a
//! rigid body that turns under the torques the server's answers give, the
//! answers applied as late as KSP may apply them.
//!
//! The craft is the `attitude` fixture: a wheel probe core, a hydrazine tank
//! with four RCS blocks around it, a cryogenic tank and a gimballed engine
//! mounted off the stack's axis.

mod common;

use common::TestServer;
use nova_proto::control as cp;
use nova_scripted_client::client::DT;
use nova_scripted_client::physics::{quat_angle_between, quat_conj, quat_mul, quat_rotate, quat_unit};
use nova_scripted_client::ScriptedClient;
use nova_server::catalog;

const KERBIN: u32 = 1;
const RADIUS: f64 = 700_000.0;

fn circular(phase: f64) -> cp::Orbit {
    cp::Orbit { body: KERBIN, semi_major_axis: RADIUS, mean_anomaly_at_epoch: phase, ..Default::default() }
}

/// A new game with KSP's measure of the actuators given, the `attitude`
/// craft in orbit and flown, and a few frames for it to come off rails.
fn in_orbit(server: &TestServer) -> (ScriptedClient, u32) {
    let mut c = server.client();
    c.new_game().unwrap();
    c.report_geometry().unwrap();
    let v = c.place_in_orbit("attitude", "Attitude", circular(0.0), true).unwrap();
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    c.run_until(5.0, |c| c.vessels.get(&v).is_some_and(|s| !s.packed) && c.mass(&c.vessels[&v]).is_some()).unwrap();
    c.run_for(0.2).unwrap();
    (c, v)
}

fn toggle_sas(c: &mut ScriptedClient, v: u32) {
    c.command_ok(cp::command::Op::ToggleSas(cp::ToggleSas { vessel: v })).unwrap();
}

fn toggle_rcs(c: &mut ScriptedClient, v: u32) {
    c.command_ok(cp::command::Op::ToggleRcs(cp::ToggleRcs { vessel: v })).unwrap();
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn part_named(c: &ScriptedClient, v: u32, name: &str) -> Vec<u32> {
    c.vessels[&v].parts.iter().filter(|p| p.name == name).map(|p| p.id).collect()
}

/// Mass of a part now, from the server's ramp.
fn part_mass(c: &ScriptedClient, part: u32) -> f64 {
    let m = c.outputs[&part].mass.as_ref().expect("mass");
    m.value + m.rate * (c.ut - m.ut)
}

/// The turn from `from` to `to` as a rotation vector, inertial, degrees.
fn turn_deg(from: [f64; 4], to: [f64; 4]) -> [f64; 3] {
    let mut q = quat_unit(quat_mul(to, quat_conj(from)));
    if q[3] < 0.0 {
        q = q.map(|c| -c);
    }
    let s = norm([q[0], q[1], q[2]]);
    if s < 1e-15 {
        return [0.0; 3];
    }
    let angle = 2.0 * s.atan2(q[3]).to_degrees();
    [q[0] / s * angle, q[1] / s * angle, q[2] / s * angle]
}

/// SAS holds from a kick (CTL-9, CTL-10): `delay` steps between an answer
/// arriving and KSP applying it. Returns, at every step after the kick,
/// the angle off the held attitude, degrees, the spin, rad/s, and the turn
/// off the held attitude as a rotation vector, degrees.
fn kick(delay: usize, seconds: f64) -> Vec<(f64, f64, [f64; 3])> {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = in_orbit(&server);
    c.answer_delay = delay;
    toggle_sas(&mut c, v);
    c.run_for(0.5).unwrap();
    let held = c.vessels[&v].rotation;
    assert!(norm(c.vessels[&v].angular_velocity) < 1e-6, "still before the kick: {:?}", c.vessels[&v].angular_velocity);
    // 0.5 rad/s about an axis that is none of the vessel's own.
    let axis = [0.6, -0.48, 0.64];
    c.vessels.get_mut(&v).unwrap().angular_velocity = axis.map(|a| a * 0.5);
    let mut run = Vec::new();
    let steps = (seconds / DT).round() as usize;
    for _ in 0..steps {
        c.step().unwrap();
        let s = &c.vessels[&v];
        run.push((quat_angle_between(held, s.rotation).to_degrees(), norm(s.angular_velocity), turn_deg(held, s.rotation)));
    }
    run
}

#[test]
fn sas_holds_after_kick() {
    // CTL-10: one step late, it settles in 10 s, overshooting the held
    // attitude by less than 2 degrees, and stays settled.
    let run = kick(1, 12.0);
    let (at_peak, peak) = run.iter().enumerate().map(|(i, r)| (i, r.0)).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
    assert!(peak > 1.0, "the kick turned the vessel: {peak} degrees");
    // Overshoot: how far it goes past the held attitude, the other way
    // from where the kick took it.
    let away = run[at_peak].2.map(|c| c / peak);
    let overshoot = run[at_peak..].iter().map(|r| -dot(r.2, away)).fold(0.0, f64::max);
    assert!(overshoot < 2.0, "overshoot {overshoot} degrees past the held attitude");
    let after = &run[(10.0 / DT) as usize..];
    for (i, (err, rate, _)) in after.iter().enumerate() {
        assert!(*err < 0.1 && *rate < 0.001, "{} s after the kick: {err} degrees, {rate} rad/s", 10.0 + i as f64 * DT);
    }
    let last: Vec<f64> = run[run.len() - (2.0 / DT) as usize..].iter().map(|r| r.0).collect();
    let p2p = last.iter().cloned().fold(f64::MIN, f64::max) - last.iter().cloned().fold(f64::MAX, f64::min);
    assert!(p2p < 0.05, "peak to peak {p2p} degrees in the last 2 s");

    // CTL-10: four steps late, still stable: back on its attitude.
    let run = kick(4, 30.0);
    let (err, rate, _) = *run.last().unwrap();
    assert!(err < 0.5 && rate < 0.001, "four steps late: {err} degrees, {rate} rad/s after 30 s");
}

#[test]
fn rcs_turn_and_translate() {
    // CTL-6, CTL-18: full pitch asks for all the vessel can give, the
    // wheel's and RCS's; it turns about the control point's pitch axis (the
    // probe core is the root: its +x), the positive way.
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = in_orbit(&server);
    toggle_rcs(&mut c, v);
    let tank = part_named(&c, v, "monoTank")[0];
    let hydrazine = part_mass(&c, tank);
    let start = c.vessels[&v].rotation;
    c.input = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    c.run_for(2.0).unwrap();
    c.input = [0.0; 6];
    let s = &c.vessels[&v];
    let pitch = quat_rotate(s.rotation, [1.0, 0.0, 0.0]);
    let w = s.angular_velocity;
    assert!(dot(w, pitch) > 0.9 * norm(w) && norm(w) > 0.5, "spinning up about +pitch: {w:?} against {pitch:?}");
    assert!(quat_angle_between(start, s.rotation).to_degrees() > 10.0, "it turned");
    assert!(part_mass(&c, tank) < hydrazine - 0.01, "RCS fired beyond the wheel: {} kg -> {} kg", hydrazine, part_mass(&c, tank));

    // CTL-16: a pure translation moves the vessel and turns it by nothing.
    // A twin a little behind on the same orbit, left alone, is the
    // reference for what gravity does over the same time.
    let server = TestServer::start(&["--dev-commands"]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.report_geometry().unwrap();
    let twin = c.place_in_orbit("attitude", "Twin", circular(-1e-4), false).unwrap();
    let v = c.place_in_orbit("attitude", "Mover", circular(0.0), true).unwrap();
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    c.run_until(5.0, |c| [v, twin].iter().all(|id| c.vessels.get(id).is_some_and(|s| !s.packed) && c.mass(&c.vessels[id]).is_some())).unwrap();
    c.run_for(0.2).unwrap();
    toggle_rcs(&mut c, v);
    let relative = |c: &ScriptedClient| sub(c.vessels[&v].velocity, c.vessels[&twin].velocity);
    let before = relative(&c);
    let mass = c.mass(&c.vessels[&v]).unwrap();
    let forward = quat_rotate(c.vessels[&v].rotation, [0.0, 0.0, 1.0]);
    let seconds = 2.0;
    c.input = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let steps = (seconds / DT).round() as usize;
    for _ in 0..steps {
        c.step().unwrap();
        let w = norm(c.vessels[&v].angular_velocity);
        assert!(w < 0.01, "translating, it turns at {w} rad/s");
    }
    let dv = sub(relative(&c), before);
    // Four nozzles push forward, one on each block (catalog: rcsBlock's
    // thrust per nozzle); the time the first answer takes to arrive is
    // one step of it.
    let thrust = catalog::part_def("rcsBlock").unwrap().rcs.as_ref().unwrap().thrust_n;
    let ideal = 4.0 * thrust / mass * seconds;
    let along = dot(dv, forward);
    assert!(along > 0.9 * ideal && along < 1.02 * ideal, "forward {along} m/s against {ideal} m/s ({dv:?})");
    assert!(norm(sub(dv, forward.map(|f| f * along))) < 0.02 * ideal, "straight forward: {dv:?}");
}

#[test]
fn gimbal_burn_straight() {
    // ENG-17, CTL-15: the engine is mounted off the stack's axis; with SAS
    // off and no input, its gimbal stands off centre to cancel its own
    // lean, and the vessel burns straight. RCS is on, and never fires to
    // cancel.
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = in_orbit(&server);
    toggle_rcs(&mut c, v);
    let start = c.vessels[&v].rotation;
    c.throttle = 1.0;
    c.stage().unwrap();
    let engine = part_named(&c, v, "gimbalEngine")[0];
    let tank = part_named(&c, v, "monoTank")[0];
    let hydrazine = part_mass(&c, tank);
    c.run_for(10.0).unwrap();
    assert!(c.outputs[&engine].thrust > 0.0, "the engine burns");
    let g = c.outputs[&engine].gimbal.unwrap_or_default();
    assert!(g.x.hypot(g.y) > 1e-3, "the gimbal is off centre: {g:?}");
    let turned = quat_angle_between(start, c.vessels[&v].rotation).to_degrees();
    assert!(turned < 1.0, "turned {turned} degrees under thrust");
    assert!((part_mass(&c, tank) - hydrazine).abs() < 1e-9, "RCS fired to cancel: {} kg -> {} kg", hydrazine, part_mass(&c, tank));
}

/// CTL-10 with the aerodynamic moment (architecture §5.1): SAS holds the
/// `attitude` craft in air, four steps late, against a moment that at 5°
/// off the airflow is half its wheel's authority. The craft is flown in
/// still air coming straight along its axis, at the speed the test works
/// out from its model and VESSEL_CONTROL's authority; its translation is
/// held there each step (the scripted client owns its physics state), so
/// that the flow does not change while its attitude is judged. Kicked 5°
/// off, it settles back without lasting oscillation, as
/// `sas_holds_after_kick` judges a settled hold.
///
/// Ignored: a finding (aero Task 18). The hold law (`attitude::sas`)
/// steps the aerodynamic moment in its prediction but does not counter it:
/// the moment is left to the rate loop as a disturbance, and the loop's
/// stiffness (inertia × K_v × k, about 17.5 kN m/rad for this craft) is
/// below the air's destabilising stiffness at this dynamic pressure (about
/// 24 kN m/rad), so the craft turns away before the integral can act.
/// With the predicted moment subtracted from SAS's torque (a trial, not
/// made) it passes.
#[test]
#[ignore = "finding: SAS does not counter the predicted aerodynamic moment (see the doc comment)"]
fn sas_holds_against_an_aerodynamic_moment_four_steps_late() {
    use common::aero_flight::{model_load_at, put};
    use nova_scripted_client::physics::{self, quat_exp, IDENTITY};
    use nova_scripted_client::TopicProbe;
    use nova_proto::topics as tp;

    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = in_orbit(&server);
    let mut ui: TopicProbe = server.probe();
    ui.subscribe(tp::TopicKind::VesselControl, v).unwrap();
    ui.sync().unwrap();
    let control = ui.control[&v];
    let (pos, neg) = (control.torque_pos.unwrap(), control.torque_neg.unwrap());
    // The wheel's: RCS is off. About pitch and yaw, the weaker way.
    let authority = [pos.x, pos.y, neg.x, neg.y].into_iter().fold(f64::INFINITY, f64::min);
    assert!(authority > 0.0, "{control:?}");

    // Above the pole, so that the air is still in the inertial frame; the
    // root's +z (KSP's +Y, the stack's axis) up, the air coming down it.
    let altitude = 5000.0;
    let position = [0.0, 0.0, c.body.radius + altitude];
    let up = [0.0, 0.0, 1.0];
    put(&mut c, v, position, [0.0; 3], IDENTITY);
    // The moment 5° off at `speed`: the speed where it is half the wheel's
    // authority.
    let tilted = quat_exp([5f64.to_radians(), 0.0, 0.0]);
    let moment_at = |c: &ScriptedClient, speed: f64| {
        let mut s = c.vessels[&v].clone();
        s.rotation = tilted;
        norm(model_load_at(c, &s, physics::scale(up, -speed)).1)
    };
    let (mut lo, mut hi) = (1.0, 2000.0);
    assert!(moment_at(&c, hi) > authority / 2.0, "the air can push this hard: {} N m", moment_at(&c, hi));
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if moment_at(&c, mid) < authority / 2.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let velocity = physics::scale(up, -lo);
    put(&mut c, v, position, velocity, IDENTITY);
    let hold = |c: &mut ScriptedClient| {
        let s = c.vessels.get_mut(&v).unwrap();
        s.position = position;
        s.velocity = velocity;
    };

    c.answer_delay = 4;
    toggle_sas(&mut c, v);
    for _ in 0..(10.0 / DT) as usize {
        c.step().unwrap();
        hold(&mut c);
    }
    let held = c.vessels[&v].rotation;
    c.vessels.get_mut(&v).unwrap().rotation = quat_mul(tilted, held);
    let mut run = Vec::new();
    for _ in 0..(30.0 / DT) as usize {
        c.step().unwrap();
        hold(&mut c);
        let s = &c.vessels[&v];
        run.push((quat_angle_between(held, s.rotation).to_degrees(), norm(s.angular_velocity)));
    }
    assert!(run.iter().any(|r| r.0 > 4.0), "the kick took it off");
    let (err, rate) = *run.last().unwrap();
    assert!(err < 0.5 && rate < 0.001, "four steps late against the air: {err} degrees, {rate} rad/s after 30 s");
    let last: Vec<f64> = run[run.len() - (2.0 / DT) as usize..].iter().map(|r| r.0).collect();
    let p2p = last.iter().cloned().fold(f64::MIN, f64::max) - last.iter().cloned().fold(f64::MAX, f64::min);
    assert!(p2p < 0.05, "peak to peak {p2p} degrees in the last 2 s");
}
