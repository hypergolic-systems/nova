//! Part definitions read by the server from Nova's own files, and what a
//! connected KSP adds to them (proto/nova_control.proto, "What a part is").
//!
//! KSP-free. The directories are fixtures: the server's own
//! (`fixtures/GameData`), one shaped like stock's (`fixtures/stock-shaped`)
//! with the definitions Nova ships for seven stock parts (`data/`) and the
//! attach nodes extracted from a real KSP (`fixtures/extracted`). On those
//! the scripted client flies the craft that `crates/ksp-harness/src/nova.rs`
//! flies in the real game. The format itself is tested in `src/defs.rs`.

mod common;

use std::path::{Path, PathBuf};

use common::{
    close, copy_dir, extracted_definitions, fixture_gamedata, ksp_nodes, loaded_parts, server_args, shipped_definitions,
    stock_catalog, stock_definitions, stock_shaped_gamedata, TestServer,
};
use nova_proto::control as cp;
use nova_scripted_client::client::DT;
use nova_scripted_client::ScriptedClient;
use nova_server::catalog::{Catalog, DecouplerDef, NodeKind, FIXTURE_CONFIGS, FIXTURE_DEFINITIONS, G0, TIER_BAC, TIER_MLI};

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
        atmosphere_depth: 0.0,
    }
}

/// What the mod reports from a KSP that loaded `gamedata`, in outline:
/// its parts with their attach nodes, stock's bodies and the launch pad.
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

fn server_with(gamedata: &Path, definitions: &[PathBuf]) -> TestServer {
    let args = server_args(gamedata, definitions);
    TestServer::start(&args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// A server as the mod starts it on the stock-shaped install, except that
/// the definitions are given by path: Nova's shipped ones, and the
/// extracted attach nodes for the time before KSP reports.
fn stock_server() -> TestServer {
    server_with(&stock_shaped_gamedata(), &stock_definitions())
}

fn rotate(q: &cp::Quatd, v: [f64; 3]) -> [f64; 3] {
    let u = [q.x, q.y, q.z];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|x| 2.0 * x);
    let c = cross(u, t);
    [v[0] + q.w * t[0] + c[0], v[1] + q.w * t[1] + c[1], v[2] + q.w * t[2] + c[2]]
}

fn stack_y(craft: &nova_server::catalog::CraftDef) -> Vec<f64> {
    craft.parts.iter().map(|p| p.placement.org_pos.as_ref().unwrap().y as f64).collect()
}

fn no_warnings(server: &TestServer) {
    let log = server.process.log_text();
    assert!(!log.contains("\"WARN\"") && !log.contains("\"ERROR\""), "{log}");
}

// ---- Reading definitions ---------------------------------------------------

#[test]
fn the_fixture_compiled_into_the_server_is_the_fixture_on_disk() {
    let on_disk = ksp_cfg::read_gamedata(&fixture_gamedata()).unwrap();
    let configs: Vec<(&str, &str)> = on_disk.iter().map(|f| (f.path.as_str(), std::str::from_utf8(&f.bytes).unwrap())).collect();
    assert_eq!(configs, FIXTURE_CONFIGS.to_vec(), "FIXTURE_CONFIGS in catalog.rs lists every .cfg of fixtures/GameData");
    for f in &on_disk {
        assert_eq!(f.parsed.diagnostics, vec![], "{}", f.path);
    }
    let definitions = nova_server::defs::read_dir(&fixture_gamedata().join("Nova/Data"), "Nova/Data").unwrap();
    let files: Vec<(&str, &str)> = definitions.iter().map(|f| (f.path.as_str(), f.text.as_str())).collect();
    assert_eq!(files, FIXTURE_DEFINITIONS.to_vec(), "FIXTURE_DEFINITIONS in catalog.rs lists every .toml of fixtures/GameData/Nova/Data");

    // Given the GameData alone, the server finds the definitions where an
    // install keeps them: GameData/Nova/Data.
    let read = Catalog::from_dirs(Some(&fixture_gamedata()), &[fixture_gamedata().join("Nova/Data")]);
    let builtin = Catalog::builtin();
    assert_eq!((read.problems(), read.warnings()), (&[] as &[String], &[] as &[String]));
    assert_eq!(read.parts().collect::<Vec<_>>(), builtin.parts().collect::<Vec<_>>());
    assert_eq!(read.resources().collect::<Vec<_>>(), builtin.resources().collect::<Vec<_>>());
    assert_eq!(read.crafts().collect::<Vec<_>>(), builtin.crafts().collect::<Vec<_>>());
    let server = TestServer::start(&["--gamedata", fixture_gamedata().to_str().unwrap()]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.launch("two-stage").unwrap();
    assert!(server.process.log_text().contains("10 parts simulated (0 stand-ins), 5 resources, 4 crafts"), "{}", server.process.log_text());
    no_warnings(&server);
}

#[test]
fn the_fixture_parts_are_what_their_definition_files_say() {
    let c = Catalog::builtin();
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]));
    assert_eq!(c.parts().count(), 10);
    assert!(c.parts().all(|p| !p.stand_in && p.file == format!("Nova/Data/Parts/{}.toml", p.name)));
    let part = |name: &str| c.part(name).unwrap();

    // The title is the one thing taken from KSP's PART config.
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

    // No KSP has these parts, so nobody knows their attach nodes: the
    // fixture crafts are not placed, and that is all they lack.
    assert!(c.parts().all(|p| p.attach_nodes.is_empty() && p.surface_node.is_none()));
    let crafts: Vec<&str> = c.crafts().map(|c| c.name.as_str()).collect();
    assert_eq!(crafts, vec!["drop-tanks", "power-sat", "probe", "two-stage"], "the slice needs stock's parts");
}

#[test]
fn the_stock_stand_in_files_define_the_seven_parts_of_the_slice() {
    // What Nova ships, by itself: sound, and every part of it marked.
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    assert_eq!((shipped.problems(), shipped.warnings()), (&[] as &[String], &[] as &[String]));
    let mut names: Vec<&str> = shipped.parts().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    let mut expected = SLICE_PARTS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected);
    assert!(shipped.parts().all(|p| p.stand_in), "every stock part is a stand-in, and says so");
    assert!(shipped.parts().all(|p| p.title == p.name && p.attach_nodes.is_empty()), "with no KSP side there is no title and no node");
    assert!(shipped.crafts().next().is_none(), "and so no craft can be stacked");
    assert_eq!(shipped.resources().map(|r| (r.name.as_str(), r.density, r.boiloff_per_second)).collect::<Vec<_>>(), vec![("LiquidFuel", DENSITY, 0.0), ("Oxidizer", DENSITY, 0.0)]);

    // On an install shaped like stock's, with the extracted attach nodes.
    let c = stock_catalog();
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]));
    assert_eq!(c.parts().count(), 7, "the strut has a PART config and no definition: it is not simulated");
    assert!(c.part("strutCube").is_none());
    let part = |name: &str| c.part(name).unwrap();

    let dry: Vec<f64> = SLICE_PARTS.iter().map(|n| part(n).dry_mass).collect();
    assert_eq!(dry, vec![100.0, 10.0, 62.5, 500.0, 40.0, 250.0, 1500.0]);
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
    assert_eq!(part("Decoupler.1").decoupler, Some(DecouplerDef { ejection_impulse: 1000.0 }));
    assert!(c.resource("ElectricCharge").is_none(), "stock's charge is a battery, not a fluid");

    // Titles are KSP's: stock's localisation tags, resolved from its dictionary.
    assert_eq!(part("fuelTank").title, "FL-T400 Fuel Tank");
    assert_eq!(part("liquidEngine3.v2").title, "LV-909 \"Terrier\" Liquid Fuel Engine");
    // The definition file is named below its directory.
    assert!(part("fuelTank").file.ends_with("data/Parts/Stock/fuelTank.toml"), "{}", part("fuelTank").file);

    // Attach nodes are KSP's, here as extracted. The OKTO lists its bottom
    // node first: that is index 0 in KSP too.
    assert_eq!(core.node("bottom").unwrap().0, 0);
    assert_eq!(core.node("top").unwrap().0, 1);
    assert!(c.parts().all(|p| p.attach_nodes.iter().all(|n| n.kind != NodeKind::Surface)));

    // The slice craft, stacked by those nodes as the editor would.
    assert_eq!(c.crafts().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["slice"]);
    let slice = c.craft("slice").unwrap();
    assert_eq!(slice.parts.iter().map(|p| p.part.as_str()).collect::<Vec<_>>(), SLICE_PARTS.to_vec());
    for (p, y) in slice.parts.iter().zip(STACK_Y) {
        let pos = p.placement.org_pos.as_ref().unwrap();
        assert!(close(pos.y as f64, y, 1e-6) && pos.x == 0.0 && pos.z == 0.0, "{}: {pos:?}", p.part);
    }
    assert!(close(slice.root_height, ROOT_HEIGHT, 1e-6), "{}", slice.root_height);
    let nodes: Vec<(i32, i32)> =
        slice.parts[1..].iter().map(|p| p.placement.attachment.as_ref().map(|a| (a.parent_node_index, a.child_node_index)).unwrap()).collect();
    assert_eq!(nodes, vec![(0, 0), (1, 0), (1, 0), (1, 0), (1, 0), (1, 0)]);
    assert_eq!(slice.parts.iter().map(|p| p.stage).collect::<Vec<_>>(), vec![None, None, None, Some(2), Some(1), None, Some(0)]);
}

#[test]
fn a_real_ksp_install_has_every_part_the_shipped_definitions_name() {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if !dir.is_dir() {
        eprintln!("no KSP install at {}: skipped", dir.display());
        return;
    }
    let began = std::time::Instant::now();
    let c = Catalog::from_dirs(Some(&dir), &stock_definitions());
    println!("{} parts, {} resources, {} crafts in {:?}", c.parts().count(), c.resources().count(), c.crafts().count(), began.elapsed());
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]), "every definition names a part stock's configs define");
    // The real configs give the titles the stock-shaped fixture was written
    // with, and nothing else is taken from them: the two catalogues are the
    // same seven parts.
    let shaped = stock_catalog();
    assert_eq!(c.parts().collect::<Vec<_>>(), shaped.parts().collect::<Vec<_>>());
    assert_eq!(c.craft("slice").unwrap(), shaped.craft("slice").unwrap());
    assert!(c.parts().all(|p| !p.title.is_empty() && !p.title.starts_with('#')), "stock's dictionary has every stock title");
}

// ---- Flying on definitions read from disk ----------------------------------

#[test]
fn a_craft_of_parts_from_definition_files_is_launched_placed_and_flown_to_exact_depletion() {
    let gamedata = stock_shaped_gamedata();
    let server = stock_server();
    let mut c = server.client();
    assert_eq!(c.scene, cp::Scene::MainMenu, "a server with no game is at the main menu");
    let checked = send_report(&mut c, report(&gamedata));
    assert_eq!(checked.status, cp::Status::Ok as i32, "{}", checked.message);
    c.new_game().unwrap();

    // Only what the definitions it was given can build.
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

    // Stage: the directive carries the decoupler's impulse, from its
    // definition; the spent stage keeps the poses its parts were launched with.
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
    no_warnings(&server);
}

#[test]
fn a_quickload_mid_burn_states_thrust_and_mass_in_the_reconcile_itself() {
    let gamedata = stock_shaped_gamedata();
    let server = stock_server();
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

// ---- What KSP reports --------------------------------------------------------

#[test]
fn a_report_is_answered_with_the_parts_the_server_simulates() {
    let gamedata = stock_shaped_gamedata();
    let server = stock_server();
    let mut c = server.client();
    // KSP holds parts no definition names (the strut; its kerbals): they
    // are simply not simulated.
    let mut r = report(&gamedata);
    r.parts.push(cp::LoadedPart { name: "kerbalEVAVintage".into(), ..Default::default() });
    let reported = r.parts.len();
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let install = result.install.unwrap();
    assert_eq!((install.warnings, install.problems), (Vec::<String>::new(), Vec::<String>::new()));
    let mut names: Vec<&str> = install.parts.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    let mut expected = SLICE_PARTS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected, "the seven defined parts, and not the strut");
    let by_name = |n: &str| install.parts.iter().find(|p| p.name == n).unwrap();
    assert!(by_name("probeCoreOcto.v2").command && !by_name("fuelTank").command);
    assert_eq!(by_name("liquidEngine2.v2").thrust_transform, "thrustTransform");
    assert_eq!(by_name("fuelTank").thrust_transform, "");
    let log = server.process.log_text();
    assert!(log.contains(&format!("KSP reported {reported} parts with their attach nodes: 7 simulated")), "{log}");
    assert!(log.contains("(7 stand-ins, 0 not in use), 1 crafts; 3 bodies from KSP"), "{log}");
    no_warnings(&server);
}

#[test]
fn a_definition_naming_a_part_ksp_did_not_load_is_a_warning_naming_the_part_and_the_file_and_games_proceed() {
    let gamedata = stock_shaped_gamedata();
    let server = stock_server();
    let mut c = server.client();

    // KSP did not load the FL-T400: a pruned install, a part pack removed.
    let mut r = report(&gamedata);
    r.parts.retain(|p| p.name != "fuelTank");
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Ok as i32, "not a refusal: {}", result.message);
    let install = result.install.unwrap();
    assert_eq!(install.problems, Vec::<String>::new());
    assert_eq!(install.warnings.len(), 1, "{:?}", install.warnings);
    let warning = &install.warnings[0];
    assert!(warning.contains("data/Parts/Stock/fuelTank.toml: defines part \"fuelTank\", which KSP did not load; the definition is not used"), "{warning}");
    assert_eq!(install.parts.len(), 6);
    assert!(install.parts.iter().all(|p| p.name != "fuelTank"), "the part is not handed over as simulated");
    let log = server.process.log_text();
    let warned: Vec<&str> = log.lines().filter(|l| l.contains("\"WARN\"")).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("fuelTank.toml") && warned[0].contains("fuelTank") && !log.contains("\"ERROR\""), "{}", warned[0]);

    // Games proceed; what needs the part is not on offer.
    c.new_game().unwrap();
    assert_eq!(launch(&mut c, "slice").status, cp::Status::UnknownTarget as i32);

    // A KSP that has it: the warning is gone and the craft is back.
    let result = send_report(&mut c, report(&gamedata));
    assert_eq!(result.install.unwrap().warnings, Vec::<String>::new());
    c.launch("slice").unwrap();
}

#[test]
fn before_ksp_reports_the_part_configs_the_server_read_say_which_parts_exist() {
    // A definition for a part no PART config under GameData defines.
    let definitions = copy_dir(&shipped_definitions(), "ghost");
    std::fs::write(definitions.join("Parts/ghost.toml"), "part = \"ghostPart\"\ndry_mass_kg = 1\n").unwrap();
    // And one that names a part by its config name, not by KSP's.
    std::fs::write(definitions.join("Parts/underscore.toml"), "part = \"Decoupler_1\"\ndry_mass_kg = 1\n").unwrap();
    let dirs = [definitions.clone(), extracted_definitions()];
    let c = Catalog::from_dirs(Some(&stock_shaped_gamedata()), &dirs);
    assert_eq!(c.problems(), &[] as &[String], "a missing part is not a wrong file");
    assert_eq!(c.warnings().len(), 2, "{:?}", c.warnings());
    assert!(c.warnings()[0].ends_with("Parts/ghost.toml: defines part \"ghostPart\", which no PART config defines; the definition is not used"), "{}", c.warnings()[0]);
    assert!(c.warnings()[1].contains("Parts/underscore.toml: defines part \"Decoupler_1\", which no PART config defines (KSP's name for it is \"Decoupler.1\")"), "{}", c.warnings()[1]);
    assert!(c.part("ghostPart").is_none() && c.part("Decoupler_1").is_none());
    assert_eq!(c.parts().count(), 7, "the rest are in use");
    assert!(c.craft("slice").is_some());

    // With no PART configs at all there is nothing to check against.
    let c = Catalog::from_dirs(None, &dirs);
    assert_eq!(c.warnings(), &[] as &[String]);
    assert!(c.part("ghostPart").is_some());

    // KSP's report then settles it, whatever the configs said: it is what
    // KSP loaded that exists.
    let mut c = Catalog::from_dirs(Some(&stock_shaped_gamedata()), &dirs);
    let mut loaded = loaded_parts(&stock_shaped_gamedata());
    loaded.push(cp::LoadedPart { name: "ghostPart".into(), ..Default::default() });
    c.accept_report(&loaded, &[], &Default::default()).unwrap();
    assert!(c.reported());
    assert_eq!(c.warnings().len(), 1, "{:?}", c.warnings());
    assert!(c.warnings()[0].contains("\"Decoupler_1\", which KSP did not load (KSP's name for it is \"Decoupler.1\")"));
    let ghost = c.part("ghostPart").unwrap();
    assert_eq!(ghost.title, "ghostPart", "a part with no config the server read is called by its name");

    // In --dev no report is coming, so the server says it at start.
    let args = server_args(&stock_shaped_gamedata(), &dirs);
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    args.extend(["--dev", "--control-port", "0", "--topics-port", "0"]);
    let server = TestServer::start(&args);
    let mut client = server.client();
    client.new_game().unwrap();
    client.launch("slice").unwrap();
    let log = server.process.log_text();
    assert_eq!(log.lines().filter(|l| l.contains("\"WARN\"") && l.contains("which no PART config defines")).count(), 2, "{log}");
    drop(server);
    let _ = std::fs::remove_dir_all(definitions);
}

// ---- Attach nodes: KSP's, reported or extracted -------------------------------

#[test]
fn attach_nodes_come_from_the_extracted_file_until_ksp_reports_and_from_ksp_after() {
    let gamedata = stock_shaped_gamedata();
    let nodes = ksp_nodes();

    // No KSP: the extracted file.
    let mut catalog = stock_catalog();
    assert!(!catalog.reported());
    for name in SLICE_PARTS {
        let part = catalog.part(name).unwrap();
        assert_eq!(part.attach_nodes, nodes[name].nodes, "{name}");
        assert_eq!(part.surface_node, nodes[name].surface, "{name}");
        assert_eq!(part.variant_nodes, nodes[name].variants, "{name}");
        assert!(part.node("top").is_some() && part.node("bottom").is_some(), "{name}");
    }
    let offline = catalog.craft("slice").unwrap().clone();

    // Without the extracted file and without KSP nobody knows the nodes:
    // the parts are simulated, and the craft that needs stacking is not offered.
    let bare = Catalog::from_dirs(Some(&gamedata), &[shipped_definitions()]);
    assert_eq!(bare.parts().count(), 7);
    assert!(bare.parts().all(|p| p.attach_nodes.is_empty()) && bare.craft("slice").is_none());

    // KSP reports the same prefabs: the same parts, the same craft, to the bit.
    let loaded = loaded_parts(&gamedata);
    catalog.accept_report(&loaded, &[], &Default::default()).unwrap();
    assert!(catalog.reported());
    assert_eq!(catalog.craft("slice").unwrap(), &offline, "extracted and reported nodes are the same numbers");
    let mut bare = bare;
    bare.accept_report(&loaded, &[], &Default::default()).unwrap();
    assert_eq!(bare.craft("slice").unwrap(), &offline, "a server with no extracted file gets everything from the report");

    // KSP reports something else: it is KSP's prefab that parts are built
    // from, so the report wins over the file. The FL-T400's bottom node is
    // half a metre lower, and one variant of it moves the top node.
    let mut moved = loaded.clone();
    let tank = moved.iter_mut().find(|p| p.name == "fuelTank").unwrap();
    let bottom = tank.attach_nodes.iter_mut().find(|n| n.id == "bottom").unwrap();
    bottom.position.as_mut().unwrap().y -= 0.5;
    let mut tall = tank.attach_nodes.clone();
    tall.iter_mut().find(|n| n.id == "top").unwrap().position.as_mut().unwrap().y += 1.0;
    tank.variants.push(cp::VariantNodes { variant: "Tall".into(), attach_nodes: tall });
    tank.surface_node = Some(cp::AttachNode { id: "ignored".into(), kind: 0, position: Some(cp::Vec3d { x: 0.625, y: 0.0, z: 0.0 }), orientation: Some(cp::Vec3d { x: 1.0, y: 0.0, z: 0.0 }), size: 1 });
    catalog.accept_report(&moved, &[], &Default::default()).unwrap();
    let (before, after) = (stack_y(&offline), stack_y(catalog.craft("slice").unwrap()));
    assert_eq!(before[..6], after[..6], "down to the tank nothing moved");
    assert!(close(after[6], before[6] - 0.5, 1e-6), "the engine hangs from the node KSP reported: {} vs {}", after[6], before[6]);
    assert!(close(catalog.craft("slice").unwrap().root_height, offline.root_height + 0.5, 1e-6));
    let tank = catalog.part("fuelTank").unwrap();
    let (base_top, tall_top) = (tank.node("top").unwrap().1.position[1], tank.variant_nodes["Tall"][tank.node("top").unwrap().0].position[1]);
    assert!(close(tall_top, base_top + 1.0, 1e-6), "per-variant nodes are kept beside the prefab's");
    let surface = tank.surface_node.as_ref().unwrap();
    assert_eq!((surface.id.as_str(), surface.kind, surface.position), ("srfAttach", NodeKind::Surface, [0.625, 0.0, 0.0]));

    // KSP reports a part with no nodes: then it has none, whatever the file says.
    let mut none = loaded.clone();
    none.iter_mut().find(|p| p.name == "Decoupler.1").unwrap().attach_nodes.clear();
    catalog.accept_report(&none, &[], &Default::default()).unwrap();
    assert!(catalog.part("Decoupler.1").unwrap().attach_nodes.is_empty());
    assert!(catalog.craft("slice").is_none(), "a craft that cannot be stacked is not offered");

    // The same through the protocol: the Reconcile carries poses from the
    // nodes the client reported.
    let server = stock_server();
    let mut c = server.client();
    let mut r = report(&gamedata);
    r.parts = moved;
    assert_eq!(send_report(&mut c, r).status, cp::Status::Ok as i32);
    c.new_game().unwrap();
    c.launch("slice").unwrap();
    let structure = c.reconciles.last().unwrap().vessels[0].definition.as_ref().unwrap().structure.as_ref().unwrap().clone();
    assert!(close(structure.parts[6].org_pos.as_ref().unwrap().y as f64, STACK_Y[6] - 0.5, 1e-6));
    no_warnings(&server);
}

/// A spoiled report, the status it is answered with, and something its
/// refusal must say.
type Spoil = (&'static str, Box<dyn Fn(&mut cp::ReportInstall)>, cp::Status, &'static str);

#[test]
fn a_report_that_cannot_be_used_refuses_the_game_until_one_can() {
    let gamedata = stock_shaped_gamedata();
    let server = stock_server();
    let mut c = server.client();
    let tank = |r: &mut cp::ReportInstall| r.parts.iter().position(|p| p.name == "fuelTank").unwrap();

    let spoiled: Vec<Spoil> = vec![
        (
            "a node at NaN",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].attach_nodes[0].position.as_mut().unwrap().x = f64::NAN;
            }),
            cp::Status::Refused,
            "KSP reported part \"fuelTank\" with attach node \"top\" without a finite position and orientation",
        ),
        (
            "a node of no kind",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].attach_nodes[0].kind = 0;
            }),
            cp::Status::Refused,
            "KSP reported part \"fuelTank\" with attach node \"top\" of no known kind",
        ),
        (
            "a variant with other nodes than the part's",
            Box::new(move |r| {
                let i = tank(r);
                r.parts[i].variants.push(cp::VariantNodes { variant: "Odd".into(), attach_nodes: vec![] });
            }),
            cp::Status::Refused,
            "KSP reported part \"fuelTank\" with variant \"Odd\" that does not have the part's own nodes",
        ),
        ("a launch site on no body", Box::new(|r| r.launch_sites[0].body = 9), cp::Status::Refused, "launch site \"LaunchPad\" is on unknown body 9"),
        ("a launch site at NaN", Box::new(|r| r.launch_sites[0].latitude = f64::NAN), cp::Status::Refused, "launch site \"LaunchPad\" has a coordinate that is not a number"),
        ("no bodies", Box::new(|r| r.bodies.clear()), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("two roots", Box::new(|r| r.bodies[1].parent = -1), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("a body that orbits itself", Box::new(|r| r.bodies[2].parent = 2), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("a cycle of bodies", Box::new(|r| r.bodies[1].parent = 2), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("a gap in the body indices", Box::new(|r| r.bodies[2].index = 7), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("a body without mass", Box::new(|r| r.bodies[1].mu = 0.0), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("an open orbit", Box::new(|r| r.bodies[1].orbit.as_mut().unwrap().eccentricity = 1.5), cp::Status::InvalidArgument, "KSP's body table is not usable"),
        ("a NaN radius", Box::new(|r| r.bodies[1].radius = f64::NAN), cp::Status::InvalidArgument, "KSP's body table is not usable"),
    ];
    for (what, spoil, status, expect) in &spoiled {
        let mut r = report(&gamedata);
        spoil(&mut r);
        let result = send_report(&mut c, r);
        assert_eq!(result.status, *status as i32, "{what}: {}", result.message);
        assert!(result.message.starts_with("KSP's report is not usable: ") && result.message.contains(expect), "{what}: {}", result.message);
        let install = result.install.unwrap();
        assert_eq!(install.problems.len(), 1, "{what}: {:?}", install.problems);
        assert!(install.parts.is_empty(), "{what}: no part is handed over");

        // No game starts on it, and the refusal says why.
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
    assert!(server.process.log_text().matches("\"ERROR\"").count() >= spoiled.len(), "each is in the server log");

    // A report that can be used clears it.
    assert_eq!(send_report(&mut c, report(&gamedata)).status, cp::Status::Ok as i32);
    c.new_game().unwrap();
    let v = c.launch("slice").unwrap();
    c.run_for(0.2).unwrap();
    assert_eq!(c.vessels[&v].parts.len(), 7);

    // And nothing can be re-reported under a vessel built from the definitions.
    let result = send_report(&mut c, report(&gamedata));
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.contains("while the world holds vessels"));
    c.run_for(0.2).unwrap();
}

#[test]
fn nothing_is_compared_file_by_file_a_server_on_other_definitions_simply_simulates_what_both_have() {
    // Started on the fixture compiled in, as with no directories: a real
    // KSP has none of its parts. Ten definitions are out of use; nothing
    // is refused.
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let result = send_report(&mut c, report(&stock_shaped_gamedata()));
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let install = result.install.unwrap();
    assert_eq!((install.parts.len(), install.warnings.len(), install.problems.len()), (0, 10, 0), "{:?}", install.warnings);
    assert!(install.warnings.iter().all(|w| w.starts_with("Nova/Data/Parts/") && w.contains("which KSP did not load")));
    c.new_game().unwrap();
    assert_eq!(launch(&mut c, "two-stage").status, cp::Status::UnknownTarget as i32);

    // The config files under GameData can change after either side read
    // them, or be other files altogether: only the part names KSP reports
    // matter. Here the server read no PART config at all.
    let server = TestServer::start(&["--definitions", shipped_definitions().to_str().unwrap()]);
    let mut c = server.client();
    let result = send_report(&mut c, report(&stock_shaped_gamedata()));
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    assert_eq!(result.install.unwrap().parts.len(), 7);
    c.new_game().unwrap();
    c.launch("slice").unwrap();
    no_warnings(&server);
}

#[test]
fn directories_that_cannot_be_read_are_problems_and_no_game_starts() {
    for args in [
        vec!["--gamedata", "/nonexistent/GameData"],
        vec!["--definitions", "/nonexistent/Nova/Data"],
    ] {
        let server = TestServer::start(&args);
        let mut c = server.client();
        // Refused from the start, report or no report.
        let refused = c.command(cp::command::Op::NewGame(cp::NewGame::default())).unwrap();
        assert_eq!(refused.status, cp::Status::Refused as i32, "{args:?}");
        assert!(refused.message.contains("cannot read") && refused.message.contains("/nonexistent/"), "{}", refused.message);
        let result = send_report(&mut c, report(&stock_shaped_gamedata()));
        assert_eq!(result.status, cp::Status::Refused as i32);
        assert!(result.message.contains("are wrong: cannot read"), "{}", result.message);
        assert!(!result.install.unwrap().problems.is_empty());
        assert!(server.process.log_text().contains("cannot read"));
    }
}

#[test]
fn a_broken_definition_file_refuses_the_game_and_names_the_file_line_and_column() {
    let gamedata = copy_dir(&fixture_gamedata(), "broken");
    let path = gamedata.join("Nova/Data/Parts/cryoTank.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("capacity_l = 2000"));
    std::fs::write(&path, text.replace("capacity_l = 2000", "capacity_l = -2000")).unwrap();
    std::fs::write(gamedata.join("Nova/Data/Parts/rtg.toml"), "part = \"rtg\"\ndry_mass_kg = 80\n[generator]\npower_watts = 40\n").unwrap();
    let c = Catalog::from_dirs(Some(&gamedata), &[gamedata.join("Nova/Data")]);
    assert_eq!(
        c.problems(),
        &[
            "Nova/Data/Parts/cryoTank.toml:7:14: `capacity_l = -2000` is not a number of at least 0".to_string(),
            "Nova/Data/Parts/rtg.toml:4:1: unknown field `power_watts`, expected `power_w`".to_string(),
        ]
    );
    assert!(c.part("cryoTank").is_none() && c.part("rtg").is_none(), "a wrong definition is not used");
    assert!(c.craft("two-stage").is_none() && c.craft("probe").is_some(), "crafts that need the part are not offered");

    let server = TestServer::start(&["--gamedata", gamedata.to_str().unwrap()]);
    let mut c = server.client();
    assert!(server.process.log_text().contains("capacity_l = -2000"), "it was logged when the directory was read");
    // No game starts, from the start: with a KSP or without.
    let refused = c.command(cp::command::Op::NewGame(cp::NewGame::default())).unwrap();
    assert_eq!(refused.status, cp::Status::Refused as i32);
    assert!(refused.message.contains("Nova/Data/Parts/cryoTank.toml:7:14: `capacity_l = -2000`") && refused.message.contains("rtg.toml:4:1"), "{}", refused.message);
    // What KSP loaded is beside the point; the definition is what is wrong.
    let mut r = report(&gamedata);
    r.parts.push(cp::LoadedPart { name: "cryoTank".into(), ..Default::default() });
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.starts_with("Nova's definitions (") && result.message.contains("cryoTank.toml:7:14"), "{}", result.message);
    assert_eq!(result.install.unwrap().problems.len(), 2);
    assert_eq!(launch(&mut c, "probe").status, cp::Status::Refused as i32);
    let _ = std::fs::remove_dir_all(gamedata);
}
