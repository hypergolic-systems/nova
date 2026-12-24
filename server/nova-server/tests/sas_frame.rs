//! The reference frame SAS and the navball share (specs/design/control.md
//! CTL-9, CTL-25), flown through the protocol on the server's own physics.

mod common;

use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::world::{Kinematics, ReferenceFrame};

const KSP: u64 = 1;
const UI: u64 = 2;
const KERBIN: u32 = 1;
const KERBIN_RADIUS: f64 = 600_000.0;
const TICKS_PER_S: usize = 50;

/// The core with a KSP that answers every request for ground with flat
/// ground at the body's radius, and a UI.
struct Rig {
    core: Core,
    now: f64,
    next_command: u32,
    /// VESSEL_CONTROL as the UI holds it, every payload it was sent.
    shown: Vec<tp::VesselControl>,
    /// The control state as KSP was told it, every one.
    told: Vec<cp::VesselControlState>,
    /// The last `SetEditorCraft` directive.
    directive: u32,
}

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-sas-frame-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Rig {
    fn new(name: &str) -> Rig {
        let config = Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            rules: Default::default(),
            nova_terrain: false,
        };
        let core = Core::with_catalog(config, nova_server::catalog::Catalog::builtin().clone());
        let mut rig = Rig { core, now: 0.0, next_command: 1, shown: Vec::new(), told: Vec::new(), directive: 0 };
        rig.feed(Input::ControlOpened(KSP));
        rig.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() })) }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::geometry_report()));
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.control {
            match &m.kind {
                Some(cp::server_to_client::Kind::TerrainWanted(w)) => {
                    let quads = common::flat_quads(w, self.core.bodies(), 0.0);
                    self.try_command(cp::command::Op::TerrainQuads(quads));
                }
                Some(cp::server_to_client::Kind::PartUpdates(u)) => self.told.extend(u.vessels.iter().filter_map(|v| v.control.clone())),
                Some(cp::server_to_client::Kind::SetEditorCraft(d)) => self.directive = d.directive,
                _ => {}
            }
        }
        for (_, m) in &out.topics {
            for e in &m.events {
                if let Some(tp::server_event::Kind::Data(tp::TopicData { payload: Some(tp::topic_data::Payload::Control(c)), .. })) = &e.kind {
                    self.shown.push(c.clone());
                }
            }
        }
        out
    }

    fn topic(&mut self, kind: tp::client_message::Kind) -> Output {
        self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }))
    }

    fn try_command(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        let out = self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) })) }));
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) if r.id == id => Some(r.clone()),
                _ => None,
            })
            .expect("a result")
    }

    fn command(&mut self, op: cp::command::Op) -> u32 {
        let r = self.try_command(op);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        r.vessel
    }

    /// A UI operation; its answer.
    fn ui(&mut self, op: tp::command::Op) -> tp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        let out = self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        let events = out.topics.iter().flat_map(|(_, m)| &m.events);
        events
            .filter_map(|e| match &e.kind {
                Some(tp::server_event::Kind::Result(r)) if r.id == id => Some(r.clone()),
                _ => None,
            })
            .next()
            .expect("a result")
    }

    fn choose(&mut self, v: u32, frame: tp::ReferenceFrame) {
        let r = self.ui(tp::command::Op::SetReferenceFrame(tp::SetReferenceFrame { vessel: v, frame: frame as i32 }));
        assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    }

    /// `craft` in flight on an orbit `altitude` m up, in the server's
    /// physics, its VESSEL_CONTROL subscribed to.
    fn in_orbit(name: &str, craft: &str, altitude: f64) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        let orbit = cp::Orbit { body: KERBIN, semi_major_axis: KERBIN_RADIUS + altitude, ..Default::default() };
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        rig.watch(v);
        rig.run(0.1);
        assert!(rig.core.physics().holds(v));
        (rig, v)
    }

    fn watch(&mut self, v: u32) {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 1, topic: Some(tp::TopicRef { kind: tp::TopicKind::VesselControl as i32, id: v }), ..Default::default() }));
    }

    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds * TICKS_PER_S as f64).round() as usize {
            self.tick();
        }
    }

    /// The vessel put `altitude` m above where it is over, turning with
    /// the body and rising at `rise` m/s, its rotation and spin kept; and
    /// a tick there.
    fn lift(&mut self, v: u32, altitude: f64, rise: f64) {
        let k = self.kinematics(v);
        let up = k.position.map(|x| x / norm(k.position));
        let p = up.map(|x| x * (KERBIN_RADIUS + altitude));
        let w = self.spin();
        let velocity = [-w * p[1] + rise * up[0], w * p[0] + rise * up[1], rise * up[2]];
        let vec = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
        self.command(cp::command::Op::DevSetMotion(cp::DevSetMotion { vessel: v, position: vec(p), velocity: vec(velocity), translation_only: true, ..Default::default() }));
        self.tick();
    }

    /// Kerbin's rotation rate, rad/s.
    fn spin(&self) -> f64 {
        nova_server::world::spin(self.core.bodies().bodies().iter().find(|b| b.id.0 == KERBIN).unwrap())
    }

    fn altitude(&self, v: u32) -> f64 {
        norm(self.kinematics(v).position) - KERBIN_RADIUS
    }

    fn frame(&self, v: u32) -> ReferenceFrame {
        self.vessel(v).attitude.frame
    }

    /// The changes of frame the UI and KSP were shown since `from` of
    /// each; the two agree.
    fn frames_shown(&mut self, from: (usize, usize)) -> Vec<ReferenceFrame> {
        self.tick();
        let frame = |f: i32| if f == tp::ReferenceFrame::Orbit as i32 { ReferenceFrame::Orbit } else { ReferenceFrame::Surface };
        let mut ui: Vec<_> = self.shown[from.0 - 1..].iter().map(|c| frame(c.frame)).collect();
        let mut ksp: Vec<_> = self.told[from.1 - 1..].iter().map(|c| frame(c.frame)).collect();
        ui.dedup();
        ksp.dedup();
        assert_eq!(ui, ksp, "KSP and the UI are told the same");
        ui.split_off(1)
    }

    fn told_so_far(&self) -> (usize, usize) {
        (self.shown.len(), self.told.len())
    }

    fn warp(&mut self, rate: f64) {
        self.command(cp::command::Op::SetWarp(cp::SetWarp { rate }));
    }

    fn sas(&mut self, v: u32) {
        let on = !self.vessel(v).attitude.sas;
        self.command(cp::command::Op::SetSas(cp::SetSas { vessel: v, on }));
    }

    /// A click on KSP's speed display.
    fn click(&mut self, v: u32, frame: cp::ReferenceFrame) {
        self.command(cp::command::Op::SetReferenceFrame(cp::SetReferenceFrame { vessel: v, frame: frame as i32 }));
    }

    fn tick(&mut self) {
        let before = self.core.tick();
        self.feed(Input::Tick);
        assert_eq!(self.core.tick(), before + 1, "the clock runs");
    }

    /// The stick this tick (pitch, yaw, roll), let go after it.
    fn steer(&mut self, turn: [f64; 3]) {
        let throttle = self.core.world().vessels[&self.core.world().active_vessel].throttle;
        let packet = common::controls(&self.core, [turn[0], turn[1], turn[2], 0.0, 0.0, 0.0], throttle);
        self.feed(packet);
        self.tick();
    }

    /// `v` on the pad with SAS off, at rest.
    fn standing(name: &str) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "attitude".into(), ..Default::default() }));
        rig.run(10.0);
        assert!(rig.core.physics().holds(v) && rig.vessel(v).landed());
        (rig, v)
    }

    /// A mast of eight wheel cores 2.5 m apart, with four more on arms 3 m
    /// out half way up, on the pad with SAS off, at rest: 17.5 m on a base
    /// 0.6 m across, so 3 degrees of lean topple it, and wheels enough to
    /// hold it there. (Without the arms it has next to no inertia to roll
    /// about its edge with, and SAS holds that badly, resting or not.)
    fn mast(name: &str) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
        rig.command(cp::command::Op::NewCraft(cp::NewCraft::default()));
        let based_on = rig.directive;
        let core = |parent: i32, x: f32, y: f32, z: f32| cp::EditorPart {
            part_name: "wheelCore".into(),
            parent,
            position: Some(nova_proto::save::Vec3 { x, y, z }),
            ..Default::default()
        };
        let mast = (0..8).map(|i| core(i - 1, 0.0, -2.5 * i as f32, 0.0));
        let arms = [(3.0, 0.0), (0.0, 3.0), (-3.0, 0.0), (0.0, -3.0)].map(|(x, z)| core(3, x, -7.5, z));
        let parts = mast.chain(arms).collect();
        rig.command(cp::command::Op::StructureChanged(cp::StructureChanged { name: "Mast".into(), based_on, parts, root_height: 17.8, ..Default::default() }));
        let v = rig.command(cp::command::Op::Launch(cp::Launch::default()));
        rig.run(10.0);
        assert!(rig.core.physics().holds(v) && rig.vessel(v).landed());
        (rig, v)
    }

    /// Put `v` where it stood at `(ut, then)`, turned with the body since,
    /// leaning by `degrees` and lifted by `up` m, still against the ground.
    fn lean(&mut self, v: u32, (ut, then): (f64, Kinematics), degrees: f64, up: f64) {
        let w = self.spin();
        let turned = w * (self.core.world().ut - ut);
        let about = [0.0, 0.0, (turned / 2.0).sin(), (turned / 2.0).cos()];
        let r = norm(then.position);
        let (s, c) = turned.sin_cos();
        let up = then.position.map(|x| x * (r + up) / r);
        let p = [c * up[0] - s * up[1], s * up[0] + c * up[1], up[2]];
        let half = degrees.to_radians() / 2.0;
        let q = mul(mul(about, then.rotation), [half.sin(), 0.0, 0.0, half.cos()]);
        let vec = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
        self.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
            vessel: v,
            position: vec(p),
            velocity: vec([-w * p[1], w * p[0], 0.0]),
            rotation: Some(cp::Quatd { x: q[0], y: q[1], z: q[2], w: q[3] }),
            angular_velocity: vec([0.0, 0.0, w]),
            translation_only: false,
        }));
    }

    /// Lean `v`, standing at rest, by `degrees` with its low edge just on
    /// the ground.
    fn lean_on_its_edge(&mut self, v: u32, degrees: f64) {
        let stood = (self.core.world().ut, self.kinematics(v));
        let (mut touches, mut clear) = (-0.1, 0.5);
        while clear - touches > 1e-4 {
            let up = (touches + clear) / 2.0;
            self.lean(v, stood, degrees, up);
            self.tick();
            if self.vessel(v).landed() {
                touches = up;
            } else {
                clear = up;
            }
        }
        self.lean(v, stood, degrees, clear);
    }

    fn vessel(&self, v: u32) -> &nova_server::world::Vessel {
        &self.core.world().vessels[&v]
    }

    fn kinematics(&self, v: u32) -> Kinematics {
        self.vessel(v).kinematics
    }

    /// The vessel's rotation in the axes that turn with its body.
    fn over_the_ground(&self, v: u32) -> [f64; 4] {
        let k = self.kinematics(v);
        let b = self.core.bodies().bodies().iter().find(|b| b.id.0 == k.body).unwrap();
        let half = -nova_server::world::meridian(b, self.core.ut()) / 2.0;
        mul([0.0, 0.0, half.sin(), half.cos()], k.rotation)
    }

    /// The torque its wheels were asked for in the last step, N m.
    fn wheel_torque(&self, v: u32) -> f64 {
        let sum = self.vessel(v).attitude.applied.parts.values().fold([0.0; 3], |s, p| [s[0] + p.wheel[0], s[1] + p.wheel[1], s[2] + p.wheel[2]]);
        norm(sum)
    }
}

fn mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// The turn between two rotations, rad.
fn between(a: [f64; 4], b: [f64; 4]) -> f64 {
    let d = mul(b, [-a[0], -a[1], -a[2], a[3]]);
    2.0 * norm([d[0], d[1], d[2]]).atan2(d[3].abs())
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// CTL-9: close to the ground SAS holds the attitude fixed in the axes
/// that turn with the body, so a craft standing on the pad with SAS on for
/// minutes stays as it is over the ground and asks next to nothing of its
/// wheels. The body turns 0.8 degrees in that time; held against the stars,
/// the wheels of this craft wind up to 3.3 kN m in the first minute and
/// topple it in the second. (What is left is SAS taking out the few
/// ten-thousandths of a degree the pad holds it off its attitude by.)
#[test]
fn ctl_9_a_standing_craft_asks_nothing_of_its_wheels() {
    let mut rig = Rig::new("standing");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "attitude".into(), ..Default::default() }));
    rig.run(10.0);
    assert!(rig.core.physics().holds(v) && rig.vessel(v).landed());
    assert_eq!(rig.frame(v), ReferenceFrame::Surface, "CTL-25: on the ground");
    let start = rig.over_the_ground(v);
    rig.sas(v);
    for minute in 1..=3 {
        let mut peak: f64 = 0.0;
        for _ in 0..60 * TICKS_PER_S {
            rig.tick();
            peak = peak.max(rig.wheel_torque(v));
        }
        let turned = between(start, rig.over_the_ground(v)).to_degrees();
        println!("minute {minute}: wheels asked for at most {peak:.3} N m, now {:.3}; {turned:.6} degrees from where it stood", rig.wheel_torque(v));
        let authority = rig.vessel(v).attitude.authority.torque_pos.iter().fold(f64::INFINITY, |a, t| a.min(*t));
        assert!(authority > 1000.0, "it has wheels to ask: {:?}", rig.vessel(v).attitude.authority);
        assert!(peak < 0.005 * authority, "minute {minute}: its wheels are asked for {peak} N m of {authority}");
        assert!(turned < 0.01, "it turned {turned} degrees over the ground");
    }
}

/// CTL-9, CTL-25: high up the frame is orbit, and SAS holds the attitude
/// against the stars; in surface, chosen there, the same vessel turns with
/// the body, on its attitude and not behind it, from the attitude it was
/// holding.
#[test]
fn ctl_9_hold_is_fixed_in_the_frame() {
    let (mut rig, v) = Rig::in_orbit("fixed", "attitude", 100_000.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Orbit, "CTL-25: placed high");
    assert_eq!(rig.shown.last().unwrap().frame, tp::ReferenceFrame::Orbit as i32);
    let start = rig.kinematics(v).rotation;
    rig.sas(v);
    rig.run(60.0);
    let turned = between(start, rig.kinematics(v).rotation).to_degrees();
    assert!(turned < 1e-4, "{turned} degrees against the stars in a minute");

    let over = rig.over_the_ground(v);
    rig.choose(v, tp::ReferenceFrame::Surface);
    let mut worst: f64 = 0.0;
    for _ in 0..60 * TICKS_PER_S {
        rig.tick();
        worst = worst.max(between(over, rig.over_the_ground(v)).to_degrees());
    }
    let stars = between(start, rig.kinematics(v).rotation).to_degrees();
    let end = between(over, rig.over_the_ground(v)).to_degrees();
    println!("in surface for a minute: {stars:.4} degrees against the stars; over the ground {worst:.6} at worst, {end:.7} at the end");
    let expected = (rig.spin() * 60.0).to_degrees();
    assert!((stars - expected).abs() < 0.01 * expected, "it turned {stars} degrees; the body {expected}");
    assert!(worst < 0.01 && end < 1e-4, "it trails the ground by {end} degrees, {worst} at worst");
}

/// CTL-25, CTL-9: thrown up from between the two limits and falling back,
/// a vessel goes to orbit once, past 6 % of the radius, and to surface
/// once, past 5.5 %, and the UI and KSP are told so. SAS goes on from the
/// attitude it holds: the torque asked changes at a switch by no more than
/// it takes the rate loop to give or take the body's rotation.
#[test]
fn ctl_25_the_frame_switches_once_each_way_with_no_jump() {
    let (mut rig, v) = Rig::in_orbit("crossing", "attitude", 100_000.0);
    rig.lift(v, 30_000.0, 0.0);
    rig.lift(v, 35_000.0, 200.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Surface, "between the limits it keeps what it had");
    rig.sas(v);
    rig.run(1.0);
    let from = rig.told_so_far();
    let mass = rig.core.physics().attitude_mass(rig.core.world(), v, rig.core.ut()).expect("held");
    let most = mass.inertia.iter().map(|r| norm(*r)).fold(0.0, f64::max);
    // The rate loop's gain, 1/(ten steps).
    let share = most * rig.spin() * 5.0;
    let (mut switches, mut before, mut torque, mut top) = (Vec::new(), rig.frame(v), rig.wheel_torque(v), 0.0f64);
    let mut held = rig.kinematics(v).rotation;
    while rig.altitude(v) > 32_500.0 {
        rig.tick();
        top = top.max(rig.altitude(v));
        let (now, asked, rotation) = (rig.frame(v), rig.wheel_torque(v), rig.kinematics(v).rotation);
        if now != before {
            println!("{now:?} at {:.0} m: the wheels asked for {torque:.3} then {asked:.3} N m (bound {share:.1})", rig.altitude(v));
            switches.push((now, rig.altitude(v)));
        }
        assert!((asked - torque).abs() < 1.5 * share, "at {:.0} m the torque jumps from {torque} to {asked} N m", rig.altitude(v));
        assert!(between(held, rotation).to_degrees() < 0.001, "at {:.0} m it turns in a tick", rig.altitude(v));
        (before, torque, held) = (now, asked, rotation);
    }
    assert!(top > 36_500.0, "it passed the upper limit: {top}");
    let [(ReferenceFrame::Orbit, up), (ReferenceFrame::Surface, down)] = switches[..] else { panic!("one switch each way: {switches:?}") };
    // Within a tick's climb or fall.
    assert!((up - 36_000.0).abs() < 10.0 && (down - 33_000.0).abs() < 10.0, "{switches:?}");
    assert_eq!(rig.frames_shown(from), [ReferenceFrame::Orbit, ReferenceFrame::Surface]);
}

/// CTL-25: the player's choice, from the UI or KSP's speed display, stands
/// at any height until the vessel passes to the other side, and from then
/// on the frame is the side's again.
#[test]
fn ctl_25_a_choice_stands_until_the_next_crossing() {
    let (mut rig, v) = Rig::in_orbit("choice", "attitude", 100_000.0);
    // High, the UI chooses surface; it stands down to the lower limit.
    rig.choose(v, tp::ReferenceFrame::Surface);
    for altitude in [80_000.0, 37_000.0, 35_000.0, 33_500.0, 40_000.0] {
        rig.lift(v, altitude, 0.0);
        rig.run(0.2);
        assert_eq!(rig.frame(v), ReferenceFrame::Surface, "{altitude} m");
    }
    // Back up from below, the side's frame again.
    rig.lift(v, 30_000.0, 0.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Surface);
    rig.lift(v, 40_000.0, 0.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Orbit);
    rig.lift(v, 30_000.0, 0.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Surface);
    // Low, KSP's display is clicked: orbit, up to the upper limit.
    let from = rig.told_so_far();
    rig.click(0, cp::ReferenceFrame::Orbit);
    for altitude in [20_000.0, 32_000.0, 35_900.0, 30_000.0] {
        rig.lift(v, altitude, 0.0);
        rig.run(0.2);
        assert_eq!(rig.frame(v), ReferenceFrame::Orbit, "{altitude} m");
    }
    rig.lift(v, 40_000.0, 0.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Orbit);
    rig.lift(v, 30_000.0, 0.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Surface);
    assert_eq!(rig.frames_shown(from), [ReferenceFrame::Orbit, ReferenceFrame::Surface]);
    // A click asks for a state: come twice, it is that state still.
    for (asked, expected) in [(cp::ReferenceFrame::Orbit, ReferenceFrame::Orbit), (cp::ReferenceFrame::Surface, ReferenceFrame::Surface)] {
        for _ in 0..2 {
            rig.click(v, asked);
            assert_eq!(rig.frame(v), expected);
        }
    }
    // No such vessel, no such frame.
    let set = |vessel, frame| tp::command::Op::SetReferenceFrame(tp::SetReferenceFrame { vessel, frame });
    assert_eq!(rig.ui(set(999, 1)).status, tp::CommandStatus::UnknownTarget as i32);
    assert_eq!(rig.ui(set(v, 7)).status, tp::CommandStatus::InvalidArgument as i32);
    let click = |vessel, frame| cp::command::Op::SetReferenceFrame(cp::SetReferenceFrame { vessel, frame });
    assert_eq!(rig.try_command(click(999, 1)).status, cp::Status::UnknownTarget as i32);
    assert_eq!(rig.try_command(click(v, 7)).status, cp::Status::InvalidArgument as i32);
}

/// CTL-25, CTL-9: a save has the frame, the side the vessel is on and the
/// attitude held in the frame; loaded, SAS goes on as it was, and a choice
/// goes on standing until the next crossing.
#[test]
fn ctl_25_saved_with_the_vessel() {
    let (mut rig, v) = Rig::in_orbit("saved", "attitude", 100_000.0);
    rig.sas(v);
    for chosen in [tp::ReferenceFrame::Surface, tp::ReferenceFrame::Orbit] {
        rig.choose(v, chosen);
        rig.run(5.0);
        let saved = rig.vessel(v).attitude.saved();
        assert!(saved.hold.is_some());
        rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        let over = rig.over_the_ground(v);
        let stars = rig.kinematics(v).rotation;
        // Another state, then back.
        rig.sas(v);
        rig.click(v, if chosen == tp::ReferenceFrame::Surface { cp::ReferenceFrame::Orbit } else { cp::ReferenceFrame::Surface });
        rig.run(1.0);
        rig.command(cp::command::Op::Quickload(cp::Quickload {}));
        assert_eq!(rig.vessel(v).attitude.saved(), saved);
        rig.run(20.0);
        let turned = match chosen {
            tp::ReferenceFrame::Surface => between(over, rig.over_the_ground(v)),
            tp::ReferenceFrame::Orbit => between(stars, rig.kinematics(v).rotation),
        };
        assert!(turned.to_degrees() < 0.001, "{chosen:?}: {} degrees", turned.to_degrees());
    }
    rig.choose(v, tp::ReferenceFrame::Surface);
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    rig.run(0.2);
    assert_eq!(rig.frame(v), ReferenceFrame::Surface, "the choice, still, high up");
}

/// CTL-9, CTL-25: through rails warp a vessel on the ground turns with it
/// and one in orbit does not, whatever its frame; either way SAS has the
/// attitude the vessel has when it comes off, and asks for no swing.
#[test]
fn ctl_9_hold_goes_through_rails_warp() {
    // In orbit, in surface: half an hour turns the body thirty degrees.
    let (mut rig, v) = Rig::in_orbit("rails-orbit", "attitude", 100_000.0);
    rig.sas(v);
    rig.choose(v, tp::ReferenceFrame::Surface);
    rig.run(5.0);
    let stars = rig.kinematics(v).rotation;
    rig.warp(1000.0);
    rig.run(1.8);
    assert!(rig.vessel(v).on_rails());
    rig.warp(1.0);
    rig.tick();
    assert!(rig.core.physics().holds(v));
    assert_eq!(rig.frame(v), ReferenceFrame::Surface, "the choice, still");
    let over = rig.over_the_ground(v);
    assert!(between(stars, rig.kinematics(v).rotation).to_degrees() < 0.01, "on rails it does not turn");
    let mut worst: f64 = 0.0;
    for _ in 0..10 * TICKS_PER_S {
        rig.tick();
        worst = worst.max(between(over, rig.over_the_ground(v)).to_degrees());
    }
    println!("off the rails in orbit: {worst:.5} degrees over the ground");
    assert!(worst < 0.02, "it swings {worst} degrees");

    // On the pad.
    let mut rig = Rig::new("rails-pad");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "attitude".into(), ..Default::default() }));
    rig.run(10.0);
    rig.sas(v);
    rig.run(5.0);
    let over = rig.over_the_ground(v);
    rig.warp(1000.0);
    rig.run(1.8);
    assert!(rig.vessel(v).on_rails());
    rig.warp(1.0);
    let mut peak: f64 = 0.0;
    for _ in 0..10 * TICKS_PER_S {
        rig.tick();
        peak = peak.max(rig.wheel_torque(v));
    }
    let turned = between(over, rig.over_the_ground(v)).to_degrees();
    println!("off the rails on the pad: {turned:.5} degrees over the ground, wheels {peak:.2} N m at most");
    assert!(turned < 0.02 && peak < 100.0, "{turned} degrees, {peak} N m");
}

/// CTL-25: a vessel that separates has the frame it had as part of the
/// other, a choice included.
#[test]
fn ctl_25_a_piece_keeps_the_frame() {
    let (mut rig, v) = Rig::in_orbit("piece", "drop-tanks", 100_000.0);
    rig.choose(v, tp::ReferenceFrame::Surface);
    rig.tick();
    let before: Vec<u32> = rig.core.world().vessels.keys().copied().collect();
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.run(0.2);
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.run(0.2);
    let pieces: Vec<u32> = rig.core.world().vessels.keys().copied().filter(|id| !before.contains(id)).collect();
    assert!(!pieces.is_empty());
    for id in pieces {
        assert_eq!(rig.frame(id), ReferenceFrame::Surface, "piece {id}");
    }
}

/// Whether SAS is holding `v`, letting it go or has it at rest.
fn rest(rig: &Rig, v: u32) -> &'static str {
    rig.vessel(v).attitude.rest.name()
}

/// CTL-9: a craft that comes to rest 0.085 degrees off the attitude SAS
/// was switched on at (as a landed pod does) is held as it rests, and asks
/// next to nothing of its wheels for twenty minutes, no more at the end
/// than at the start. Before, it wound up to all they have. (Five minutes
/// in a debug build, where a minute's flight takes as long as twenty do in
/// a release one.)
#[test]
fn ctl_9_a_craft_that_settles_off_its_hold_asks_nothing() {
    let (mut rig, v) = Rig::standing("offset");
    let stood = (rig.core.world().ut, rig.kinematics(v));
    rig.lean(v, stood, 0.085, 0.002);
    rig.sas(v);
    rig.run(10.0);
    assert_eq!(rest(&rig, v), "resting");
    let start = rig.over_the_ground(v);
    let mut peaks = Vec::new();
    let minutes = if cfg!(debug_assertions) { 5 } else { 20 };
    for _ in 0..minutes {
        let mut peak: f64 = 0.0;
        for _ in 0..60 * TICKS_PER_S {
            rig.tick();
            peak = peak.max(rig.wheel_torque(v));
            assert_eq!(rest(&rig, v), "resting", "it does not go back and forth");
        }
        peaks.push(peak);
    }
    let turned = between(start, rig.over_the_ground(v)).to_degrees();
    println!("wheels' most each minute, N m: {peaks:.2?}; turned {turned:.5} degrees");
    let authority = rig.vessel(v).attitude.authority.torque_pos[0];
    assert!(peaks.iter().all(|p| *p < 2e-3 * authority), "{peaks:?} N m of {authority}");
    assert!(peaks[minutes / 2..].iter().all(|p| *p <= peaks[0]), "it grows: {peaks:?}");
    assert!(turned < 0.01, "{turned} degrees");
}

/// CTL-9: a craft that stands only because SAS holds it is not let fall,
/// leaning either way of its balance: SAS finds out by letting go, takes it
/// back before it has gone a degree. Without SAS it falls.
#[test]
fn ctl_9_a_craft_only_sas_holds_up_is_held() {
    for degrees in [1.0, 3.0] {
        let (mut rig, v) = Rig::mast(&format!("mast-{degrees}"));
        let up = rig.over_the_ground(v);
        rig.lean_on_its_edge(v, degrees);
        rig.sas(v);
        // SAS takes it: it swings until the integral has found the torque.
        // Once it is still, SAS tries it.
        let (mut trials, mut off, mut was) = (Vec::new(), 0.0f64, "holding");
        // (Less of it in a debug build, with two trials.)
        let watched = if cfg!(debug_assertions) { 100 } else { 240 };
        for i in 0..watched * TICKS_PER_S {
            rig.tick();
            let now = rest(&rig, v);
            assert_ne!(now, "resting", "it does not stand by itself");
            if was == "holding" && now == "letting_go" {
                trials.push(i as f64 / TICKS_PER_S as f64);
            }
            was = now;
            if !trials.is_empty() {
                off = off.max((between(up, rig.over_the_ground(v)).to_degrees() - degrees).abs());
            }
        }
        println!("mast at {degrees} degrees: let go at {trials:.0?} s; at most {off:.3} degrees off its hold");
        assert!(off < 1.0, "it went {off} degrees off");
        assert!((2..=8).contains(&trials.len()), "{trials:?}");
        rig.run(40.0);
        let lean = between(up, rig.over_the_ground(v)).to_degrees();
        assert!((lean - degrees).abs() < 0.2, "after a trial it is held where it was: {lean}");
    }
    let (mut rig, v) = Rig::mast("mast-falls");
    let up = rig.over_the_ground(v);
    rig.lean_on_its_edge(v, 3.0);
    rig.run(5.0);
    let fell = !rig.core.world().vessels.contains_key(&v) || between(up, rig.over_the_ground(v)).to_degrees() > 20.0;
    assert!(fell, "without SAS it falls");
}

/// CTL-9, CTL-10: a craft rocking on its base has all of SAS's help: it is
/// let go only once it has been still for two seconds.
#[test]
fn ctl_9_a_rocking_craft_is_held_in_full() {
    let (mut rig, v) = Rig::standing("rocking");
    let up = rig.over_the_ground(v);
    rig.lean_on_its_edge(v, 3.0);
    rig.sas(v);
    let (mut path, mut swing) = (vec![rig.over_the_ground(v)], 0.0f64);
    while rest(&rig, v) == "holding" {
        rig.tick();
        path.push(rig.over_the_ground(v));
        assert!(path.len() < 60 * TICKS_PER_S, "it comes to rest");
    }
    let last = &path[path.len() - 2 * TICKS_PER_S..];
    for q in &path {
        swing = swing.max(between(up, *q).to_degrees());
    }
    let still = last.iter().map(|q| between(last[0], *q).to_degrees()).fold(0.0, f64::max);
    println!("rocked by {swing:.2} degrees, let go after {:.2} s, within {still:.4} degrees for two", path.len() as f64 / TICKS_PER_S as f64);
    assert!(swing > 2.0 && still <= 0.1);
    rig.run(10.0);
    assert_eq!(rest(&rig, v), "resting");
    assert!(between(up, rig.over_the_ground(v)).to_degrees() < 1.0, "it stands");
}

/// CTL-9: from rest, the stick acts as ever, with all the wheels have, and
/// let go SAS holds the attitude the craft has then.
#[test]
fn ctl_9_the_stick_turns_a_craft_at_rest() {
    let (mut rig, v) = Rig::standing("stick");
    rig.sas(v);
    rig.run(10.0);
    assert_eq!(rest(&rig, v), "resting");
    let authority = rig.vessel(v).attitude.authority.torque_pos[0];
    for _ in 0..10 {
        rig.steer([1.0, 0.0, 0.0]);
        assert!((rig.wheel_torque(v) - authority).abs() < 0.01 * authority, "{} N m of {authority}", rig.wheel_torque(v));
        assert_eq!((rig.vessel(v).attitude.hold, rest(&rig, v)), (None, "holding"));
    }
    let then = rig.over_the_ground(v);
    rig.steer([0.0; 3]);
    let hold = rig.vessel(v).attitude.hold.expect("a hold");
    assert!(between(then, hold).to_degrees() < 1e-6, "held where it was let go");
    rig.run(20.0);
    assert_eq!(rest(&rig, v), "resting", "and it comes to rest again");
}

/// CTL-9: a craft at rest that leaves the ground is held at the attitude
/// it rested at, with no jump in what SAS asks; and in the orbit frame,
/// chosen on the ground, it stands as in surface and is held against the
/// stars from the moment it leaves.
#[test]
fn ctl_9_leaving_the_ground_from_rest_has_no_jump() {
    for frame in [tp::ReferenceFrame::Surface, tp::ReferenceFrame::Orbit] {
        let (mut rig, v) = Rig::standing(&format!("leaving-{frame:?}"));
        rig.choose(v, frame);
        rig.sas(v);
        rig.run(120.0);
        assert_eq!(rest(&rig, v), "resting");
        let stood = rig.wheel_torque(v);
        let from = |rig: &Rig| if frame == tp::ReferenceFrame::Surface { rig.over_the_ground(v) } else { rig.kinematics(v).rotation };
        rig.lift(v, 2000.0, 100.0);
        let (start, mut last, mut most, mut step) = (from(&rig), rig.wheel_torque(v), 0.0f64, (rig.wheel_torque(v) - stood).abs());
        for _ in 0..5 * TICKS_PER_S {
            rig.tick();
            let now = rig.wheel_torque(v);
            step = step.max((now - last).abs());
            (last, most) = (now, most.max(between(start, from(&rig)).to_degrees()));
        }
        assert!(!rig.vessel(v).landed());
        println!("{frame:?}: {stood:.3} N m at rest; after leaving, {step:.3} N m at most from one tick to the next, {most:.5} degrees off");
        assert!(stood < 5.0 && step < 25.0 && most < 0.05);
    }
}

/// CTL-25: a vessel that comes into being between the two limits starts in
/// surface; above them, in orbit.
#[test]
fn ctl_25_between_the_limits_a_new_vessel_is_in_surface() {
    let (rig, v) = Rig::in_orbit("between", "attitude", 34_500.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Surface);
    let (rig, v) = Rig::in_orbit("above", "attitude", 36_500.0);
    assert_eq!(rig.frame(v), ReferenceFrame::Orbit);
}
