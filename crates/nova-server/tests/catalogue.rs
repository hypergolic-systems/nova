//! The catalogue a client uploads (proto/nova_control.proto, SetCatalogue):
//! part, resource, body, launch-site and craft definitions taken from KSP's
//! configs instead of the fixtures compiled into the server.
//!
//! This is the KSP-free half of what `crates/ksp-harness/src/nova.rs` checks
//! in the real game: the catalogue here has the shape and the numbers the
//! mod derives from stock (mod/Nova.Client/StockMapping.cs), and the
//! scripted client flies the same craft on it.

mod common;

use common::{close, TestServer};
use nova_proto::control as cp;
use nova_proto::save as pb;
use nova_scripted_client::client::DT;
use nova_scripted_client::ScriptedClient;
use nova_server::catalog::G0;

const BOOSTER_THRUST: f64 = 215_000.0;
const BOOSTER_ISP: f64 = 320.0;
/// kg per unit of either propellant.
const DENSITY: f64 = 5.0;
const PAD_ALTITUDE: f64 = 72.5;
const ROOT_HEIGHT: f64 = 5.3;

fn part(name: &str, dry_mass: f64) -> cp::PartDef {
    cp::PartDef { name: name.into(), title: name.into(), dry_mass, ..Default::default() }
}

fn tank(resource: &str, capacity: f64) -> cp::TankDef {
    cp::TankDef { resource: resource.into(), capacity, tier: 0 }
}

fn engine(thrust: f64, isp: f64) -> cp::EngineDef {
    cp::EngineDef {
        max_thrust: thrust,
        isp,
        propellants: vec![
            cp::Propellant { resource: "LiquidFuel".into(), ratio: 0.9 },
            cp::Propellant { resource: "Oxidizer".into(), ratio: 1.1 },
        ],
    }
}

fn body(index: u32, name: &str, parent: i32, mu: f64, radius: f64, period: f64, sma: f64) -> cp::BodyDef {
    cp::BodyDef {
        index,
        name: name.into(),
        parent,
        mu,
        radius,
        soi_radius: if parent < 0 { f64::INFINITY } else { sma / 100.0 },
        rotates: true,
        rotation_period: period,
        initial_rotation: 1.5707963,
        tidally_locked: false,
        orbit: (parent >= 0).then(|| cp::Orbit { body: parent as u32, semi_major_axis: sma, ..Default::default() }),
    }
}

/// The slice's craft: a stack, each part attached under the one before.
fn slice() -> cp::CraftDef {
    let stack: [(&str, i32, f32); 7] = [
        ("probeCoreOcto.v2", -1, 0.0),
        ("batteryBankMini", -1, -0.29),
        ("fuelTankSmallFlat", -1, -0.70),
        ("liquidEngine3.v2", 2, -1.01),
        ("Decoupler.1", 1, -1.89),
        ("fuelTank", -1, -2.92),
        ("liquidEngine2.v2", 0, -3.83),
    ];
    cp::CraftDef {
        name: "slice".into(),
        title: "Nova Slice".into(),
        root_height: ROOT_HEIGHT,
        parts: stack
            .iter()
            .enumerate()
            .map(|(i, (name, stage, y))| cp::CraftPart {
                structure: Some(pb::PartStructure {
                    part_name: name.to_string(),
                    parent_index: i as i32 - 1,
                    org_pos: Some(pb::Vec3 { x: 0.0, y: *y, z: 0.0 }),
                    org_rot: Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
                    attachment: (i > 0).then(|| pb::Attachment { parent_node_index: 1, child_node_index: 0, ..Default::default() }),
                    ..Default::default()
                }),
                stage: *stage,
                feeds_stages: vec![],
            })
            .collect(),
    }
}

/// What the mod sends from a stock install, in outline.
fn stock_catalogue() -> cp::Catalogue {
    cp::Catalogue {
        resources: vec![
            cp::ResourceDef { name: "LiquidFuel".into(), density: DENSITY, boiloff_per_second: 0.0 },
            cp::ResourceDef { name: "Oxidizer".into(), density: DENSITY, boiloff_per_second: 0.0 },
        ],
        parts: vec![
            cp::PartDef { battery: 10_000.0, load_watts: 20.0, ..part("probeCoreOcto.v2", 100.0) },
            cp::PartDef { battery: 200_000.0, ..part("batteryBankMini", 10.0) },
            cp::PartDef { tanks: vec![tank("LiquidFuel", 45.0), tank("Oxidizer", 55.0)], ..part("fuelTankSmallFlat", 62.5) },
            cp::PartDef { tanks: vec![tank("LiquidFuel", 180.0), tank("Oxidizer", 220.0)], ..part("fuelTank", 250.0) },
            cp::PartDef { engine: Some(engine(60_000.0, 345.0)), ..part("liquidEngine3.v2", 500.0) },
            cp::PartDef { engine: Some(engine(BOOSTER_THRUST, BOOSTER_ISP)), ..part("liquidEngine2.v2", 1500.0) },
            cp::PartDef { decoupler: true, ..part("Decoupler.1", 40.0) },
        ],
        bodies: vec![
            body(0, "Sun", -1, 1.1723328e18, 261_600_000.0, 432_000.0, 0.0),
            body(1, "Kerbin", 0, 3.5316e12, 600_000.0, 21_549.425, 13_599_840_256.0),
            body(2, "Mun", 1, 6.5138398e10, 200_000.0, 138_984.38, 12_000_000.0),
        ],
        launch_sites: vec![cp::LaunchSite {
            name: "LaunchPad".into(),
            body: 1,
            latitude: (-0.0972f64).to_radians(),
            longitude: (-74.5577f64).to_radians(),
            altitude: PAD_ALTITUDE,
        }],
        crafts: vec![slice()],
    }
}

fn set_catalogue(c: &mut ScriptedClient, catalogue: cp::Catalogue) -> cp::CommandResult {
    c.command(cp::command::Op::SetCatalogue(cp::SetCatalogue { catalogue: Some(catalogue) })).unwrap()
}

fn launch(c: &mut ScriptedClient, craft: &str) -> cp::CommandResult {
    c.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: "LaunchPad".into(), crew: vec![] })).unwrap()
}

fn rotate(q: &cp::Quatd, v: [f64; 3]) -> [f64; 3] {
    let u = [q.x, q.y, q.z];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|x| 2.0 * x);
    let c = cross(u, t);
    [v[0] + q.w * t[0] + c[0], v[1] + q.w * t[1] + c[1], v[2] + q.w * t[2] + c[2]]
}

#[test]
fn a_craft_from_an_uploaded_catalogue_is_launched_placed_and_flown_to_exact_depletion() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    assert_eq!(c.scene, cp::Scene::MainMenu, "a server with no game is at the main menu");
    assert_eq!(set_catalogue(&mut c, stock_catalogue()).status, cp::Status::Ok as i32);
    c.new_game().unwrap();

    // The fixture is gone: the catalogue is replaced as a whole.
    assert_eq!(launch(&mut c, "two-stage").status, cp::Status::UnknownTarget as i32);
    let v = c.launch("slice").unwrap();

    // The definition the client materialises from carries what it uploaded.
    let reconcile = c.reconciles.last().unwrap().clone();
    let desired = &reconcile.vessels[0];
    let structure = desired.definition.as_ref().unwrap().structure.as_ref().unwrap();
    let names: Vec<&str> = structure.parts.iter().map(|p| p.part_name.as_str()).collect();
    assert_eq!(names, slice().parts.iter().map(|p| p.structure.as_ref().unwrap().part_name.as_str()).collect::<Vec<_>>());
    for (got, sent) in structure.parts.iter().zip(&slice().parts) {
        let sent = sent.structure.as_ref().unwrap();
        assert_eq!((got.org_pos, got.org_rot, got.attachment, got.parent_index), (sent.org_pos, sent.org_rot, sent.attachment, sent.parent_index));
        assert_ne!(got.id, 0, "the server minted the id");
    }
    let stages = &desired.definition.as_ref().unwrap().state.as_ref().unwrap().stages;
    let ids: Vec<u32> = structure.parts.iter().map(|p| p.id).collect();
    assert_eq!(stages.iter().map(|s| s.part_ids.clone()).collect::<Vec<_>>(), vec![vec![ids[6]], vec![ids[4]], vec![ids[3]]]);

    // On the site: at the pad's altitude plus the craft's root height,
    // moving with the ground, root axes east, north and up.
    let k = desired.kinematics.as_ref().unwrap();
    let p = k.position.as_ref().unwrap();
    let r = (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
    assert!(close(r, 600_000.0 + PAD_ALTITUDE + ROOT_HEIGHT, 1e-6), "radius {r}");
    assert!(close((p.z / r).asin().to_degrees(), -0.0972, 1e-9));
    let up = [p.x / r, p.y / r, p.z / r];
    let q = k.rotation.as_ref().unwrap();
    assert!(close(q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w, 1.0, 1e-12));
    let (east, north, zenith) = (rotate(q, [1.0, 0.0, 0.0]), rotate(q, [0.0, 1.0, 0.0]), rotate(q, [0.0, 0.0, 1.0]));
    for i in 0..3 {
        assert!(close(zenith[i], up[i], 1e-12), "the root's +Z is up");
    }
    assert!(close(east[2], 0.0, 1e-12) && north[2] > 0.99, "+X is east (level), +Y is north");
    let velocity = k.velocity.as_ref().unwrap();
    let ground = std::f64::consts::TAU / 21_549.425 * (p.x * p.x + p.y * p.y).sqrt();
    assert!(close((velocity.x * velocity.x + velocity.y * velocity.y).sqrt(), ground, 1e-9) && velocity.z == 0.0);
    assert_eq!(k.situation, cp::Situation::Prelaunch as i32);

    // The Reconcile states every part's mass, so nothing is ever massless.
    let dry = 100.0 + 10.0 + 62.5 + 500.0 + 40.0 + 250.0 + 1500.0;
    let wet = dry + (100.0 + 400.0) * DENSITY;
    assert_eq!(desired.outputs.len(), 7);
    let stated: f64 = desired.outputs.iter().map(|o| o.mass.as_ref().unwrap().value).sum();
    assert!(close(stated, wet, 1e-9), "{stated}");
    assert!(close(c.mass(&c.vessels[&v]).unwrap(), wet, 1e-9));

    // Fly it: the booster burns its own tank, and only that, to nothing.
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(DT).unwrap();
    let t0 = c.ut - DT;
    assert_eq!(c.thrust(&c.vessels[&v]), BOOSTER_THRUST);
    let flow = BOOSTER_THRUST / (BOOSTER_ISP * G0);
    let burn = 400.0 * DENSITY / flow;
    c.run_until(burn + 1.0, |c| c.thrust(&c.vessels[&v]) == 0.0).unwrap();
    let late = c.ut - (t0 + burn);
    assert!((0.0..=2.0 * DT).contains(&late), "thrust ended {late} s after the analytic depletion time");
    assert!(close(c.mass(&c.vessels[&v]).unwrap(), wet - 400.0 * DENSITY, 1e-6));
    let impulse = c.impulse[&ids[6]];
    assert!(close(impulse, BOOSTER_THRUST * burn, BOOSTER_THRUST * 2.0 * DT), "impulse {impulse}");

    // Stage: the spent stage keeps the poses its parts were launched with.
    c.stage().unwrap();
    c.run_for(3.0 * DT).unwrap();
    assert_eq!(c.vessels.len(), 2);
    c.quicksave().unwrap();
    c.quickload().unwrap();
    let reconcile = c.reconciles.last().unwrap();
    let debris = reconcile.vessels.iter().find(|d| d.vessel != v).unwrap();
    let parts = &debris.definition.as_ref().unwrap().structure.as_ref().unwrap().parts;
    assert_eq!(parts.iter().map(|p| p.part_name.as_str()).collect::<Vec<_>>(), vec!["Decoupler.1", "fuelTank", "liquidEngine2.v2"]);
    assert_eq!(parts[0].org_pos, slice().parts[4].structure.as_ref().unwrap().org_pos, "poses are not re-based by the server");
    assert_eq!(c.event_failures, vec![]);
    assert!(!server.process.log_text().contains("\"WARN\"") && !server.process.log_text().contains("\"ERROR\""));
}

#[test]
fn a_quickload_mid_burn_states_thrust_and_mass_in_the_reconcile_itself() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    assert_eq!(set_catalogue(&mut c, stock_catalogue()).status, cp::Status::Ok as i32);
    c.new_game().unwrap();
    let v = c.launch("slice").unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(4.0).unwrap();
    c.quicksave().unwrap();
    let saved_ut = c.ut;
    let saved_mass = c.mass(&c.vessels[&v]).unwrap();
    c.run_for(3.0).unwrap();
    c.quickload().unwrap();

    let reconcile = c.reconciles.last().unwrap();
    assert!(close(reconcile.ut, saved_ut, 1e-9));
    let desired = &reconcile.vessels[0];
    let thrust: f64 = desired.outputs.iter().map(|o| o.thrust).sum();
    assert_eq!(thrust, BOOSTER_THRUST, "the engine's thrust is in the Reconcile");
    let mass: f64 = desired.outputs.iter().map(|o| o.mass.as_ref().unwrap().value).sum();
    let rate: f64 = desired.outputs.iter().map(|o| o.mass.as_ref().unwrap().rate).sum();
    assert!(close(mass, saved_mass, 1e-6), "{mass} vs {saved_mass}");
    assert!(close(rate, -BOOSTER_THRUST / (BOOSTER_ISP * G0), 1e-9), "and the mass is still falling at the engine's flow");
    // Before any frame on the new timeline, the client already has both.
    assert_eq!(c.thrust(&c.vessels[&v]), BOOSTER_THRUST);
    assert!(close(c.mass(&c.vessels[&v]).unwrap(), saved_mass, 1e-6));
}

#[test]
fn a_catalogue_is_refused_whole_when_inconsistent_and_while_the_world_has_vessels() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();

    let bad: Vec<(&str, Box<dyn Fn(&mut cp::Catalogue)>)> = vec![
        ("a part twice", Box::new(|k| k.parts.push(k.parts[0].clone()))),
        ("a tank of an unknown resource", Box::new(|k| k.parts[2].tanks[0].resource = "Unobtainium".into())),
        ("an engine with no thrust", Box::new(|k| k.parts[4].engine.as_mut().unwrap().max_thrust = 0.0)),
        ("an engine burning nothing", Box::new(|k| k.parts[4].engine.as_mut().unwrap().propellants.clear())),
        ("a NaN mass", Box::new(|k| k.parts[0].dry_mass = f64::NAN)),
        ("a negative capacity", Box::new(|k| k.parts[2].tanks[0].capacity = -1.0)),
        ("no bodies", Box::new(|k| k.bodies.clear())),
        ("two roots", Box::new(|k| k.bodies[1].parent = -1)),
        ("a body that orbits itself", Box::new(|k| k.bodies[2].parent = 2)),
        ("a cycle of bodies", Box::new(|k| {
            k.bodies[1].parent = 2;
        })),
        ("a gap in the body indices", Box::new(|k| k.bodies[2].index = 7)),
        ("a body without mass", Box::new(|k| k.bodies[1].mu = 0.0)),
        ("an open orbit", Box::new(|k| k.bodies[1].orbit.as_mut().unwrap().eccentricity = 1.5)),
        ("a site on no body", Box::new(|k| k.launch_sites[0].body = 9)),
        ("a craft of unknown parts", Box::new(|k| k.crafts[0].parts[1].structure.as_mut().unwrap().part_name = "nothing".into())),
        ("a craft whose child comes first", Box::new(|k| k.crafts[0].parts[1].structure.as_mut().unwrap().parent_index = 5)),
        ("a craft placed at infinity", Box::new(|k| k.crafts[0].parts[1].structure.as_mut().unwrap().org_pos.as_mut().unwrap().y = f32::INFINITY)),
        ("a craft with no parts", Box::new(|k| k.crafts[0].parts.clear())),
    ];
    for (what, spoil) in &bad {
        let mut catalogue = stock_catalogue();
        spoil(&mut catalogue);
        let result = set_catalogue(&mut c, catalogue);
        assert_eq!(result.status, cp::Status::InvalidArgument as i32, "{what}: {}", result.message);
        assert!(!result.message.is_empty(), "{what}");
    }
    let empty = c.command(cp::command::Op::SetCatalogue(cp::SetCatalogue { catalogue: None })).unwrap();
    assert_eq!(empty.status, cp::Status::InvalidArgument as i32);

    // Nothing changed: the fixture's craft still launches, and the
    // catalogue cannot be swapped under a vessel built from it.
    let v = c.launch("two-stage").unwrap();
    assert_eq!(set_catalogue(&mut c, stock_catalogue()).status, cp::Status::Refused as i32);
    c.run_for(0.2).unwrap();
    assert_eq!(c.vessels[&v].parts.len(), 8);

    // With the vessel gone it is accepted, and the server is still sound.
    assert_eq!(c.command(cp::command::Op::Terminate(cp::Terminate { vessel: v })).unwrap().status, cp::Status::Ok as i32);
    assert_eq!(set_catalogue(&mut c, stock_catalogue()).status, cp::Status::Ok as i32);
    assert!(c.launch("slice").is_ok());
    c.run_for(0.2).unwrap();
}
