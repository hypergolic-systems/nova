//! Part definitions read by the server from config files, and the check of
//! them against what KSP loaded (proto/nova_control.proto, "What a part
//! is").
//!
//! KSP-free. The GameData directories are fixtures: the server's own
//! (`fixtures/GameData`, Nova's format) and one shaped like stock's
//! (`fixtures/stock-shaped`), on which the scripted client flies the craft
//! that `crates/ksp-harness/src/nova.rs` flies in the real game. The real
//! install's files are read in `crates/ksp-cfg/tests/stock.rs` and in
//! `stock_install` below.

mod common;

use std::path::{Path, PathBuf};

use common::{close, copy_gamedata, fixture_gamedata, loaded_parts, stock_shaped_gamedata, TestServer};
use nova_proto::control as cp;
use nova_scripted_client::client::DT;
use nova_scripted_client::ScriptedClient;
use nova_server::catalog::{Catalog, DecouplerDef, NodeKind, FIXTURE_GAMEDATA, G0, TIER_BAC, TIER_MLI};

const BOOSTER_THRUST: f64 = 215_000.0;
const BOOSTER_ISP: f64 = 320.0;
/// kg per unit of either propellant.
const DENSITY: f64 = 5.0;
const PAD_ALTITUDE: f64 = 72.5;
/// The slice craft's root above its lowest attach node, plus the clearance.
const ROOT_HEIGHT: f64 = 5.4663068 + 0.15;
/// Rest positions down the stack (KSP's Y), from the parts' attach nodes.
const STACK_Y: [f64; 7] = [0.0, -0.2870818, -0.6995818, -1.0120818, -1.8920818, -2.9238068, -3.8363068];
const SLICE_PARTS: [&str; 7] =
    ["probeCoreOcto.v2", "batteryBankMini", "fuelTankSmallFlat", "liquidEngine3.v2", "Decoupler.1", "fuelTank", "liquidEngine2.v2"];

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

/// What the mod reports from a KSP that loaded `gamedata`, in outline:
/// its parts, stock's bodies and the launch pad.
fn report(gamedata: &Path) -> cp::ReportInstall {
    cp::ReportInstall {
        parts: loaded_parts(gamedata),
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
    }
}

fn send_report(c: &mut ScriptedClient, report: cp::ReportInstall) -> cp::CommandResult {
    c.command(cp::command::Op::ReportInstall(report)).unwrap()
}

fn launch(c: &mut ScriptedClient, craft: &str) -> cp::CommandResult {
    c.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: "LaunchPad".into(), crew: vec![] })).unwrap()
}

fn server_on(gamedata: &Path) -> TestServer {
    TestServer::start(&["--gamedata", gamedata.to_str().unwrap()])
}

fn rotate(q: &cp::Quatd, v: [f64; 3]) -> [f64; 3] {
    let u = [q.x, q.y, q.z];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|x| 2.0 * x);
    let c = cross(u, t);
    [v[0] + q.w * t[0] + c[0], v[1] + q.w * t[1] + c[1], v[2] + q.w * t[2] + c[2]]
}

// ---- Reading definitions ---------------------------------------------------

#[test]
fn the_fixture_compiled_into_the_server_is_the_fixture_gamedata_on_disk() {
    let on_disk = ksp_cfg::read_gamedata(&fixture_gamedata()).unwrap();
    let files: Vec<(&str, &str)> = on_disk.iter().map(|f| (f.path.as_str(), std::str::from_utf8(&f.bytes).unwrap())).collect();
    assert_eq!(files, FIXTURE_GAMEDATA.to_vec(), "FIXTURE_GAMEDATA in catalog.rs lists every file of fixtures/GameData");
    for f in &on_disk {
        assert_eq!(f.parsed.diagnostics, vec![], "{}", f.path);
    }
    let read = Catalog::from_gamedata(&fixture_gamedata()).unwrap();
    let builtin = Catalog::builtin();
    assert_eq!(read.problems(), &[] as &[String]);
    assert_eq!(read.parts().collect::<Vec<_>>(), builtin.parts().collect::<Vec<_>>());
    assert_eq!(read.resources().collect::<Vec<_>>(), builtin.resources().collect::<Vec<_>>());
    assert_eq!(read.crafts().collect::<Vec<_>>(), builtin.crafts().collect::<Vec<_>>());
}

#[test]
fn the_fixture_parts_are_what_their_nova_nodes_say() {
    let c = Catalog::builtin();
    assert_eq!(c.problems(), &[] as &[String]);
    assert_eq!(c.parts().count(), 10);
    assert!(c.parts().all(|p| p.simulated && p.source.is_some()));
    let part = |name: &str| c.part(name).unwrap();

    let core = part("probeCore");
    assert_eq!((core.title.as_str(), core.dry_mass, core.battery, core.load_watts, core.command), ("OKTO Probe Core", 100.0, Some(18_000.0), 30.0, true));
    assert_eq!(part("rtg").generator_watts, 40.0);
    assert_eq!(part("solarPanel").solar_watts, 60.0);
    assert_eq!((part("solarPanel").dry_mass, part("monoTank").dry_mass, part("cryoTank").dry_mass), (5.0, 40.0, 350.0));

    let cryo: Vec<(&str, f64, i32)> = part("cryoTank").tanks.iter().map(|t| (t.resource.as_str(), t.capacity, t.tier)).collect();
    assert_eq!(cryo, vec![("Liquid Hydrogen", 2000.0, TIER_BAC), ("Liquid Oxygen", 700.0, TIER_MLI)]);

    let engine = part("vacEngine").engine.as_ref().unwrap();
    assert_eq!((engine.max_thrust, engine.isp), (30_000.0, 420.0));
    let burned: Vec<(&str, f64, f64)> = engine.propellants.iter().map(|p| (p.resource.as_str(), p.ratio, p.density)).collect();
    assert_eq!(burned, vec![("Liquid Hydrogen", 60.0, 0.07), ("Liquid Oxygen", 21.0, 1.2)]);
    let booster = part("boosterEngine").engine.as_ref().unwrap();
    assert_eq!((booster.max_thrust, booster.isp, part("boosterEngine").dry_mass), (200_000.0, 300.0, 600.0));

    let cell = part("fuelCell").fuel_cell.as_ref().unwrap();
    assert_eq!((cell.watts, cell.start_below, cell.stop_above), (50.0, 0.20, 0.80));
    assert_eq!(cell.reactants, vec![("Liquid Hydrogen".to_string(), 1.25e-5), ("Liquid Oxygen".to_string(), 5.8e-6)]);
    assert_eq!(part("decoupler").decoupler, Some(DecouplerDef { ejection_impulse: 500.0 }));
    assert!(part("boosterTank").decoupler.is_none() && !part("boosterTank").command);

    let hydrogen = c.resource("Liquid Hydrogen").unwrap();
    assert_eq!((hydrogen.density, hydrogen.boiloff_per_second), (0.07, 5.0e-6));
    assert_eq!(c.resource("Electric Charge").unwrap().density, 0.0);
    assert_eq!(c.resources().count(), 5);

    // What KSP reads from the same node: attach nodes, in its order.
    let tank = part("cryoTank");
    assert_eq!(tank.attach_nodes.iter().map(|n| (n.id.as_str(), n.kind, n.position[1])).collect::<Vec<_>>(), vec![("top", NodeKind::Stack, 1.2), ("bottom", NodeKind::Stack, -1.2)]);
    assert_eq!(tank.surface_node.as_ref().unwrap().position, [0.5, 0.0, 0.0]);

    let crafts: Vec<&str> = c.crafts().map(|c| c.name.as_str()).collect();
    assert_eq!(crafts, vec!["drop-tanks", "power-sat", "probe", "two-stage"], "the slice needs stock's parts");
}

#[test]
fn stock_parts_are_simulated_through_the_stand_in_mapping() {
    let c = Catalog::from_gamedata(&stock_shaped_gamedata()).unwrap();
    assert_eq!(c.problems(), &[] as &[String]);
    let part = |name: &str| c.part(name).unwrap();
    for name in SLICE_PARTS {
        assert!(part(name).simulated, "{name}");
    }
    assert_eq!(c.parts().count(), 8);
    let strut = part("strutCube");
    assert!(!strut.simulated, "a stock part that is not mapped is known, not simulated");
    assert_eq!((strut.dry_mass, strut.attach_nodes.len()), (1.0, 2));

    let dry: Vec<f64> = SLICE_PARTS.iter().map(|n| part(n).dry_mass).collect();
    assert_eq!(dry, vec![100.0, 10.0, 62.5, 500.0, 40.0, 250.0, 1500.0]);
    // One unit of ElectricCharge is a kilojoule; the command module's rate
    // is the avionics load.
    let core = part("probeCoreOcto.v2");
    assert_eq!((core.battery, core.load_watts, core.command), (Some(10_000.0), 20.0, true));
    assert_eq!(part("batteryBankMini").battery, Some(200_000.0));
    assert!(!part("batteryBankMini").command);
    let tanks = |name: &str| part(name).tanks.iter().map(|t| (t.resource.as_str(), t.capacity)).collect::<Vec<_>>();
    assert_eq!(tanks("fuelTankSmallFlat"), vec![("LiquidFuel", 45.0), ("Oxidizer", 55.0)]);
    assert_eq!(tanks("fuelTank"), vec![("LiquidFuel", 180.0), ("Oxidizer", 220.0)]);
    let upper = part("liquidEngine3.v2").engine.as_ref().unwrap();
    assert_eq!((upper.max_thrust, upper.isp, upper.thrust_transform.as_str()), (60_000.0, 345.0, "thrustTransform"));
    let booster = part("liquidEngine2.v2").engine.as_ref().unwrap();
    assert_eq!((booster.max_thrust, booster.isp), (BOOSTER_THRUST, BOOSTER_ISP));
    assert_eq!(booster.propellants.iter().map(|p| (p.resource.as_str(), p.ratio, p.density)).collect::<Vec<_>>(), vec![("LiquidFuel", 0.9, DENSITY), ("Oxidizer", 1.1, DENSITY)]);
    // 100 kN for one 20 ms frame, half to each side.
    assert_eq!(part("Decoupler.1").decoupler, Some(DecouplerDef { ejection_impulse: 1000.0 }));
    assert_eq!(c.resource("LiquidFuel").unwrap().density, DENSITY);
    assert!(c.resource("ElectricCharge").is_none(), "stock's charge is a battery, not a fluid");

    // Titles are stock's localisation tags, resolved from its dictionary.
    assert_eq!(part("fuelTank").title, "FL-T400 Fuel Tank");
    assert_eq!(part("liquidEngine3.v2").title, "LV-909 \"Terrier\" Liquid Fuel Engine");
    assert_eq!(strut.title, "#autoLOC_500759", "a tag the dictionary lacks is left as it is");

    // The OKTO lists its bottom node first: that is index 0 in KSP too.
    assert_eq!(core.node("bottom").unwrap().0, 0);
    assert_eq!(core.node("top").unwrap().0, 1);

    // The slice craft, stacked by attach nodes as the editor would.
    assert_eq!(c.crafts().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["slice"]);
    let slice = c.craft("slice").unwrap();
    assert_eq!(slice.parts.iter().map(|p| p.part.as_str()).collect::<Vec<_>>(), SLICE_PARTS.to_vec());
    for (p, y) in slice.parts.iter().zip(STACK_Y) {
        let pos = p.placement.org_pos.as_ref().unwrap();
        assert!(close(pos.y as f64, y, 1e-6) && pos.x == 0.0 && pos.z == 0.0, "{}: {pos:?}", p.part);
    }
    assert!(close(slice.root_height, ROOT_HEIGHT, 1e-9), "{}", slice.root_height);
    let nodes: Vec<(i32, i32)> =
        slice.parts[1..].iter().map(|p| p.placement.attachment.as_ref().map(|a| (a.parent_node_index, a.child_node_index)).unwrap()).collect();
    assert_eq!(nodes, vec![(0, 0), (1, 0), (1, 0), (1, 0), (1, 0), (1, 0)]);
    assert_eq!(slice.parts.iter().map(|p| p.stage).collect::<Vec<_>>(), vec![None, None, None, Some(2), Some(1), None, Some(0)]);
}

#[test]
fn a_real_ksp_install_is_read_whole_with_the_seven_stock_parts_simulated() {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if !dir.is_dir() {
        eprintln!("no KSP install at {}: skipped", dir.display());
        return;
    }
    let began = std::time::Instant::now();
    let c = Catalog::from_gamedata(&dir).unwrap();
    println!("{} parts, {} resources, {} crafts in {:?}", c.parts().count(), c.resources().count(), c.crafts().count(), began.elapsed());
    assert_eq!(c.problems(), &[] as &[String]);
    assert!(c.parts().count() > 250);
    let simulated: Vec<&str> = c.parts().filter(|p| p.simulated).map(|p| p.name.as_str()).collect();
    let mut expected = SLICE_PARTS.to_vec();
    expected.sort_unstable();
    assert_eq!(simulated, expected);
    // The real files give the numbers the stock-shaped fixture was written
    // with: the two catalogues simulate the same seven parts.
    let shaped = Catalog::from_gamedata(&stock_shaped_gamedata()).unwrap();
    for name in SLICE_PARTS {
        let (real, fixture) = (c.part(name).unwrap(), shaped.part(name).unwrap());
        let comparable = |p: &nova_server::catalog::PartDef| nova_server::catalog::PartDef { source: None, surface_node: None, ..p.clone() };
        let mut real = comparable(real);
        // Stock's real engines and tanks have more nodes and variants than
        // the fixture bothers with; the stack nodes are the same.
        real.attach_nodes.retain(|n| n.id == "top" || n.id == "bottom");
        assert_eq!(real, comparable(fixture), "{name}");
    }
    let slice = c.craft("slice").unwrap();
    assert_eq!(slice, shaped.craft("slice").unwrap());
    // Every part has a source and a title; most titles resolved.
    assert!(c.parts().all(|p| p.source.is_some() && !p.title.is_empty()));
    let unresolved = c.parts().filter(|p| p.title.starts_with('#')).count();
    assert_eq!(unresolved, 0, "stock's dictionary has every stock title");
}

// ---- Flying on definitions read from disk ----------------------------------

#[test]
fn a_craft_of_parts_read_from_gamedata_is_launched_placed_and_flown_to_exact_depletion() {
    let gamedata = stock_shaped_gamedata();
    let server = server_on(&gamedata);
    let mut c = server.client();
    assert_eq!(c.scene, cp::Scene::MainMenu, "a server with no game is at the main menu");
    let checked = send_report(&mut c, report(&gamedata));
    assert_eq!(checked.status, cp::Status::Ok as i32, "{}", checked.message);
    c.new_game().unwrap();

    // Only what is under the directory it was given.
    assert_eq!(launch(&mut c, "two-stage").status, cp::Status::UnknownTarget as i32);
    let v = c.launch("slice").unwrap();

    // The definition the client materialises from is the server's own.
    let reconcile = c.reconciles.last().unwrap().clone();
    let desired = &reconcile.vessels[0];
    let structure = desired.definition.as_ref().unwrap().structure.as_ref().unwrap();
    let names: Vec<&str> = structure.parts.iter().map(|p| p.part_name.as_str()).collect();
    assert_eq!(names, SLICE_PARTS.to_vec());
    for (i, got) in structure.parts.iter().enumerate() {
        assert!(close(got.org_pos.as_ref().unwrap().y as f64, STACK_Y[i], 1e-6));
        assert_eq!(got.parent_index, i as i32 - 1);
        assert_eq!(got.attachment.is_some(), i > 0);
        assert_ne!(got.id, 0, "the server minted the id");
    }
    let stages = &desired.definition.as_ref().unwrap().state.as_ref().unwrap().stages;
    let ids: Vec<u32> = structure.parts.iter().map(|p| p.id).collect();
    assert_eq!(stages.iter().map(|s| s.part_ids.clone()).collect::<Vec<_>>(), vec![vec![ids[6]], vec![ids[4]], vec![ids[3]]]);

    // On the site KSP reported: at the pad's altitude plus the craft's root
    // height, moving with the ground, root axes east, north and up.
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

    // Stage: the directive carries the decoupler's impulse, from stock's
    // config; the spent stage keeps the poses its parts were launched with.
    c.stage().unwrap();
    c.run_for(3.0 * DT).unwrap();
    assert_eq!(c.vessels.len(), 2);
    assert_eq!(c.separations.len(), 1);
    assert_eq!((c.separations[0].part, c.separations[0].impulse), (ids[4], 1000.0));
    c.quicksave().unwrap();
    c.quickload().unwrap();
    let reconcile = c.reconciles.last().unwrap();
    let debris = reconcile.vessels.iter().find(|d| d.vessel != v).unwrap();
    let parts = &debris.definition.as_ref().unwrap().structure.as_ref().unwrap().parts;
    assert_eq!(parts.iter().map(|p| p.part_name.as_str()).collect::<Vec<_>>(), vec!["Decoupler.1", "fuelTank", "liquidEngine2.v2"]);
    assert!(close(parts[0].org_pos.as_ref().unwrap().y as f64, STACK_Y[4], 1e-6), "poses are not re-based by the server");
    assert_eq!(c.event_failures, vec![]);
    assert!(!server.process.log_text().contains("\"WARN\"") && !server.process.log_text().contains("\"ERROR\""));
}

#[test]
fn a_quickload_mid_burn_states_thrust_and_mass_in_the_reconcile_itself() {
    let gamedata = stock_shaped_gamedata();
    let server = server_on(&gamedata);
    let mut c = server.client();
    assert_eq!(send_report(&mut c, report(&gamedata)).status, cp::Status::Ok as i32);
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

// ---- The check against what KSP loaded --------------------------------------

#[test]
fn a_report_that_matches_is_answered_with_the_parts_the_server_simulates() {
    let gamedata = stock_shaped_gamedata();
    let server = server_on(&gamedata);
    let mut c = server.client();
    // Stock builds its kerbals and flag itself and records no file for
    // them, whether or not a config defines a part of that name: those are
    // KSP's own and are not compared.
    let mut r = report(&gamedata);
    for (name, i) in [("kerbalEVAVintage", None), ("strutCube", r.parts.iter().position(|p| p.name == "strutCube"))] {
        let own = cp::LoadedPart { name: name.into(), file: String::new(), sha256: vec![], changed_since_load: false };
        match i {
            Some(i) => r.parts[i] = own,
            None => r.parts.push(own),
        }
    }
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let install = result.install.unwrap();
    assert_eq!(install.mismatches, Vec::<String>::new());
    let mut names: Vec<&str> = install.parts.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    let mut expected = SLICE_PARTS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected, "the seven mapped parts, and not the strut");
    let by_name = |n: &str| install.parts.iter().find(|p| p.name == n).unwrap();
    assert!(by_name("probeCoreOcto.v2").command && !by_name("fuelTank").command);
    assert_eq!(by_name("liquidEngine2.v2").thrust_transform, "thrustTransform");
    assert_eq!(by_name("fuelTank").thrust_transform, "");
    assert!(server.process.log_text().contains("KSP loaded what the server read"));
}

/// A spoiled report, and something its refusal must say.
type Spoil = (&'static str, Box<dyn Fn(&mut cp::ReportInstall)>, &'static str);

#[test]
fn any_difference_between_what_ksp_loaded_and_what_the_server_read_refuses_the_game() {
    let gamedata = stock_shaped_gamedata();
    let server = server_on(&gamedata);
    let mut c = server.client();
    let tank = |r: &cp::ReportInstall| r.parts.iter().position(|p| p.name == "fuelTank").unwrap();

    let spoiled: Vec<Spoil> = vec![
        (
            "a file edited after the server read it",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].sha256[0] ^= 1;
            }),
            "Squad/Parts/fuelTanks.cfg (part \"fuelTank\") is not the file the server read",
        ),
        (
            "a file edited after KSP loaded it",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].changed_since_load = true;
            }),
            "Squad/Parts/fuelTanks.cfg (part \"fuelTank\") was changed after KSP loaded it",
        ),
        (
            "a part KSP loaded from somewhere else",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].file = "OtherMod/Parts/fuelTank.cfg".into();
            }),
            "KSP loaded part \"fuelTank\" from OtherMod/Parts/fuelTank.cfg; the server read it from Squad/Parts/fuelTanks.cfg",
        ),
        (
            "a part only KSP has",
            Box::new(|r| {
                r.parts.push(cp::LoadedPart { name: "modPart".into(), file: "Mod/part.cfg".into(), sha256: vec![0; 32], changed_since_load: false })
            }),
            "KSP loaded part \"modPart\" from Mod/part.cfg; the server found no such part",
        ),
        (
            "a part only the server has",
            Box::new(move |r| {
                let i = tank(r);
                r.parts.remove(i);
            }),
            "the server read part \"fuelTank\" from Squad/Parts/fuelTanks.cfg; KSP did not load it",
        ),
        (
            "a part reported twice",
            Box::new(move |r| {
                let i = tank(r);
                r.parts.push(r.parts[i].clone());
            }),
            "KSP reported part \"fuelTank\" twice",
        ),
        (
            "a simulated part KSP has no file for",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].file.clear();
            }),
            "the server simulates part \"fuelTank\", which KSP did not load from a config file",
        ),
        ("a launch site on no body", Box::new(|r| r.launch_sites[0].body = 9), "launch site \"LaunchPad\" is on unknown body 9"),
        ("a launch site at NaN", Box::new(|r| r.launch_sites[0].latitude = f64::NAN), "launch site \"LaunchPad\""),
    ];
    for (what, spoil, expect) in &spoiled {
        let mut r = report(&gamedata);
        spoil(&mut r);
        let result = send_report(&mut c, r);
        assert_eq!(result.status, cp::Status::Refused as i32, "{what}: {}", result.message);
        assert!(result.message.contains("do not match what KSP loaded"), "{what}: {}", result.message);
        assert!(result.message.contains(expect), "{what}: {}", result.message);
        let install = result.install.unwrap();
        assert_eq!(install.mismatches.len(), 1, "{what}: {:?}", install.mismatches);
        assert!(install.parts.is_empty(), "{what}: no part is handed over");

        // No game starts on a mismatch, and the refusal says why.
        for op in [
            cp::command::Op::NewGame(cp::NewGame { title: "x".into() }),
            cp::command::Op::LoadGame(cp::LoadGame { name: "quicksave".into() }),
            cp::command::Op::Launch(cp::Launch { craft: "slice".into(), site: "LaunchPad".into(), crew: vec![] }),
        ] {
            let refused = c.command(op).unwrap();
            assert_eq!(refused.status, cp::Status::Refused as i32, "{what}");
            assert!(refused.message.contains(expect), "{what}: {}", refused.message);
        }
        assert_eq!(c.scene, cp::Scene::MainMenu, "{what}");
    }

    // Several differences are all listed, and the message says how many more.
    let mut r = report(&gamedata);
    for p in &mut r.parts {
        p.sha256[0] ^= 1;
    }
    let result = send_report(&mut c, r);
    assert_eq!(result.install.unwrap().mismatches.len(), 8);
    assert!(result.message.contains("and 4 more"), "{}", result.message);
    let log = server.process.log_text();
    assert!(log.matches("is not the file the server read").count() >= 9, "every difference is in the server log");

    // A report that matches clears it.
    assert_eq!(send_report(&mut c, report(&gamedata)).status, cp::Status::Ok as i32);
    c.new_game().unwrap();
    let v = c.launch("slice").unwrap();
    c.run_for(0.2).unwrap();
    assert_eq!(c.vessels[&v].parts.len(), 7);

    // And the definitions cannot be re-reported under a vessel built from them.
    let result = send_report(&mut c, report(&gamedata));
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.contains("while the world holds vessels"));
    c.run_for(0.2).unwrap();
}

#[test]
fn a_body_table_that_is_not_one_tree_is_refused() {
    let gamedata = stock_shaped_gamedata();
    let server = server_on(&gamedata);
    let mut c = server.client();
    let bad: Vec<(&str, Box<dyn Fn(&mut cp::ReportInstall)>)> = vec![
        ("no bodies", Box::new(|k| k.bodies.clear())),
        ("two roots", Box::new(|k| k.bodies[1].parent = -1)),
        ("a body that orbits itself", Box::new(|k| k.bodies[2].parent = 2)),
        ("a cycle of bodies", Box::new(|k| k.bodies[1].parent = 2)),
        ("a gap in the body indices", Box::new(|k| k.bodies[2].index = 7)),
        ("a body without mass", Box::new(|k| k.bodies[1].mu = 0.0)),
        ("an open orbit", Box::new(|k| k.bodies[1].orbit.as_mut().unwrap().eccentricity = 1.5)),
        ("a NaN radius", Box::new(|k| k.bodies[1].radius = f64::NAN)),
    ];
    for (what, spoil) in &bad {
        let mut r = report(&gamedata);
        spoil(&mut r);
        let result = send_report(&mut c, r);
        assert_eq!(result.status, cp::Status::InvalidArgument as i32, "{what}: {}", result.message);
        assert!(result.message.contains("KSP's body table is not usable"), "{what}: {}", result.message);
        assert_eq!(c.command(cp::command::Op::NewGame(cp::NewGame::default())).unwrap().status, cp::Status::Refused as i32, "{what}");
    }
    assert_eq!(send_report(&mut c, report(&gamedata)).status, cp::Status::Ok as i32);
    c.new_game().unwrap();
}

#[test]
fn a_server_reading_another_install_or_none_is_told_apart_from_ksps() {
    // Started on the fixture compiled in, as with no --gamedata: a real KSP
    // has none of its parts.
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let result = send_report(&mut c, report(&stock_shaped_gamedata()));
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.contains("the built-in fixture"), "{}", result.message);
    let mismatches = result.install.unwrap().mismatches;
    assert_eq!(mismatches.len(), 8 + 10, "KSP's eight parts are unknown and the fixture's ten are not loaded: {mismatches:?}");

    // Started on a directory that is not there: it runs, and says so when asked.
    let server = server_on(Path::new("/nonexistent/GameData"));
    let mut c = server.client();
    let result = send_report(&mut c, report(&stock_shaped_gamedata()));
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.contains("/nonexistent/GameData, which could not be read"), "{}", result.message);
    assert!(server.process.log_text().contains("cannot read /nonexistent/GameData"));
    // Without a report nothing has been refused: that is how --dev and the
    // scripted client run. It simply has nothing to launch.
    let server = server_on(Path::new("/nonexistent/GameData"));
    let mut c = server.client();
    c.new_game().unwrap();
    assert_eq!(launch(&mut c, "slice").status, cp::Status::UnknownTarget as i32);
}

#[test]
fn a_broken_nova_definition_refuses_the_game_and_names_the_file() {
    let gamedata = copy_gamedata(&fixture_gamedata(), "broken");
    let path = gamedata.join("NovaFixture/Parts/cryoTank.cfg");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("capacity = 2000", "capacity = lots")).unwrap();
    let c = Catalog::from_gamedata(&gamedata).unwrap();
    assert_eq!(c.problems().len(), 1);
    assert!(!c.part("cryoTank").unwrap().simulated);
    assert!(c.craft("two-stage").is_none() && c.craft("probe").is_some(), "crafts that need the part are not offered");

    let server = server_on(&gamedata);
    let mut c = server.client();
    // What KSP loaded is exactly what is on disk; the definition is what is wrong.
    let result = send_report(&mut c, report(&gamedata));
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.contains("`capacity = lots` is not a number") && result.message.contains("NovaFixture/Parts/cryoTank.cfg"), "{}", result.message);
    assert!(server.process.log_text().contains("capacity = lots"), "it was logged when the directory was read");
    let _ = std::fs::remove_dir_all(gamedata);
}

#[test]
fn a_part_name_defined_twice_is_settled_by_the_file_ksp_loaded() {
    // Stock does this: its kerbals are defined again by each expansion.
    let gamedata = copy_gamedata(&stock_shaped_gamedata(), "twice");
    std::fs::create_dir_all(gamedata.join("ZMod")).unwrap();
    std::fs::write(gamedata.join("ZMod/strut.cfg"), "PART\n{\n\tname = strutCube\n\tmass = 0.002\n}\n").unwrap();
    let catalog = Catalog::from_gamedata(&gamedata).unwrap();
    assert_eq!(catalog.problems(), &[] as &[String]);
    assert_eq!(catalog.part("strutCube").unwrap().dry_mass, 1.0, "the first in path order, until KSP says");
    assert_eq!(catalog.alternatives("strutCube").len(), 1);

    let server = server_on(&gamedata);
    let mut c = server.client();
    // KSP reports one definition per name: here, the other one.
    let mut r = report(&gamedata);
    let first = r.parts.iter().position(|p| p.name == "strutCube" && p.file.starts_with("Squad/")).unwrap();
    r.parts.remove(first);
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);

    // The same check in-process, to see which definition is in use after it.
    let mut catalog = catalog;
    let mut loaded = loaded_parts(&gamedata);
    loaded.remove(first);
    catalog.check_install(&loaded, &[], &Default::default()).unwrap();
    assert_eq!(catalog.part("strutCube").unwrap().dry_mass, 2.0);
    assert_eq!(catalog.alternatives("strutCube")[0].dry_mass, 1.0);

    // A part the server simulates must have one definition: there is no
    // telling which KSP would draw.
    std::fs::write(gamedata.join("ZMod/tank.cfg"), "PART\n{\n\tname = fuelTank\n\tmass = 9\n}\n").unwrap();
    let catalog = Catalog::from_gamedata(&gamedata).unwrap();
    assert_eq!(catalog.problems().len(), 1);
    assert!(catalog.problems()[0].contains("\"fuelTank\" is defined in both Squad/Parts/fuelTanks.cfg and ZMod/tank.cfg"), "{:?}", catalog.problems());
    let _ = std::fs::remove_dir_all(gamedata);
}
