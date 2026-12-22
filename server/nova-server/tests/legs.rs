//! Landing legs (specs/design/landing-legs.md) in the core: `pod-lander`
//! (a Mk1 pod, an FL-T400 and a Swivel on four LT-2 struts) on its pad, in
//! flight and coming down, by the commands a player's game sends.

mod common;

use common::session::Session;
use nova_physics::{Q, V3};
use nova_proto::{control as cp, save as ps, topics as tp};
use nova_server::catalog::Catalog;
use nova_server::crafts::POD_LANDER;
use nova_server::world::{Kinematics, LegState, Situation, Vessel};
use prost::Message;
use tp::command::Op;

const KERBIN: u32 = 1;

fn catalog() -> Catalog {
    Catalog::from_dirs(None, &[common::shipped_definitions(), common::extracted_definitions()])
}

fn geometry(s: &mut Session) {
    s.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::attitude_stock_report()));
}

/// `pod-lander` on the pad, on its bell, its legs folded.
fn on_the_pad(name: &str) -> (Session, u32) {
    let mut s = Session::new(name, catalog());
    geometry(&mut s);
    let v = launch(&mut s);
    (s, v)
}

/// The same with the development commands on: vessels put in orbit.
fn with_dev(name: &str) -> (Session, u32) {
    let mut s = Session::new_journaled(name, catalog(), 1);
    s.command(cp::command::Op::NewGame(cp::NewGame::default()));
    geometry(&mut s);
    let v = launch(&mut s);
    (s, v)
}

fn launch(s: &mut Session) -> u32 {
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: POD_LANDER.into(), ..Default::default() })).vessel;
    run(s, 3.0);
    v
}

fn run(s: &mut Session, seconds: f64) {
    let ut = s.core.ut() + seconds;
    s.tick_to(ut);
}

fn set_legs(s: &mut Session, vessel: u32, extended: bool) {
    s.command(cp::command::Op::SetLegs(cp::SetLegs { vessel, extended }));
}

fn vessel(s: &Session, v: u32) -> &Vessel {
    s.core.world().vessels.get(&v).expect("the vessel")
}

fn legs(s: &Session, v: u32) -> Vec<LegState> {
    vessel(s, v).parts.iter().filter_map(|p| p.leg).collect()
}

fn mass(s: &Session, v: u32) -> f64 {
    let kerbal = s.core.catalog().kerbal_mass_kg();
    vessel(s, v).parts.iter().map(|p| p.mass(s.core.ut(), kerbal).value).sum()
}

fn position(s: &Session, v: u32) -> V3 {
    V3::from_array(vessel(s, v).kinematics.position)
}

/// Up at the vessel, and the ground's velocity there.
fn local(s: &Session, v: u32) -> (V3, V3) {
    let body = s.core.bodies().bodies().iter().find(|b| b.id.0 == KERBIN).unwrap();
    let p = position(s, v);
    let spin = V3::Z * nova_server::world::spin(body);
    (p.normalize(), spin.cross(p))
}

/// The root's rotation is of KSP's axes swapped: its stack is +Z.
fn lean(s: &Session, v: u32) -> f64 {
    let q = Q::from_array(vessel(s, v).kinematics.rotation);
    (q * V3::Z).dot(local(s, v).0).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Its speed over the ground, up and along it.
fn speed(s: &Session, v: u32) -> (f64, f64) {
    let (up, ground) = local(s, v);
    let w = V3::from_array(vessel(s, v).kinematics.velocity) - ground;
    (w.dot(up), (w - up * w.dot(up)).length())
}

/// Lift it `height` m from where it is, moving over the ground.
fn put(s: &mut Session, v: u32, height: f64, down: f64, sideways: f64, tilt_deg: f64) {
    let (up, _) = local(s, v);
    let east = V3::Z.cross(up).normalize();
    let k = vessel(s, v).kinematics.clone();
    let p = position(s, v) + up * height;
    let body = s.core.bodies().bodies().iter().find(|b| b.id.0 == KERBIN).unwrap();
    let spin = V3::Z * nova_server::world::spin(body);
    let turn = Q::from_axis_angle(up.cross(east).normalize(), tilt_deg.to_radians()) * Q::from_array(k.rotation);
    s.core.set_motion_for_test(
        v,
        Kinematics {
            position: p.to_array(),
            velocity: (spin.cross(p) - up * down + east * sideways).to_array(),
            rotation: turn.to_array(),
            angular_velocity: spin.to_array(),
            ..k
        },
    );
}

/// In flight with its legs out: raised, extended with nothing under it.
fn airborne(name: &str) -> (Session, u32) {
    let (mut s, v) = on_the_pad(name);
    put(&mut s, v, 400.0, 0.0, 0.0, 0.0);
    set_legs(&mut s, v, true);
    // Its pod's battery gives the four motors about half their power.
    run(&mut s, 6.0);
    assert!(legs(&s, v).iter().all(|l| l.out && !l.wants() && l.up_m.abs() < 1e-6), "{:?}", legs(&s, v));
    (s, v)
}

/// Come down from just above the pad with the legs out; the most its
/// struts were pressed in, m.
fn land(s: &mut Session, v: u32, down: f64, sideways: f64, tilt_deg: f64) -> f64 {
    // It was launched standing: back over the pad, 0.6 m up.
    let height = 0.6 + s.core.catalog().craft(POD_LANDER).unwrap().root_height;
    let radius = 600_000.0 + s.core.catalog().site("LaunchPad").unwrap().altitude;
    let over = radius + height - position(s, v).length();
    put(s, v, over, down, sideways, tilt_deg);
    let mut most = 0.0f64;
    let parts = vessel(s, v).parts.len();
    for _ in 0..1000 {
        run(s, 0.02);
        if vessel(s, v).parts.len() < parts {
            break;
        }
        most = legs(s, v).iter().map(|l| l.up_m).fold(most, f64::max);
    }
    most
}

/// It stands on its legs alone: still, square, each bearing its share.
fn stands(s: &mut Session, v: u32) {
    let at = position(s, v);
    let (_, ground) = local(s, v);
    let g = 9.81 * mass(s, v);
    let ls = legs(s, v);
    println!("lean {:.3}, loads {:?} of {g:.0} N, pressed {:?}, speed {:?}", lean(s, v), ls.iter().map(|l| l.load_n.round()).collect::<Vec<_>>(), ls.iter().map(|l| l.up_m).collect::<Vec<_>>(), speed(s, v));
    assert!(ls.iter().all(|l| l.down && l.out), "{ls:?}");
    // Along each leg, what its foot's friction does not hold (LEG-9). The
    // legs splay, so how the feet were drifting when they caught decides
    // how much of the weight that is: alike, not equal.
    let each = ls.iter().map(|l| l.load_n).sum::<f64>() / ls.len() as f64;
    assert!(ls.iter().all(|l| (l.load_n - each).abs() < 0.5 * each) && each < g / 3.0, "shares of {each}: {ls:?}");
    assert!(lean(s, v) < 1.0, "leans {}", lean(s, v));
    run(s, 10.0);
    let (up, _) = local(s, v);
    let crept = position(s, v).length() - at.length();
    assert!(crept.abs() < 1e-3, "height {crept}");
    let (rise, slide) = speed(s, v);
    assert!(rise.abs() < 1e-3 && slide < 1e-3, "moving {rise} {slide} ({ground:?} {up:?})");
}

/// What KSP was told of each leg's way from output `since` on: it stands at
/// `end` once, in the last word on it, and until then is under way.
fn arrives_once(s: &Session, v: u32, since: usize, end: f64) {
    for leg in vessel(s, v).parts.iter().filter(|p| p.leg.is_some()) {
        let told: Vec<(f64, f64)> = s.outs[since..]
            .iter()
            .flat_map(|o| &o.control)
            .filter_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::PartUpdates(u)) => Some(u),
                _ => None,
            })
            .flat_map(|u| &u.vessels)
            .flat_map(|x| &x.parts)
            .filter(|p| p.part == leg.id)
            .filter_map(|p| p.deploy.as_ref().map(|d| (d.value, d.rate)))
            .collect();
        let (last, before) = told.split_last().expect("KSP is told of the leg");
        assert_eq!(*last, (end, 0.0), "leg {}: {told:?}", leg.id);
        assert!(before.iter().all(|(at, rate)| *rate != 0.0 || *at != end), "leg {}: {told:?}", leg.id);
    }
}

/// LEG-3, LEG-4, LEG-11: extended under a standing craft, the legs lift it
/// off its bell, and let it down again.
#[test]
fn legs_lift_a_standing_craft_and_let_it_down() {
    let (mut s, v) = on_the_pad("legs-lift");
    assert!(legs(&s, v).iter().all(|l| !l.out && !l.wants()));
    let low = position(&s, v).length();
    let since = s.outs.len();
    set_legs(&mut s, v, true);
    let mut fastest = 0.0f64;
    for _ in 0..750 {
        run(&mut s, 0.02);
        fastest = fastest.max(speed(&s, v).0.abs());
    }
    let raised = position(&s, v).length() - low;
    println!("raised {raised:.3} m at {fastest:.2} m/s at most");
    assert!(raised > 0.1 && fastest < 0.25, "raised {raised} at {fastest}");
    arrives_once(&s, v, since, 1.0);
    stands(&mut s, v);
    let since = s.outs.len();
    set_legs(&mut s, v, false);
    run(&mut s, 15.0);
    arrives_once(&s, v, since, 0.0);
    assert!(legs(&s, v).iter().all(|l| !l.out && !l.wants() && l.load_n == 0.0), "{:?}", legs(&s, v));
    assert!((position(&s, v).length() - low).abs() < 5e-3 && lean(&s, v) < 0.5);
}

/// LEG-7, LEG-11, LEG-12: landed on its legs, upright and drifting, with
/// SAS off and on.
#[test]
fn it_lands_on_its_legs_where_the_bell_tips() {
    for (sas, down, sideways, tilt) in [(false, 2.0, 0.0, 0.0), (false, 4.0, 0.5, 3.0), (false, 5.9, 1.45, 0.0), (true, 5.9, 1.45, 0.0), (true, 3.0, 1.0, 5.0)] {
        let (mut s, v) = airborne(&format!("legs-land-{sas}-{down}-{tilt}"));
        s.command(cp::command::Op::SetSas(cp::SetSas { vessel: v, on: sas }));
        let parts = vessel(&s, v).parts.len();
        let most = land(&mut s, v, down, sideways, tilt);
        println!("sas {sas}, {down} m/s down, {sideways} sideways, {tilt} degrees: {most:.3} m of travel");
        assert_eq!(vessel(&s, v).parts.len(), parts);
        stands(&mut s, v);
    }
}

/// LEG-14: the legs bear a landing far past what the bell does, and where
/// they are at an end it is what touches the ground that goes (here the
/// bell, 0.2 m above their soles), not what is above it.
#[test]
fn a_hard_landing_spares_what_is_above() {
    let mut broke = None;
    for down in (8..=32).step_by(4) {
        let (mut s, v) = airborne(&format!("legs-hard-{down}"));
        let most = land(&mut s, v, f64::from(down), 0.0, 0.0);
        let left: Vec<String> = s.core.world().vessels.values().flat_map(|v| &v.parts).map(|p| p.name.clone()).collect();
        println!("{down} m/s: {most:.3} m of travel, {} parts left: {left:?}", left.len());
        if left.len() < 7 {
            assert!(left.iter().any(|p| p == "mk1pod.v2") && left.iter().any(|p| p == "fuelTank"), "{left:?}");
            broke = Some(down);
            break;
        }
    }
    assert!(broke.is_some_and(|d| d > 8), "a leg stands 8 m/s and is not beyond breaking: {broke:?}");
}

/// The game saved, its batteries at `joules`, and loaded.
fn load_with_charge(s: &mut Session, joules: f64) {
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    run(s, 0.1);
    let path = s.dir.join("saves/quicksave.nvs");
    let mut save = ps::SaveFile::decode(&std::fs::read(&path).unwrap()[..]).unwrap();
    for p in save.vessels.iter_mut().filter_map(|v| v.state.as_mut()).flat_map(|s| &mut s.parts) {
        if let Some(b) = p.battery.as_mut() {
            b.value = joules;
            if let Some(seg) = b.segment.as_mut() {
                (seg.value, seg.rate) = (joules, 0.0);
            }
        }
    }
    std::fs::write(&path, save.encode_to_vec()).unwrap();
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
}

/// LEG-2: a leg stops with the power, draws while it has way to go and at
/// no other time, and says it is stalled.
#[test]
fn a_leg_stops_where_the_power_ends() {
    let (mut s, v) = on_the_pad("legs-power");
    put(&mut s, v, 2000.0, 0.0, 0.0, 0.0);
    set_legs(&mut s, v, true);
    run(&mut s, 0.5);
    let drawn: Vec<f64> = vessel(&s, v).parts.iter().filter(|p| p.leg.is_some()).map(|p| p.devices.leg).collect();
    assert!(drawn.iter().all(|a| *a > 0.5 && *a == drawn[0]), "{drawn:?}");
    load_with_charge(&mut s, 400.0);
    run(&mut s, 3.0);
    let stuck = legs(&s, v);
    assert!(stuck.iter().all(|l| l.wants() && l.power == 0.0 && l.deploy.position.value > 0.2 && l.deploy.position.value < 0.9), "{stuck:?}");
    let told = nova_server::topics::vessel_legs(vessel(&s, v), s.core.ut());
    assert!(told.legs.iter().all(|l| l.state() == tp::LegState::Stalled), "{told:?}");
    run(&mut s, 1.0);
    assert!(legs(&s, v).iter().zip(&stuck).all(|(a, b)| a.deploy.position.value == b.deploy.position.value));
    load_with_charge(&mut s, 100_000.0);
    run(&mut s, 6.0);
    assert!(legs(&s, v).iter().all(|l| l.out && !l.wants()), "{:?}", legs(&s, v));
    assert!(vessel(&s, v).parts.iter().all(|p| p.devices.leg == 0.0));
}

/// LEG-1, LEG-18: one turned back midway folds again; a save holds it on
/// its way, and a revert has the legs as they were launched.
#[test]
fn legs_turn_back_and_are_saved_on_their_way() {
    let (mut s, v) = on_the_pad("legs-saved");
    set_legs(&mut s, v, true);
    run(&mut s, 1.0);
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let (at, then) = (legs(&s, v), s.core.ut());
    run(&mut s, 14.0);
    let (stood, height) = (legs(&s, v), position(&s, v).length());
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    let place = |l: &LegState| (l.deploy.position.at(then, 1.0), l.extend, l.out, l.up_m, l.short_m);
    assert_eq!(legs(&s, v).iter().map(place).collect::<Vec<_>>(), at.iter().map(place).collect::<Vec<_>>());
    s.tick_to(then + 14.0);
    assert!((position(&s, v).length() - height).abs() < 1e-3, "{} and {height}", position(&s, v).length());
    assert!(legs(&s, v).iter().zip(&stood).all(|(a, b)| (a.load_n - b.load_n).abs() < 0.05 * b.load_n), "{:?} and {stood:?}", legs(&s, v));

    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    let before = position(&s, v).length();
    run(&mut s, 2.0);
    assert!((position(&s, v).length() - before).abs() < 2e-3, "loaded standing on its legs, it stays: {}", position(&s, v).length() - before);

    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    set_legs(&mut s, v, false);
    run(&mut s, 0.5);
    set_legs(&mut s, v, true);
    set_legs(&mut s, v, false);
    run(&mut s, 10.0);
    assert!(legs(&s, v).iter().all(|l| !l.out && !l.wants()));

    s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    run(&mut s, 1.0);
    let v = s.core.world().active_vessel;
    assert!(legs(&s, v).iter().all(|l| !l.extend && !l.out && !l.wants()));
}

/// LEG-5: standing, the legs hold through a warp on rails and the craft
/// stands on them after; off the ground they go on moving.
#[test]
fn legs_on_rails() {
    let (mut s, v) = with_dev("legs-rails");
    set_legs(&mut s, v, true);
    run(&mut s, 12.0);
    let height = position(&s, v).length();
    s.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 50.0 }));
    run(&mut s, 200.0);
    assert!(vessel(&s, v).on_rails(), "warping");
    s.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 1.0 }));
    run(&mut s, 5.0);
    assert!((position(&s, v).length() - height).abs() < 2e-3, "{}", position(&s, v).length() - height);
    stands(&mut s, v);

    let place = cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: 800_000.0, ..Default::default() });
    let v = s.command(cp::command::Op::DevPlace(cp::DevPlace { craft: POD_LANDER.into(), name: "Orbiter".into(), place: Some(place), activate: true })).vessel;
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    run(&mut s, 0.5);
    set_legs(&mut s, v, true);
    run(&mut s, 0.5);
    s.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 50.0 }));
    run(&mut s, 60.0);
    assert!(vessel(&s, v).on_rails() && legs(&s, v).iter().all(|l| !l.wants()), "{:?}", legs(&s, v));
    s.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 1.0 }));
    run(&mut s, 1.0);
    assert!(!vessel(&s, v).on_rails() && legs(&s, v).iter().all(|l| l.out && l.up_m.abs() < 1e-6), "{:?}", legs(&s, v));
}

/// LEG-6: in orbit, extending the legs turns nothing but by what their own
/// swing does, and nothing is left of it.
#[test]
fn extending_in_flight_leaves_the_attitude() {
    let (mut s, v) = with_dev("legs-attitude");
    s.command(cp::command::Op::SetSas(cp::SetSas { vessel: v, on: false }));
    let place = cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: 800_000.0, ..Default::default() });
    let v = s.command(cp::command::Op::DevPlace(cp::DevPlace { craft: POD_LANDER.into(), name: "Orbiter".into(), place: Some(place), activate: true })).vessel;
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    run(&mut s, 0.5);
    let k = vessel(&s, v).kinematics.clone();
    s.core.set_motion_for_test(v, Kinematics { angular_velocity: [0.0; 3], ..k });
    run(&mut s, 0.1);
    let was = Q::from_array(vessel(&s, v).kinematics.rotation);
    set_legs(&mut s, v, true);
    run(&mut s, 7.0);
    let k = &vessel(&s, v).kinematics;
    let turned = was.angle_between(Q::from_array(k.rotation)).to_degrees();
    println!("turned {turned} degrees, left turning at {:?} rad/s", k.angular_velocity);
    assert!(turned < 0.05 && V3::from_array(k.angular_velocity).length() < 1e-4);
}

fn two_tanks() -> Catalog {
    let mut c = catalog();
    let mut craft = nova_server::crafts::stack(&c, "two-tanks", "Two Tanks", &[("mk1pod.v2", None), ("fuelTank", None), ("fuelTank", None), ("liquidEngine2.v2", Some(0))]).unwrap();
    for tank in [1, 2] {
        for i in 0..3 {
            let turn = f64::from(i) * std::f64::consts::TAU / 3.0;
            let leg = nova_server::crafts::on_surface(&c, &craft, tank, "landingLeg1-2", turn, -0.6, None).unwrap();
            craft.parts.push(nova_server::catalog::CraftPart { legs_extended: tank == 2, ..leg });
        }
    }
    c.insert_craft_for_test(craft);
    c
}

/// VES-1, LEG-18: a leg destroyed leaves the others bearing; a craft that
/// splits takes each leg with its own piece, as it is. Out at launch, the
/// craft stands on them (EDIT-38).
#[test]
fn legs_go_with_their_pieces() {
    let mut s = Session::new("legs-split", two_tanks());
    geometry(&mut s);
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: "two-tanks".into(), ..Default::default() })).vessel;
    run(&mut s, 5.0);
    let parts: Vec<(u32, String, bool)> = vessel(&s, v).parts.iter().map(|p| (p.id, p.name.clone(), p.leg.is_some_and(|l| l.out))).collect();
    let out: Vec<u32> = parts.iter().filter(|p| p.2).map(|p| p.0).collect();
    assert_eq!(out.len(), 3, "{parts:?}");
    assert!(vessel(&s, v).parts.iter().filter(|p| out.contains(&p.id)).all(|p| p.leg.unwrap().down), "{:?}", legs(&s, v));
    assert!(lean(&s, v) < 0.5, "{}", lean(&s, v));
    // The upper legs start out as the craft splits between the tanks.
    set_legs(&mut s, v, true);
    run(&mut s, 0.5);
    let lower = parts.iter().filter(|p| p.1 == "fuelTank").nth(1).unwrap().0;
    let before: Vec<(u32, f64)> = vessel(&s, v).parts.iter().filter_map(|p| Some((p.id, p.leg?.deploy.position.at(s.core.ut(), 1.0)))).collect();
    s.core.break_joint_for_test(lower);
    run(&mut s, 0.02);
    let world = s.core.world();
    assert_eq!(world.vessels.len(), 2, "two pieces");
    for piece in world.vessels.values() {
        let own: Vec<_> = piece.parts.iter().filter(|p| p.leg.is_some()).collect();
        assert_eq!(own.len(), 3, "{}", piece.name);
        for p in own {
            let then = before.iter().find(|b| b.0 == p.id).unwrap().1;
            assert!((p.leg.unwrap().deploy.position.at(s.core.ut(), 1.0) - then).abs() < 0.05);
        }
    }
    let base = *world.vessels.iter().find(|(_, x)| x.part(lower).is_some()).unwrap().0;
    run(&mut s, 0.5);
    s.core.destroy_parts_for_test(base, &out[..1]);
    run(&mut s, 5.0);
    let left = vessel(&s, base);
    assert!(left.part(out[0]).is_none() && left.part(out[1]).is_some(), "the leg and no other");
}

/// LEG-1, LEG-17: a UI switches the legs it names, is refused what is no
/// leg, and is told what they do.
#[test]
fn a_ui_moves_the_legs_it_names() {
    let (mut s, v) = on_the_pad("legs-ui");
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 7, topic: Some(tp::TopicRef { kind: tp::TopicKind::VesselLegs as i32, id: v }) }));
    let ids: Vec<u32> = vessel(&s, v).parts.iter().filter(|p| p.leg.is_some()).map(|p| p.id).collect();
    let pod = vessel(&s, v).parts[0].id;
    let refused = s.ui_result(Op::SetLegs(tp::SetLegs { vessel: v, extended: true, parts: vec![ids[0], pod] }));
    assert_eq!(refused.status, tp::CommandStatus::UnknownTarget as i32);
    assert!(legs(&s, v).iter().all(|l| !l.extend), "nothing changed");
    put(&mut s, v, 400.0, 0.0, 0.0, 0.0);
    s.ui(Op::SetLegs(tp::SetLegs { vessel: v, extended: true, parts: vec![ids[0]] }));
    let from = s.outs.len();
    run(&mut s, 5.0);
    let frames: Vec<tp::VesselLegs> = s.outs[from..]
        .iter()
        .flat_map(|o| &o.topics)
        .flat_map(|(_, m)| &m.events)
        .filter_map(|e| match &e.kind {
            Some(tp::server_event::Kind::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::Legs(l)) => Some(l.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(frames.iter().any(|f| f.legs[0].state() == tp::LegState::Extending && f.legs[1].state() == tp::LegState::Folded));
    assert_eq!(frames.last().unwrap().legs[0].state(), tp::LegState::Out);
    assert!(frames.len() <= 101, "20 a second at most: {}", frames.len());
}

/// EDIT-38: a craft's legs are set out in the editor, a step of history,
/// kept in its document, and are out at launch.
#[test]
fn legs_out_at_launch_are_the_documents() {
    let mut s = Session::new("legs-editor", catalog());
    geometry(&mut s);
    let ids = common::session::build(&mut s, "Lander", &[("fuelTank", None), ("landingLeg1", Some(0))]);
    let refused = s.ui_result(Op::SetLegsAtLaunch(tp::SetLegsAtLaunch { parts: ids.clone(), extended: true }));
    assert_ne!(refused.status, common::session::OK, "a tank is no leg");
    let set = |s: &Session| s.doc().part(ids[1]).unwrap().config.legs_extended;
    assert!(!set(&s));
    s.ui(Op::SetLegsAtLaunch(tp::SetLegsAtLaunch { parts: vec![ids[1]], extended: true }));
    assert!(set(&s));
    s.command(cp::command::Op::Undo(cp::Undo {}));
    assert!(!set(&s));
    s.command(cp::command::Op::Redo(cp::Redo {}));
    assert!(set(&s));
    let v = s.command(cp::command::Op::Launch(cp::Launch::default())).vessel;
    assert!(legs(&s, v).iter().all(|l| l.out && l.extend && l.settled_out && !l.wants()));
}

/// AERO-15, LEG-6: the air sees a leg as it last came to rest.
#[test]
fn the_air_sees_the_settled_leg() {
    use nova_server::{aero, meshes::ShapeKey};
    let (mut s, v) = on_the_pad("legs-aero");
    put(&mut s, v, 400.0, 0.0, 0.0, 0.0);
    let key = |s: &Session| vessel(s, v).parts.iter().filter(|p| p.leg.is_some()).map(aero::shape_key).collect::<Vec<_>>();
    let was = mass(&s, v);
    set_legs(&mut s, v, true);
    run(&mut s, 1.0);
    assert!(key(&s).iter().all(|k| *k == ShapeKey::Folded), "still on its way");
    run(&mut s, 6.0);
    assert!(key(&s).iter().all(|k| *k == ShapeKey::Extended));
    assert!((mass(&s, v) - was).abs() < 0.5, "a leg weighs what it does");
}

/// KSP's scenery at the launch pad: a slab whose top is `offset` m above
/// the site's altitude.
fn scenery(s: &mut Session, offset: f64) {
    let site = s.core.catalog().site("LaunchPad").unwrap().clone();
    let radius = s.core.bodies().bodies().iter().find(|b| b.id.0 == KERBIN).unwrap().radius;
    let (lat, lon) = (site.latitude, site.longitude);
    let up = V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
    let east = V3::new(-lon.sin(), lon.cos(), 0.0);
    let north = up.cross(east);
    let mut vertices = Vec::new();
    for depth in [2.0, 0.0] {
        for (e, n) in [(-9.0, -9.0), (-9.0, 9.0), (9.0, -9.0), (9.0, 9.0)] {
            let p = up * (radius + site.altitude + offset - depth) + east * e + north * n;
            vertices.push(cp::Vec3d { x: p.x, y: p.y, z: p.z });
        }
    }
    let quads: [[u32; 4]; 6] = [[4, 6, 7, 5], [0, 1, 3, 2], [2, 3, 7, 6], [0, 4, 5, 1], [1, 5, 7, 3], [0, 2, 6, 4]];
    let triangles = quads.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect();
    let slab = nova_scripted_client::ground::named(cp::Scenery { site: site.name, vertices, triangles, ..Default::default() });
    s.command(cp::command::Op::OfferScenery(cp::OfferScenery { site: slab.site.clone(), name: slab.name.clone() }));
    s.command(cp::command::Op::Scenery(slab));
}

/// The scenery comes with its top at `offset`: by how much the craft is
/// moved at once, its legs being as they were, and the fastest it goes up or
/// down in the 2 s after, m/s.
fn scenery_under(s: &mut Session, v: u32, offset: f64) -> (f64, f64) {
    let (at, before, parts) = (position(s, v).length(), legs(s, v), vessel(s, v).parts.len());
    scenery(s, offset);
    let moved = position(s, v).length() - at;
    assert_eq!(legs(s, v), before, "{offset}: its legs are as they were");
    let mut fastest = 0.0f64;
    for _ in 0..100 {
        run(s, 0.02);
        fastest = fastest.max(speed(s, v).0.abs());
    }
    println!("scenery at {offset}: moved {moved:.4} m, then {fastest:.3} m/s at most");
    assert_eq!(vessel(s, v).parts.len(), parts, "{offset}: nothing breaks");
    (moved, fastest)
}

/// Architecture §5.10, LEG-11: scenery that comes under a craft standing on
/// its legs before its launch, higher or lower than what it stood on, has it
/// by its feet: moved by just that much at once, not by what its hull or its
/// folded legs would need, it stands on as it stood.
#[test]
fn scenery_comes_under_a_craft_on_its_legs() {
    let (mut s, v) = on_the_pad("legs-scenery");
    set_legs(&mut s, v, true);
    run(&mut s, 15.0);
    let mut top = 0.0;
    for offset in [-0.3, 0.0, 0.05, 1.0, 0.7] {
        let (moved, fastest) = scenery_under(&mut s, v, offset);
        assert!((moved - (offset - top)).abs() < 0.01, "from {top} to {offset}: moved {moved} m");
        assert!(fastest < 0.05, "it stands on: {fastest} m/s");
        assert_eq!(vessel(&s, v).kinematics.situation, Situation::Prelaunch);
        top = offset;
    }
    stands(&mut s, v);
}

/// The same while its legs are still lifting it: they go on.
#[test]
fn scenery_comes_while_the_legs_lift() {
    for offset in [-0.3, 0.3] {
        let (mut s, v) = on_the_pad(&format!("legs-scenery-lifting-{offset}"));
        set_legs(&mut s, v, true);
        run(&mut s, 0.02);
        while !legs(&s, v).iter().all(|l| l.out && l.down) {
            run(&mut s, 0.02);
        }
        run(&mut s, 0.5);
        assert!(legs(&s, v).iter().all(|l| l.wants()));
        let (moved, fastest) = scenery_under(&mut s, v, offset);
        assert!((moved - offset).abs() < 0.01, "to {offset}: moved {moved} m");
        assert!(fastest < 0.25, "no faster than its legs lift it: {fastest} m/s");
        run(&mut s, 12.0);
        stands(&mut s, v);
    }
}

/// Architecture §5.10: a craft that has landed on its legs is lifted by its
/// feet out of scenery that stands higher, and where it is lower keeps its
/// place, and comes down on its feet.
#[test]
fn scenery_comes_under_a_craft_landed_on_its_legs() {
    for offset in [-0.3, 0.3] {
        let (mut s, v) = airborne(&format!("legs-scenery-landed-{offset}"));
        land(&mut s, v, 2.0, 0.0, 0.0);
        assert_eq!(vessel(&s, v).kinematics.situation, Situation::Landed);
        let (moved, fastest) = scenery_under(&mut s, v, offset);
        assert!((moved - offset.max(0.0)).abs() < 0.01, "to {offset}: moved {moved} m");
        let fall = (2.0 * 9.81 * (-offset).max(0.0)).sqrt();
        assert!(fastest < fall + 0.05, "to {offset}: {fastest} m/s");
        run(&mut s, 10.0);
        stands(&mut s, v);
    }
}
