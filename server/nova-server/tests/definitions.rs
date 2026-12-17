//! Part definitions read by the server from Nova's own files, and what a
//! connected KSP adds to them (proto/nova_control.proto, "What a part is").
//!
//! KSP-free. The directories are fixtures: the server's own
//! (`fixtures/GameData`), one shaped like stock's (`fixtures/stock-shaped`:
//! seven parts) with the definitions Nova ships for those seven (`data/`,
//! which defines every part that has a design) and the
//! attach nodes extracted from a real KSP (`fixtures/extracted`). On those
//! the scripted client flies the craft that `tools/ksp-harness/src/nova.rs`
//! flies in the real game. The format itself is tested in `src/defs.rs`.

mod common;

use std::path::{Path, PathBuf};

use common::{
    close, copy_dir, extracted_definitions, fixture_gamedata, ksp_nodes, loaded_parts, server_args, shipped_definitions,
    payload_catalog, slice_definitions, stock_catalog, stock_definitions, stock_shaped_gamedata, TestServer, SLICE_PARTS,
};
use nova_proto::control as cp;
use nova_scripted_client::client::DT;
use nova_scripted_client::ScriptedClient;
use nova_server::catalog::{Catalog, DecouplerDef, NodeKind, FIXTURE_CONFIGS, FIXTURE_DEFINITIONS, G0, TIER_BAC, TIER_MLI};
use nova_server::defs;

const BOOSTER_THRUST: f64 = 215_000.0;
const BOOSTER_ISP: f64 = 315.0;
/// kg per litre.
const RP1: f64 = 0.8;
const LOX: f64 = 1.2;
const METHANE: f64 = 0.42;
/// The FL-T400's default loadout, litres: kerosene and oxygen at the
/// LV-T45's 2:3.
const BOOSTER_RP1: f64 = 800.0;
const BOOSTER_LOX: f64 = 1200.0;
/// The slice craft's FL-T100, litres: methane and oxygen at the LV-909's 4:5.
const UPPER_METHANE: f64 = 220.0;
const UPPER_LOX: f64 = 275.0;
/// Fraction of a tank's capacity that boils off a second under plain
/// insulation: a hundredth a day for oxygen, half that for methane.
const LOX_BOILOFF: f64 = 0.01 / 86_400.0;
const METHANE_BOILOFF: f64 = 0.005 / 86_400.0;
const SLICE_DRY: f64 = 100.0 + 10.0 + 62.5 + 500.0 + 40.0 + 250.0 + 1500.0;

/// Kilograms a second the slice craft loses to boil-off while every
/// cryogenic tank on it has something in it.
fn slice_boiloff(booster_lox: bool) -> f64 {
    let booster = if booster_lox { BOOSTER_LOX * LOX_BOILOFF * LOX } else { 0.0 };
    booster + UPPER_LOX * LOX_BOILOFF * LOX + UPPER_METHANE * METHANE_BOILOFF * METHANE
}
const PAD_ALTITUDE: f64 = 72.5;
/// The slice craft's root above its lowest attach node, plus the clearance.
const ROOT_HEIGHT: f64 = 5.4663068 + 0.15;
/// Rest positions down the stack (KSP's Y), from the parts' attach nodes.
const STACK_Y: [f64; 7] = [0.0, -0.2870818, -0.6995818, -1.0120818, -1.8920818, -2.9238068, -3.8363068];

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

/// The stock-shaped install has no model files: each of its parts has no
/// shape for the air, a warning each, and the game goes on (plan Review
/// Focus 1). Every other warning is one these tests are about.
fn shapeless(warning: &str) -> bool {
    warning.contains("has no shape for the air")
}

/// The warnings that are not [`shapeless`] ones.
fn definition_warnings(warnings: &[String]) -> Vec<String> {
    warnings.iter().filter(|w| !shapeless(w)).cloned().collect()
}

fn no_warnings(server: &TestServer) {
    let log = server.process.log_text();
    let wrong: Vec<&str> = log.lines().filter(|l| (l.contains("\"WARN\"") && !shapeless(l)) || l.contains("\"ERROR\"")).collect();
    assert!(wrong.is_empty(), "{log}");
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
    let simulated = format!("{} parts simulated (0 stand-ins), 6 resources, 5 crafts", FIXTURE_CONFIGS.len());
    assert!(server.process.log_text().contains(&simulated), "{}", server.process.log_text());
    no_warnings(&server);
}

#[test]
fn the_fixture_parts_are_what_their_definition_files_say() {
    let c = Catalog::builtin();
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]));
    assert_eq!(c.parts().count(), FIXTURE_CONFIGS.len(), "every fixture part with a config has a definition");
    assert!(c.parts().all(|p| !p.stand_in && p.file == format!("Nova/Data/Parts/{}.toml", p.name)));
    let part = |name: &str| c.part(name).unwrap();

    // The title is the one thing taken from KSP's PART config.
    let core = part("probeCore");
    assert_eq!((core.title.as_str(), core.dry_mass, core.battery, core.load_watts, core.command), ("OKTO Probe Core", 100.0, Some(18_000.0), 30.0, true));
    assert_eq!(part("rtg").generator_watts, 40.0);
    assert_eq!(part("solarPanel").solar.as_ref().map(|s| s.watts), Some(60.0));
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
    assert_eq!(part("decoupler").decoupler, Some(DecouplerDef { ejection_impulse: 500.0, explosive_node: nova_server::catalog::ExplosiveNode::Stack("top") }));
    assert!(part("boosterTank").decoupler.is_none() && !part("boosterTank").command);

    let hydrogen = c.resource("Liquid Hydrogen").unwrap();
    assert_eq!((hydrogen.density, hydrogen.boiloff_per_second), (0.07, 5.0e-6));
    assert_eq!(c.resource("Electric Charge").unwrap().density, 0.0);
    assert_eq!(c.resources().count(), 6);
    assert_eq!(c.resources().filter(|r| !r.fluid).map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["Electric Charge", "Solid Propellant"]);

    // A solid motor, whose tank holds only its grain; and a tank volume
    // with room to spare beyond its default loadout.
    let solid = part("solidBooster");
    assert!(solid.engine.as_ref().is_some_and(|e| e.solid && e.chemistry == "srb"));
    assert_eq!(solid.tank_volume.as_ref().and_then(|v| v.holds.clone()), Some(vec!["Solid Propellant".to_string()]));
    assert!(!part("boosterEngine").engine.as_ref().unwrap().solid);
    let service = part("serviceTank");
    assert_eq!((service.tank_volume.as_ref().map(|v| v.volume), nova_server::defs::tank_footprint(&service.tanks)), (Some(400.0), 300.0));

    // No KSP has these parts, so nobody knows their attach nodes: the
    // fixture crafts are not placed, and that is all they lack.
    assert!(c.parts().all(|p| p.attach_nodes.is_empty() && p.surface_node.is_none()));
    let crafts: Vec<&str> = c.crafts().map(|c| c.name.as_str()).collect();
    assert_eq!(crafts, vec!["drop-tanks", "power-sat", "probe", "solid-boosters", "two-stage"], "the slice needs stock's parts");
}

#[test]
fn everything_nova_ships_reads_strictly_and_every_reference_in_it_resolves() {
    // What Nova ships, by itself: sound. A file that is wrong in any way
    // (an unknown key, a resource or propellant nobody defines, a tank that
    // overflows its volume) is a problem, and there are none.
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    assert_eq!((shipped.problems(), shipped.warnings()), (&[] as &[String], &[] as &[String]));
    assert!(shipped.parts().all(|p| !p.stand_in), "these are Nova's design, not stand-ins");
    assert!(shipped.parts().all(|p| p.title == p.name), "with no KSP side there is no title");
    assert!(shipped.parts().all(|p| p.attach_nodes.is_empty() == p.shape.is_none()), "and no node but a procedural part's own");
    assert!(shipped.crafts().next().is_none(), "and so no craft can be stacked");

    // The old design's registry, with its densities; boil-off a day.
    let resources: Vec<(&str, &str, f64, f64)> =
        shipped.resources().map(|r| (r.name.as_str(), r.abbreviation.as_str(), r.density, r.boiloff_per_second * 86_400.0)).collect();
    let expected = [
        ("Electric Charge", "EC", 0.0, 0.0),
        ("Heat", "Heat", 0.0, 0.0),
        ("Hydrazine", "N2H4", 1.0, 0.0),
        ("Liquid Hydrogen", "LH2", 0.07, 0.03),
        ("Liquid Oxygen", "LOX", 1.2, 0.01),
        ("Methane", "CH4", 0.42, 0.005),
        ("NTO", "NTO", 1.45, 0.0),
        ("RP-1", "RP-1", 0.8, 0.0),
        ("Solid Propellant", "APCP", 1.8, 0.0),
        ("Xenon", "Xe", 2.0, 0.0),
    ];
    assert_eq!(resources.len(), expected.len());
    for (got, want) in resources.iter().zip(expected) {
        assert_eq!((got.0, got.1, got.2), (want.0, want.1, want.2));
        assert!(close(got.3, want.3, 1e-15), "{}: {} a day", got.0, got.3);
    }

    // One file per part, in the directory of where the part comes from.
    let stock = shipped.parts().filter(|p| p.file.contains("/Parts/Stock/")).count();
    let restock = shipped.parts().filter(|p| p.file.contains("/Parts/Restock/")).count();
    let nova = shipped.parts().filter(|p| p.file.contains("/Parts/Nova/")).count();
    assert_eq!((stock, restock, nova, shipped.parts().count()), (146, 77, 3, 226));
    for p in shipped.parts() {
        assert!(p.file.ends_with(&format!("/{}.toml", p.name)), "{} is in {}", p.name, p.file);
        assert_eq!(p.name.starts_with("restock-"), p.file.contains("/Parts/Restock/"), "{}", p.file);
        // What a part declares that is not simulated is one of the kinds
        // the format lists: nothing is carried unseen.
        for kind in p.inert.keys() {
            assert!(defs::INERT_COMPONENTS.contains(&kind.as_str()) || kind == "solar", "{}: {kind}", p.name);
        }
        for path in p.unused.keys() {
            assert!(defs::UNUSED_ATTRIBUTES.contains(&path.as_str()) || path.starts_with("rtg."), "{}: {path}", p.name);
        }
        // A tank volume holds its default loadout exactly: the old design
        // gave every tank volume's tanks as its whole volume.
        if let Some(volume) = &p.tank_volume {
            let held: f64 = p.tanks.iter().map(|t| t.capacity).sum();
            assert!(close(held, volume.volume, 1e-9) && volume.max_rate > 0.0, "{}: {held} of {}", p.name, volume.volume);
        }
        assert_eq!(p.tank_volume.is_some(), !p.tanks.is_empty(), "{}", p.name);
        // An engine burns what the resources define, by mass.
        if let Some(engine) = &p.engine {
            assert!(engine.max_mass_flow() > 0.0 && engine.propellants.iter().all(|x| x.density > 0.0), "{}", p.name);
        }
    }

    // What is simulated of them today, and what is carried inert.
    let with = |f: &dyn Fn(&nova_server::catalog::PartDef) -> bool| shipped.parts().filter(|p| f(p)).count();
    assert_eq!(with(&|p| p.engine.is_some()), 42);
    assert_eq!(with(&|p| !p.tanks.is_empty()), 85);
    assert_eq!(with(&|p| p.battery.is_some()), 33);
    assert_eq!(with(&|p| p.command), 29);
    assert_eq!(with(&|p| p.decoupler.is_some()), 15);
    assert_eq!(with(&|p| p.fuel_cell.is_some()), 2);
    // Every panel is simulated (power.md POW-12): one fixed, seven that unfold.
    assert_eq!(with(&|p| p.solar.is_some()), 8);
    assert_eq!(with(&|p| p.solar.as_ref().is_some_and(|s| s.deploy.is_some())), 7);
    assert_eq!(with(&|p| p.generator_watts > 0.0 && p.rtg_half_life.is_some()), 1, "the RTG, decaying (POW-13)");
    assert_eq!(with(&|p| p.light_watts > 0.0), 1, "the spotlight's draw (POW-23)");
    assert_eq!(with(&|p| p.antenna.is_some()), 42, "every antenna is simulated (COMM-2)");
    assert_eq!(with(&|p| p.test_load_watts > 0.0), 29, "a test load on every command part (POW-21)");
    assert_eq!(with(&|p| p.fuel_cell.as_ref().is_some_and(|c| c.manifold.is_some())), 2, "both fuel cells' manifolds (POW-16)");
    assert_eq!(with(&|p| p.crew_capacity > 0), 14);
    assert_eq!(with(&|p| p.radiator.is_some()), 6, "every radiator is simulated (thermal.md THERM-2)");
    assert_eq!(with(&|p| p.radiator.as_ref().is_some_and(|r| r.deploy.is_some())), 3, "three fold (THERM-3)");
    assert_eq!(with(&|p| p.rtg_heat.is_some()), 1, "the RTG's heat (POW-67, THERM-4)");
    assert_eq!(with(&|p| p.probe.is_some()), 1, "the one core with a store of commands (command.md CMD-1)");
    assert_eq!(with(&|p| p.data_storage_bytes.is_some()), 8, "every data storage (science.md SCI-2)");
    assert_eq!(with(&|p| p.thermometer_watts.is_some()), 1, "the thermometer (SCI-4)");
    let inert = |kind: &str| with(&|p| p.inert.contains_key(kind));
    let counts: Vec<(&str, usize)> = defs::INERT_COMPONENTS.iter().map(|k| (*k, inert(k))).collect();
    assert_eq!(
        counts,
        vec![
            ("reaction_wheel", 27),
            ("rcs", 18),
            ("ion_engine", 1),
            ("docking_port", 8),
            ("mystery_goo", 1),
            ("landing_leg", 3),
            ("effects", 2),
        ]
    );
}

#[test]
fn the_shipped_definitions_of_the_slices_seven_parts_are_novas_design_for_them() {
    // On an install shaped like stock's, with the extracted attach nodes.
    let c = stock_catalog();
    assert_eq!((c.problems(), definition_warnings(c.warnings())), (&[] as &[String], Vec::new()));
    // No model files there: each part has no shape, and says so.
    assert_eq!(c.warnings().len(), 7, "{:?}", c.warnings());
    for name in SLICE_PARTS {
        assert!(c.part(name).unwrap().shapes.is_empty());
        assert!(c.warnings().iter().any(|w| shapeless(w) && w.contains(&format!("{name:?}"))), "{name}");
    }
    assert_eq!(c.parts().count(), 7, "the strut has a PART config and no definition: it is not simulated");
    assert!(c.part("strutCube").is_none());
    let part = |name: &str| c.part(name).unwrap();

    // Dry masses are stock's: the old design left them alone.
    let dry: Vec<f64> = SLICE_PARTS.iter().map(|n| part(n).dry_mass).collect();
    assert_eq!(dry, vec![100.0, 10.0, 62.5, 500.0, 40.0, 250.0, 1500.0]);
    assert_eq!(dry.iter().sum::<f64>(), SLICE_DRY);
    let core = part("probeCoreOcto.v2");
    // The old patch's battery: 100 Wh, a core's class, not stock's 10 units at 9 kJ (part-data.md §7).
    assert_eq!((core.battery, core.load_watts, core.command), (Some(360_000.0), 5.0, true));
    // Declared and kept, not simulated yet.
    assert_eq!(core.inert.keys().map(String::as_str).collect::<Vec<_>>(), vec!["reaction_wheel"]);
    assert_eq!(core.data_storage_bytes, Some(102_400.0), "its data storage (science.md SCI-2)");
    assert!(core.antenna.is_some(), "probe core internal antenna is simulated (COMM-2)");
    assert_eq!(core.inert["reaction_wheel"]["pitch_torque_nm"].as_integer(), Some(300));
    // Its battery's rate (POW-4) and its test load (POW-21) are simulated.
    assert!(core.unused.is_empty());
    assert_eq!((core.battery_max_rate, core.test_load_watts), (Some(100.0), 1000.0));
    assert_eq!(part("batteryBankMini").battery, Some(1_800_000.0));
    assert!(!part("batteryBankMini").command);
    let tanks = |name: &str| part(name).tanks.iter().map(|t| (t.resource.as_str(), t.capacity, t.tier)).collect::<Vec<_>>();
    assert_eq!(tanks("fuelTankSmallFlat"), vec![("RP-1", 200.0, TIER_MLI), ("Liquid Oxygen", 300.0, TIER_MLI)]);
    assert_eq!(tanks("fuelTank"), vec![("RP-1", BOOSTER_RP1, TIER_MLI), ("Liquid Oxygen", BOOSTER_LOX, TIER_MLI)]);
    let volume = part("fuelTank").tank_volume.as_ref().unwrap();
    assert_eq!((volume.volume, volume.max_rate, &volume.holds), (2000.0, 1000.0, &None));
    let upper = part("liquidEngine3.v2").engine.as_ref().unwrap();
    assert_eq!((upper.max_thrust, upper.isp, upper.thrust_transform.as_str()), (60_000.0, 360.0, "thrustTransform"));
    assert_eq!(upper.propellants.iter().map(|p| (p.resource.as_str(), p.ratio, p.density)).collect::<Vec<_>>(), vec![("Methane", 4.0, METHANE), ("Liquid Oxygen", 5.0, LOX)]);
    let booster = part("liquidEngine2.v2").engine.as_ref().unwrap();
    assert_eq!((booster.max_thrust, booster.isp), (BOOSTER_THRUST, BOOSTER_ISP));
    assert_eq!(booster.propellants.iter().map(|p| (p.resource.as_str(), p.ratio, p.density)).collect::<Vec<_>>(), vec![("RP-1", 2.0, RP1), ("Liquid Oxygen", 3.0, LOX)]);
    let gimbal = &part("liquidEngine2.v2").unused["engine.gimbal"];
    assert_eq!((gimbal["range_deg"].as_integer(), gimbal["transform"].as_str()), (Some(3), Some("Gimbal")));
    assert_eq!((booster.chemistry.as_str(), booster.solid), ("kerolox", false));
    assert_eq!(part("Decoupler.1").decoupler, Some(DecouplerDef { ejection_impulse: 1000.0, explosive_node: nova_server::catalog::ExplosiveNode::Stack("top") }));
    assert_eq!(c.resource("Electric Charge").map(|r| r.density), Some(0.0), "charge has no mass: a part holds it in a battery");

    // Titles are KSP's: stock's localisation tags, resolved from its dictionary.
    assert_eq!(part("fuelTank").title, "FL-T400 Fuel Tank");
    assert_eq!(part("liquidEngine3.v2").title, "LV-909 \"Terrier\" Liquid Fuel Engine");
    // The definition file is named below its directory.
    assert!(part("fuelTank").file.ends_with("/Parts/Stock/fuelTank.toml"), "{}", part("fuelTank").file);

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
    // The craft fills its upper tank for the engine under it, within the
    // tank's volume; the others hold their default loadout.
    let upper_tanks: Vec<(&str, f64)> = slice.parts[2].tanks.as_ref().unwrap().iter().map(|t| (t.resource.as_str(), t.capacity)).collect();
    assert_eq!(upper_tanks, vec![("Methane", UPPER_METHANE), ("Liquid Oxygen", UPPER_LOX)]);
    assert!(UPPER_METHANE + UPPER_LOX <= part("fuelTankSmallFlat").tank_volume.as_ref().unwrap().volume);
    assert_eq!(UPPER_METHANE * 5.0, UPPER_LOX * 4.0, "at the LV-909's mixture, so neither is left over");
    assert!(slice.parts.iter().enumerate().all(|(i, p)| p.tanks.is_some() == (i == 2)));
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
    let c = Catalog::from_dirs(Some(&dir), &[shipped_definitions(), extracted_definitions()]);
    println!("{} parts, {} resources, {} crafts in {:?}", c.parts().count(), c.resources().count(), c.crafts().count(), began.elapsed());
    assert_eq!(c.problems(), &[] as &[String]);
    // Every definition under Parts/Stock names a part stock's configs
    // define. The ones under Parts/Restock name ReStock Plus's, and the ones
    // under Parts/Nova name Nova's own built parts (GameData/Nova/Parts), which
    // this base install may not have: each missing one is a warning and not used.
    let restock = dir.join("ReStockPlus").is_dir();
    let nova_parts = dir.join("Nova/Parts").is_dir();
    for w in c.warnings() {
        let expected_restock = !restock && w.contains("/Parts/Restock/");
        let expected_nova = !nova_parts && w.contains("/Parts/Nova/");
        assert!((expected_restock || expected_nova) && w.contains("which no PART config defines"), "{w}");
    }
    let nova_defined = std::fs::read_dir(shipped_definitions().join("Parts/Nova"))
        .map(|rd| rd.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "toml")).count())
        .unwrap_or(0);
    let expected_warnings = if restock { 0 } else { 77 } + if nova_parts { 0 } else { nova_defined };
    assert_eq!(c.warnings().len(), expected_warnings);
    assert_eq!(c.parts().filter(|p| p.file.contains("/Parts/Stock/")).count(), 146);
    // The real configs give the titles the stock-shaped fixture was written
    // with, and nothing else is taken from them: the slice's seven parts
    // are the same in both catalogues, but for where their files were read.
    let shaped = stock_catalog();
    for name in SLICE_PARTS {
        let (mut real, mut fixture) = ((**c.part(name).unwrap()).clone(), (**shaped.part(name).unwrap()).clone());
        real.file.clear();
        fixture.file.clear();
        assert_eq!(real, fixture);
    }
    assert_eq!(c.craft("slice").unwrap(), shaped.craft("slice").unwrap());
    assert!(c.parts().all(|p| !p.title.is_empty() && !p.title.starts_with('#')), "stock's dictionary has every stock title");
}

// ---- Groups: where each part sits in the editor's tree -----------------------

const GROUPS: &str = r#"[[category]]
key = "tanks"
title = "Tanks"

[[category.section]]
key = "methalox"
title = "Methalox"

[[category.section.subsection]]
key = "1-25m"
title = "1.25 m"

[[category.section.subsection]]
key = "2-5m"
title = "2.5 m"

[[category.section]]
key = "xenon"
title = "Xenon"

[[category]]
key = "avionics"
title = "Avionics"

[[category.section]]
key = "probe-cores"
title = "Probe cores"

[[category.section]]
key = "communication"
title = "Communication"
"#;

/// The catalogue of a groups file and one part file with this body after
/// its `part =` line.
fn grouped(groups: &str, part_body: &str) -> Catalog {
    let files = [
        defs::SourceFile { path: "Data/Parts/groups.toml".into(), text: groups.into() },
        defs::SourceFile { path: "Data/Parts/thing.toml".into(), text: format!("part = \"thing\"\n{part_body}dry_mass_kg = 1\n") },
    ];
    Catalog::from_sources(None, &files, "test")
}

#[test]
fn a_part_in_a_declared_group_is_in_it() {
    let c = grouped(GROUPS, "group = \"tanks.methalox.2-5m\"\n");
    assert_eq!(c.problems(), &[] as &[String]);
    assert_eq!(c.part("thing").unwrap().group, "tanks.methalox.2-5m");
    let c = grouped(GROUPS, "group = \"avionics.communication\"\n");
    assert_eq!(c.problems(), &[] as &[String]);
    assert_eq!(c.part("thing").unwrap().group, "avionics.communication", "a section with no subsections holds parts itself");
}

#[test]
fn a_part_with_no_group_is_refused_naming_its_file() {
    let c = grouped(GROUPS, "");
    assert_eq!(c.problems().len(), 1, "{:?}", c.problems());
    assert!(c.problems()[0].starts_with("Data/Parts/thing.toml:1:1: ") && c.problems()[0].contains("group"), "{}", c.problems()[0]);
    assert!(c.part("thing").is_none(), "a wrong definition is not used");
}

#[test]
fn a_part_naming_an_undeclared_group_is_refused() {
    for group in ["tanks.nope", "tanks.methalox.3-75m", "nope.methalox", "tanks.methalox.1-25m.more", ""] {
        let c = grouped(GROUPS, &format!("group = \"{group}\"\n"));
        assert_eq!(c.problems().len(), 1, "{group}: {:?}", c.problems());
        let problem = &c.problems()[0];
        assert!(problem.starts_with("Data/Parts/thing.toml:2:9: ") && problem.contains(&format!("{group:?}")) && problem.contains("not declared"), "{problem}");
        assert!(c.part("thing").is_none());
    }
}

#[test]
fn a_part_naming_a_category_or_a_section_with_subsections_is_refused() {
    for (group, words) in [("tanks", "has sections"), ("avionics", "has sections"), ("tanks.methalox", "has subsections")] {
        let c = grouped(GROUPS, &format!("group = \"{group}\"\n"));
        assert_eq!(c.problems().len(), 1, "{group}: {:?}", c.problems());
        let problem = &c.problems()[0];
        assert!(problem.starts_with("Data/Parts/thing.toml:2:9: ") && problem.contains(&format!("{group:?}")) && problem.contains(words), "{problem}");
        assert!(c.part("thing").is_none());
    }
}

#[test]
fn groups_declared_twice_or_with_a_bad_key_are_refused() {
    // A second groups file: there is no telling which tree is meant.
    let files = [
        defs::SourceFile { path: "A/groups.toml".into(), text: GROUPS.into() },
        defs::SourceFile { path: "B/groups.toml".into(), text: GROUPS.into() },
    ];
    let c = Catalog::from_sources(None, &files, "test");
    assert_eq!(c.problems(), &["B/groups.toml:2:7: the groups are already declared in A/groups.toml".to_string()]);
    assert_eq!(c.groups.len(), 2, "the first file's tree stands");

    let wrong: &[(&str, &str, &str, &str)] = &[
        ("a key with a dot", "key = \"1-25m\"", "key = \"1.25m\"", "`key = \"1.25m\"` is not a key"),
        ("a key in capitals", "key = \"xenon\"", "key = \"Xenon\"", "`key = \"Xenon\"` is not a key"),
        ("an empty key", "key = \"avionics\"", "key = \"\"", "`key = \"\"` is not a key"),
        ("two sections of one key", "key = \"xenon\"", "key = \"methalox\"", "\"methalox\" is already a section of \"tanks\""),
        ("two subsections of one key", "key = \"2-5m\"", "key = \"1-25m\"", "\"1-25m\" is already a subsection of \"tanks.methalox\""),
        ("two categories of one key", "key = \"avionics\"", "key = \"tanks\"", "\"tanks\" is already a category"),
        ("an empty title", "title = \"Xenon\"", "title = \"\"", "`title = \"\"` is not a name"),
        ("an unknown key", "title = \"Xenon\"", "title = \"Xenon\"\ncolour = \"red\"", "unknown field `colour`"),
        ("no title", "\ntitle = \"Avionics\"", "", "missing field `title`"),
    ];
    for (what, from, to, words) in wrong {
        assert!(GROUPS.contains(from), "{what}: the case changes the file");
        let c = grouped(&GROUPS.replacen(from, to, 1), "group = \"tanks.methalox.1-25m\"\n");
        let problems: Vec<&String> = c.problems().iter().filter(|p| p.starts_with("Data/Parts/groups.toml:")).collect();
        assert_eq!(problems.len(), 1, "{what}: {:?}", c.problems());
        assert!(problems[0].contains(words), "{what}: {}", problems[0]);
    }
}

#[test]
fn groups_that_cannot_be_read_are_one_problem_not_one_per_part() {
    let parts = |groups: Option<&str>| {
        let mut files: Vec<defs::SourceFile> = ["one", "two", "three"]
            .iter()
            .map(|n| defs::SourceFile { path: format!("Data/Parts/{n}.toml"), text: format!("part = \"{n}\"\ngroup = \"tanks.xenon\"\ndry_mass_kg = 1\n") })
            .collect();
        if let Some(g) = groups {
            files.push(defs::SourceFile { path: "Data/Parts/groups.toml".into(), text: g.into() });
        }
        Catalog::from_sources(None, &files, "test")
    };
    // A groups file that is wrong: its own problem, and nothing for the parts.
    let c = parts(Some(&GROUPS.replacen("key = \"xenon\"", "key = \"Xenon\"", 1)));
    assert_eq!(c.problems().len(), 1, "{:?}", c.problems());
    assert!(c.problems()[0].starts_with("Data/Parts/groups.toml:") && c.problems()[0].contains("is not a key"), "{}", c.problems()[0]);
    // One that is not TOML at all.
    let c = parts(Some("[[category]\nkey = \"tanks\"\n"));
    assert_eq!(c.problems().len(), 1, "{:?}", c.problems());
    assert!(c.problems()[0].starts_with("Data/Parts/groups.toml:"), "{}", c.problems()[0]);
    // One that is not TOML of groups.
    let c = parts(Some("[[category]]\nkey = \"tanks\"\n"));
    assert_eq!(c.problems().len(), 1, "{:?}", c.problems());
    assert!(c.problems()[0].starts_with("Data/Parts/groups.toml:") && c.problems()[0].contains("title"), "{}", c.problems()[0]);
    // None at all: said once.
    let c = parts(None);
    assert_eq!(c.problems().len(), 1, "{:?}", c.problems());
    assert!(c.problems()[0].contains("no file declares the groups"), "{}", c.problems()[0]);
}

#[test]
fn the_catalogue_keeps_the_declared_order() {
    let c = grouped(GROUPS, "group = \"tanks.xenon\"\n");
    assert_eq!(c.problems(), &[] as &[String]);
    let keys = |nodes: &[nova_server::catalog::GroupNode]| nodes.iter().map(|n| (n.key.clone(), n.title.clone())).collect::<Vec<_>>();
    let pair = |k: &str, t: &str| (k.to_string(), t.to_string());
    assert_eq!(keys(&c.groups), vec![pair("tanks", "Tanks"), pair("avionics", "Avionics")]);
    assert_eq!(keys(&c.groups[0].children), vec![pair("methalox", "Methalox"), pair("xenon", "Xenon")]);
    assert_eq!(keys(&c.groups[0].children[0].children), vec![pair("1-25m", "1.25 m"), pair("2-5m", "2.5 m")]);
    assert!(c.groups[0].children[1].children.is_empty() && c.groups[0].children[0].children.iter().all(|n| n.children.is_empty()));
    assert_eq!(keys(&c.groups[1].children), vec![pair("probe-cores", "Probe cores"), pair("communication", "Communication")]);
    // The reverse order is kept as well: nothing is sorted.
    let reversed = GROUPS.replacen("key = \"1-25m\"\ntitle = \"1.25 m\"", "key = \"9-9m\"\ntitle = \"9.9 m\"", 1);
    let c = grouped(&reversed, "group = \"tanks.xenon\"\n");
    assert_eq!(keys(&c.groups[0].children[0].children), vec![pair("9-9m", "9.9 m"), pair("2-5m", "2.5 m")]);
}

#[test]
fn every_shipped_definition_has_a_declared_group() {
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    assert_eq!(shipped.problems(), &[] as &[String]);
    // The owner's taxonomy (docs/superpowers/specs/2026-12-15-editor-parts-browser-design.md).
    let categories: Vec<&str> = shipped.groups.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(categories, vec!["avionics", "crew", "propulsion", "tanks", "power", "aeronautics", "structural", "science", "payload"]);
    let mut leaves = Vec::new();
    for c in &shipped.groups {
        for s in &c.children {
            if s.children.is_empty() {
                leaves.push(format!("{}.{}", c.key, s.key));
            }
            for sub in &s.children {
                leaves.push(format!("{}.{}.{}", c.key, s.key, sub.key));
            }
        }
    }
    for p in shipped.parts() {
        assert!(leaves.contains(&p.group), "{}: {}", p.name, p.group);
    }
    assert_eq!(shipped.parts().count(), 226);
}

// ---- Nova's own parts: procedural shapes ------------------------------------

#[test]
fn the_payload_parts_are_defined_with_their_shapes() {
    use nova_server::shape::{DimRange, ShapeKind};
    let c = payload_catalog();
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]));
    let range = |min, max, default| DimRange { min, max, default };

    let payload = c.part("NovaPayload").expect("the Payload is a Nova part");
    assert_eq!((payload.title.as_str(), payload.group.as_str(), payload.dry_mass), ("Payload", "payload.payload", 0.0));
    let shape = payload.shape.as_ref().expect("with a shape");
    assert_eq!(shape.kind, ShapeKind::Payload);
    let dims: Vec<(&str, DimRange)> = shape.dims.iter().map(|(k, r)| (k.as_str(), r.clone())).collect();
    let mut expected = vec![
        ("diameter_m", range(0.625, 10.0, 2.5)),
        ("length_m", range(0.25, 20.0, 4.0)),
        ("top_taper_fraction", range(0.0, 0.5, 0.0)),
        ("top_taper_end_fraction", range(0.0, 1.0, 0.5)),
        ("bottom_taper_fraction", range(0.0, 0.5, 0.0)),
        ("bottom_taper_end_fraction", range(0.0, 1.0, 0.5)),
        ("mass_kg", range(10.0, 200_000.0, 2000.0)),
    ];
    expected.sort_by_key(|(k, _)| *k);
    assert_eq!(dims, expected);
    // Its one node is at its origin, the centre of its bottom face, sized
    // for the default 2.5 m; it may surface-attach by the same face.
    let bottom = defs::attach_node("bottom", NodeKind::Stack, [0.0; 3], [0.0, -1.0, 0.0], 2);
    assert_eq!(payload.attach_nodes, vec![bottom]);
    let surface = payload.surface_node.as_ref().expect("a surface node");
    assert_eq!((surface.kind, surface.position, surface.size), (NodeKind::Surface, [0.0; 3], 2));

    let adapter = c.part("NovaPayloadAdapter").expect("the Payload Adapter is a Nova part");
    assert_eq!((adapter.title.as_str(), adapter.group.as_str(), adapter.dry_mass), ("Payload Adapter", "payload.payload", 0.0));
    let shape = adapter.shape.as_ref().expect("with a shape");
    assert_eq!(shape.kind, ShapeKind::Adapter);
    assert_eq!(shape.dims.iter().map(|(k, r)| (k.as_str(), r.clone())).collect::<Vec<_>>(), vec![("diameter_m", range(0.3125, 10.0, 1.25))]);
    assert_eq!(adapter.attach_nodes, vec![defs::attach_node("top", NodeKind::Stack, [0.0; 3], [0.0, 1.0, 0.0], 1)]);
    assert!(adapter.surface_node.is_none());
    assert!(adapter.engine.is_none() && adapter.tanks.is_empty() && adapter.battery.is_none() && !adapter.command, "no components");

    // The nodes are the shape's, whatever an extracted file or KSP says.
    let mut sources = vec![defs::SourceFile {
        path: "extracted.toml".into(),
        text: "[[attach_nodes]]\npart = \"NovaPayload\"\nnodes = [{ id = \"top\", kind = \"stack\", position = [0.0, 2.0, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 }]\n".into(),
    }];
    sources.extend(defs::read_dir(&shipped_definitions().join("Parts/Nova"), "Nova").unwrap());
    sources.push(defs::SourceFile { path: "groups.toml".into(), text: std::fs::read_to_string(shipped_definitions().join("Parts/groups.toml")).unwrap() });
    let c = Catalog::from_sources(None, &sources, "test");
    assert_eq!(c.problems(), &[] as &[String]);
    assert_eq!(c.part("NovaPayload").unwrap().attach_nodes, payload_catalog().part("NovaPayload").unwrap().attach_nodes);
}

#[test]
fn a_shape_table_with_an_unknown_kind_or_a_min_above_max_refuses_the_file() {
    const ADAPTER: &str = "diameter_m = { min = 0.5, max = 2.0, default = 1.0 }\n";
    let wrong: &[(&str, String, &str, &str)] = &[
        ("an unknown kind", format!("kind = \"fairing\"\n{ADAPTER}"), "Data/Parts/thing.toml:5:8", "unknown variant `fairing`"),
        ("a min above max", "kind = \"adapter\"\ndiameter_m = { min = 2.0, max = 1.0, default = 1.5 }\n".into(), "Data/Parts/thing.toml:6:14", "diameter_m"),
        ("a default outside its range", "kind = \"adapter\"\ndiameter_m = { min = 1.0, max = 2.0, default = 3.0 }\n".into(), "Data/Parts/thing.toml:6:14", "default"),
        ("a range that is not a number", "kind = \"adapter\"\ndiameter_m = { min = nan, max = 2.0, default = 1.0 }\n".into(), "Data/Parts/thing.toml:6:14", "diameter_m"),
        ("an unknown key in a range", "kind = \"adapter\"\ndiameter_m = { min = 1.0, max = 2.0, default = 1.5, step = 0.1 }\n".into(), "Data/Parts/thing.toml:6:", "unknown field `step`"),
        ("an unknown dimension", format!("kind = \"adapter\"\n{ADAPTER}radius_m = {{ min = 1.0, max = 2.0, default = 1.5 }}\n"), "Data/Parts/thing.toml:7:1", "unknown field `radius_m`"),
        ("a dimension its kind lacks", format!("kind = \"adapter\"\n{ADAPTER}length_m = {{ min = 1.0, max = 2.0, default = 1.5 }}\n"), "Data/Parts/thing.toml:7:12", "length_m"),
        ("a dimension its kind needs", "kind = \"adapter\"\n".into(), "Data/Parts/thing.toml:4:1", "diameter_m"),
        ("no kind", ADAPTER.to_string(), "Data/Parts/thing.toml:4:1", "missing field `kind`"),
    ];
    let groups = std::fs::read_to_string(shipped_definitions().join("Parts/groups.toml")).unwrap();
    let mut unexpected = Vec::new();
    for (what, shape, place, words) in wrong {
        let files = [
            defs::SourceFile { path: "Data/Parts/groups.toml".into(), text: groups.clone() },
            defs::SourceFile {
                path: "Data/Parts/thing.toml".into(),
                text: format!("part = \"thing\"\ngroup = \"payload.payload\"\ndry_mass_kg = 0\n[shape]\n{shape}"),
            },
        ];
        let c = Catalog::from_sources(None, &files, "test");
        assert_eq!(c.problems().len(), 1, "{what}: {:?}", c.problems());
        let problem = &c.problems()[0];
        if !problem.starts_with(place) || !problem.contains(words) {
            unexpected.push(format!("{what}: {problem}"));
        }
        assert!(c.part("thing").is_none(), "{what}: a wrong definition is not used");
    }
    assert_eq!(unexpected, Vec::<String>::new());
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
    let launched = reconcile.ut;
    let wet = SLICE_DRY + BOOSTER_RP1 * RP1 + BOOSTER_LOX * LOX + UPPER_METHANE * METHANE + UPPER_LOX * LOX;
    assert!(close(wet, 4964.9, 1e-9));
    assert_eq!(desired.outputs.len(), 7);
    let stated: f64 = desired.outputs.iter().map(|o| o.mass.as_ref().unwrap().value).sum();
    assert!(close(stated, wet, 1e-9), "{stated}");
    // From then on the oxygen and the methane boil off, under the plain
    // insulation a tank has by default.
    c.run_for(DT).unwrap();
    let rate: f64 = c.vessels[&v].parts.iter().map(|p| c.outputs[&p.id].mass.as_ref().unwrap().rate).sum();
    assert!(close(rate, -slice_boiloff(true), 1e-15), "{rate}");
    assert!(close(c.mass(&c.vessels[&v]).unwrap(), wet - slice_boiloff(true) * (c.ut - launched), 1e-9));

    // Fly it: the booster burns its own tank, and only that. Kerosene and
    // oxygen leave at the engine's 2:3 by volume, which is how the tank
    // holds them; the oxygen has also been boiling since launch, so it runs
    // out first, by a hair, and that is the end of the burn.
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(DT).unwrap();
    assert_eq!(c.thrust(&c.vessels[&v]), BOOSTER_THRUST);
    // When the server lit it: where the tank's mass ramp turns down.
    let t0 = c.outputs[&ids[5]].mass.as_ref().unwrap().ut;
    assert!((0.0..=DT).contains(&(c.ut - t0)), "ignited {} s ago", c.ut - t0);
    let flow = BOOSTER_THRUST / (BOOSTER_ISP * G0);
    let litres = flow / ((2.0 * RP1 + 3.0 * LOX) / 5.0);
    let (rp1_flow, lox_flow) = (litres * 2.0 / 5.0, litres * 3.0 / 5.0);
    let lox_boiling = BOOSTER_LOX * LOX_BOILOFF;
    let burn = (BOOSTER_LOX - lox_boiling * (t0 - launched)) / (lox_flow + lox_boiling);
    assert!(close(burn, 29.885, 1e-3), "about half a minute: {burn}");
    c.run_until(burn + 1.0, |c| c.thrust(&c.vessels[&v]) == 0.0).unwrap();
    let late = c.ut - (t0 + burn);
    assert!((0.0..=2.0 * DT).contains(&late), "thrust ended {late} s after the analytic depletion time");
    let rp1_left = BOOSTER_RP1 - rp1_flow * burn;
    assert!(rp1_left > 0.0 && rp1_left < 0.01, "what the boiled oxygen would have burnt: {rp1_left} L");
    let after = SLICE_DRY + rp1_left * RP1 + UPPER_METHANE * METHANE + UPPER_LOX * LOX - slice_boiloff(false) * (c.ut - launched);
    assert!(close(c.mass(&c.vessels[&v]).unwrap(), after, 1e-6), "{} vs {after}; rp1_left {rp1_left}", c.mass(&c.vessels[&v]).unwrap());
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
    assert!(close(rate, -BOOSTER_THRUST / (BOOSTER_ISP * G0) - slice_boiloff(true), 1e-9), "and the mass is still falling at the engine's flow, and the boil-off's");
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
    assert_eq!((definition_warnings(&install.warnings), install.problems), (Vec::<String>::new(), Vec::<String>::new()));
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
    assert!(log.contains("(0 stand-ins, 0 not in use), 1 crafts; 3 bodies from KSP"), "{log}");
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
    let warnings = definition_warnings(&install.warnings);
    assert_eq!(warnings.len(), 1, "{:?}", install.warnings);
    let warning = &warnings[0];
    assert!(warning.contains("/Parts/Stock/fuelTank.toml: defines part \"fuelTank\", which KSP did not load; the definition is not used"), "{warning}");
    assert_eq!(install.parts.len(), 6);
    assert!(install.parts.iter().all(|p| p.name != "fuelTank"), "the part is not handed over as simulated");
    let log = server.process.log_text();
    let warned: Vec<&str> = log.lines().filter(|l| l.contains("\"WARN\"") && !shapeless(l)).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("fuelTank.toml") && warned[0].contains("fuelTank") && !log.contains("\"ERROR\""), "{}", warned[0]);

    // Games proceed; what needs the part is not on offer.
    c.new_game().unwrap();
    assert_eq!(launch(&mut c, "slice").status, cp::Status::UnknownTarget as i32);

    // A KSP that has it: the warning is gone and the craft is back.
    let result = send_report(&mut c, report(&gamedata));
    assert_eq!(definition_warnings(&result.install.unwrap().warnings), Vec::<String>::new());
    c.launch("slice").unwrap();
}

#[test]
fn before_ksp_reports_the_part_configs_the_server_read_say_which_parts_exist() {
    // A definition for a part no PART config under GameData defines.
    let definitions = copy_dir(&slice_definitions(), "ghost");
    std::fs::write(definitions.join("Parts/ghost.toml"), "part = \"ghostPart\"\ngroup = \"structural.separation\"\ndry_mass_kg = 1\n").unwrap();
    // And one that names a part by its config name, not by KSP's.
    std::fs::write(definitions.join("Parts/underscore.toml"), "part = \"Decoupler_1\"\ngroup = \"structural.separation\"\ndry_mass_kg = 1\n").unwrap();
    let dirs = [definitions.clone(), extracted_definitions()];
    let c = Catalog::from_dirs(Some(&stock_shaped_gamedata()), &dirs);
    assert_eq!(c.problems(), &[] as &[String], "a missing part is not a wrong file");
    let warnings = definition_warnings(c.warnings());
    assert_eq!(warnings.len(), 2, "{:?}", c.warnings());
    assert!(warnings[0].ends_with("Parts/ghost.toml: defines part \"ghostPart\", which no PART config defines; the definition is not used"), "{}", warnings[0]);
    assert!(warnings[1].contains("Parts/underscore.toml: defines part \"Decoupler_1\", which no PART config defines (KSP's name for it is \"Decoupler.1\")"), "{}", warnings[1]);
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
    let warnings = definition_warnings(c.warnings());
    assert_eq!(warnings.len(), 1, "{:?}", c.warnings());
    assert!(warnings[0].contains("\"Decoupler_1\", which KSP did not load (KSP's name for it is \"Decoupler.1\")"));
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
    let bare = Catalog::from_dirs(Some(&gamedata), &[slice_definitions()]);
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
    tank.variants.push(cp::VariantNodes { variant: "Tall".into(), attach_nodes: tall, bounds: None });
    tank.bounds = Some(cp::Bounds { min: Some(cp::Vec3d { x: -0.625, y: -0.9, z: -0.625 }), max: Some(cp::Vec3d { x: 0.625, y: 0.9, z: 0.625 }) });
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
    assert_eq!(tank.bounds, Some(([-0.625, -0.9, -0.625], [0.625, 0.9, 0.625])), "the bounding box KSP reported");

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
                r.parts[i].variants.push(cp::VariantNodes { variant: "Odd".into(), attach_nodes: vec![], bounds: None });
            }),
            cp::Status::Refused,
            "KSP reported part \"fuelTank\" with variant \"Odd\" that does not have the part's own nodes",
        ),
        (
            "a bounding box inside out",
            Box::new(move |r| {
                let i = tank(r);
                let v = |x: f64| Some(cp::Vec3d { x, y: x, z: x });
                r.parts[i].bounds = Some(cp::Bounds { min: v(1.0), max: v(-1.0) });
            }),
            cp::Status::Refused,
            "KSP reported part \"fuelTank\" with a bounding box that is not a finite box",
        ),
        (
            "a variant's bounding box at NaN",
            Box::new(move |r| {
                let i = tank(r);
                let nodes = r.parts[i].attach_nodes.clone();
                let v = |x: f64| Some(cp::Vec3d { x, y: x, z: x });
                r.parts[i].variants.push(cp::VariantNodes { variant: "Odd".into(), attach_nodes: nodes, bounds: Some(cp::Bounds { min: v(f64::NAN), max: v(1.0) }) });
            }),
            cp::Status::Refused,
            "KSP reported part \"fuelTank\" with variant \"Odd\" with a bounding box that is not a finite box",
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
    // KSP has none of its parts. Its definitions are all out of use; nothing
    // is refused.
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let result = send_report(&mut c, report(&stock_shaped_gamedata()));
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let install = result.install.unwrap();
    assert_eq!((install.parts.len(), install.warnings.len(), install.problems.len()), (0, FIXTURE_CONFIGS.len(), 0), "{:?}", install.warnings);
    assert!(install.warnings.iter().all(|w| w.starts_with("Nova/Data/Parts/") && w.contains("which KSP did not load")));
    c.new_game().unwrap();
    assert_eq!(launch(&mut c, "two-stage").status, cp::Status::UnknownTarget as i32);

    // The config files under GameData can change after either side read
    // them, or be other files altogether: only the part names KSP reports
    // matter. Here the server read no PART config at all.
    let server = TestServer::start(&["--definitions", slice_definitions().to_str().unwrap()]);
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
    std::fs::write(gamedata.join("Nova/Data/Parts/rtg.toml"), "part = \"rtg\"\ngroup = \"power.generation\"\ndry_mass_kg = 80\n[generator]\npower_watts = 40\n").unwrap();
    let c = Catalog::from_dirs(Some(&gamedata), &[gamedata.join("Nova/Data")]);
    assert_eq!(
        c.problems(),
        &[
            "Nova/Data/Parts/cryoTank.toml:8:14: `capacity_l = -2000` is not a number of at least 0".to_string(),
            "Nova/Data/Parts/rtg.toml:5:1: unknown field `power_watts`, expected `power_w`".to_string(),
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
    assert!(refused.message.contains("Nova/Data/Parts/cryoTank.toml:8:14: `capacity_l = -2000`") && refused.message.contains("rtg.toml:5:1"), "{}", refused.message);
    // What KSP loaded is beside the point; the definition is what is wrong.
    let mut r = report(&gamedata);
    r.parts.push(cp::LoadedPart { name: "cryoTank".into(), ..Default::default() });
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Refused as i32);
    assert!(result.message.starts_with("Nova's definitions (") && result.message.contains("cryoTank.toml:8:14"), "{}", result.message);
    assert_eq!(result.install.unwrap().problems.len(), 2);
    assert_eq!(launch(&mut c, "probe").status, cp::Status::Refused as i32);
    let _ = std::fs::remove_dir_all(gamedata);
}

// ---- Aerodynamics: [wing], [parachute], [aero] (specs/design/aero.md) ------

/// The format's example (`src/defs.rs`): a wing with a control surface, a
/// parachute and a part's strength, on one part.
const AERO_EXAMPLE: &str = r#"part = "aeroThing"
group = "c.s"
dry_mass_kg = 10

[wing]
span_m = 4
root_chord_m = 2
tip_chord_m = 1
sweep_deg = 25
incidence_deg = 0
thickness_ratio = 0.08
root_offset_m = [0, 0, 0]
max_load_pa = 20000
[wing.control]
chord_fraction = 0.3
range_deg = 15
flap_positions_deg = []
spoiler = false

[parachute]
min_pressure_atm = 0.04
deploy_altitude_m = 1000
canopy_area_m2 = 50
drag_coefficient = 0.8
semi_deployed_fraction = 0.02
deploy_s = 2
max_deploy_q_pa = 5000
semi_animation = "semiDeploySmall"
full_animation = "fullyDeploySmall"
canopy_transform = "canopy"

[aero]
max_force_n = 200000
"#;

/// One category of one section, `c.s`, for the part to name.
const AERO_GROUPS: &str = "[[category]]\nkey = \"c\"\ntitle = \"C\"\n[[category.section]]\nkey = \"s\"\ntitle = \"S\"\n";

fn read_aero_part(text: &str) -> defs::Definitions {
    defs::read(&[
        defs::SourceFile { path: "g.toml".into(), text: AERO_GROUPS.into() },
        defs::SourceFile { path: "Parts/aero.toml".into(), text: text.into() },
    ])
}

/// AERO-10..AERO-12 and AERO-16: a wing's planform and a parachute's
/// canopy are read into their typed fields; a wrong one is a problem
/// naming the file, line and column, and the definition is not used.
#[test]
fn wing_parachute_and_aero_tables_read_strictly() {
    use nova_server::catalog::{ParachuteDef, WingDef};
    let d = read_aero_part(AERO_EXAMPLE);
    assert_eq!(d.problems, Vec::<String>::new());
    let p = &d.parts[0];
    assert_eq!(
        p.wing,
        Some(WingDef { span_m: 4.0, root_chord_m: 2.0, tip_chord_m: 1.0, sweep_deg: 25.0, incidence_deg: 0.0, root_offset_m: [0.0; 3] })
    );
    assert_eq!(
        p.parachute,
        Some(ParachuteDef {
            min_pressure_atm: 0.04,
            deploy_altitude_m: 1000.0,
            canopy_area_m2: 50.0,
            drag_coefficient: 0.8,
            semi_deployed_fraction: 0.02,
            deploy_s: 2.0,
            max_deploy_q_pa: Some(5000.0),
            semi_animation: "semiDeploySmall".into(),
            full_animation: "fullyDeploySmall".into(),
            canopy_transform: "canopy".into(),
        })
    );

    // The optional keys: incidence 0, root offset at the origin, no
    // animations to pose; a pointed tip and a forward sweep are planforms.
    let bare = "part = \"aeroThing\"\ngroup = \"c.s\"\ndry_mass_kg = 10\n[wing]\nspan_m = 1\nroot_chord_m = 1\ntip_chord_m = 0\nsweep_deg = -30\nthickness_ratio = 0.06\n[parachute]\nmin_pressure_atm = 0.04\ndeploy_altitude_m = 1000\ncanopy_area_m2 = 50\ndrag_coefficient = 0.8\nsemi_deployed_fraction = 1\ndeploy_s = 2\n";
    let d = read_aero_part(bare);
    assert_eq!(d.problems, Vec::<String>::new());
    let p = &d.parts[0];
    let w = p.wing.as_ref().unwrap();
    assert_eq!((w.tip_chord_m, w.sweep_deg, w.incidence_deg, w.root_offset_m), (0.0, -30.0, 0.0, [0.0; 3]));
    let c = p.parachute.as_ref().unwrap();
    assert_eq!((c.semi_deployed_fraction, c.max_deploy_q_pa, c.semi_animation.as_str(), c.full_animation.as_str(), c.canopy_transform.as_str()), (1.0, None, "", "", ""));
    assert!(p.unused.is_empty() || p.unused.keys().all(|k| k == "wing.thickness_ratio"));

    // Each case changes one line of the example: what is wrong, the
    // place, and the words.
    let wrong: &[(&str, &str, &str, &str, &str)] = &[
        ("a negative span", "span_m = 4", "span_m = -4", "Parts/aero.toml:6:10", "`span_m = -4` is not a number above zero"),
        ("a root chord of nothing", "root_chord_m = 2", "root_chord_m = 0", "Parts/aero.toml:7:16", "`root_chord_m = 0` is not a number above zero"),
        ("a negative tip chord", "tip_chord_m = 1", "tip_chord_m = -1", "Parts/aero.toml:8:15", "`tip_chord_m = -1` is not a number of at least 0"),
        ("a sweep past 80°", "sweep_deg = 25", "sweep_deg = 80", "Parts/aero.toml:9:13", "`sweep_deg = 80` is not a number between -80 and 80"),
        ("an incidence that is not a number", "incidence_deg = 0", "incidence_deg = nan", "Parts/aero.toml:10:17", "`incidence_deg = NaN` is not a finite number"),
        ("a root offset that is not a point", "root_offset_m = [0, 0, 0]", "root_offset_m = [0, 0]", "Parts/aero.toml:12:17", "invalid length 2"),
        ("an unknown key", "span_m = 4", "span_m = 4\nwingspan_m = 4", "Parts/aero.toml:7:1", "unknown field `wingspan_m`"),
        ("an unknown key in a control surface", "spoiler = false", "spoiler = false\nflaps = 2", "Parts/aero.toml:19:1", "unknown field `flaps`"),
        ("a control surface of no chord", "chord_fraction = 0.3", "chord_fraction = 0", "Parts/aero.toml:15:18", "`chord_fraction = 0`"),
        ("no semi-deployed drag", "semi_deployed_fraction = 0.02", "semi_deployed_fraction = 0", "Parts/aero.toml:25:26", "`semi_deployed_fraction = 0` is not a number above 0 and at most 1"),
        ("more than full drag semi-deployed", "semi_deployed_fraction = 0.02", "semi_deployed_fraction = 1.5", "Parts/aero.toml:25:26", "`semi_deployed_fraction = 1.5`"),
        ("a canopy of no area", "canopy_area_m2 = 50", "canopy_area_m2 = 0", "Parts/aero.toml:23:18", "`canopy_area_m2 = 0` is not a number above zero"),
        ("a parachute that never opens", "deploy_altitude_m = 1000", "deploy_altitude_m = -1", "Parts/aero.toml:22:21", "`deploy_altitude_m = -1` is not a number above zero"),
        ("a tearing load of nothing", "max_deploy_q_pa = 5000", "max_deploy_q_pa = 0", "Parts/aero.toml:27:19", "`max_deploy_q_pa = 0` is not a number above zero"),
        ("an animation that is not a name", "semi_animation = \"semiDeploySmall\"", "semi_animation = \"\"", "Parts/aero.toml:28:18", "`semi_animation = \"\"` is not a name"),
        ("an unknown key in a parachute", "deploy_s = 2", "deploy_s = 2\nopen_s = 1", "Parts/aero.toml:27:1", "unknown field `open_s`"),
        ("a strength of nothing", "max_force_n = 200000", "max_force_n = -1", "Parts/aero.toml:33:15", "`max_force_n = -1` is not a number above zero"),
        ("an unknown key in [aero]", "max_force_n = 200000", "max_force_n = 200000\nmax_heat_k = 2000", "Parts/aero.toml:34:1", "unknown field `max_heat_k`"),
    ];
    for (what, from, to, at, words) in wrong {
        assert!(AERO_EXAMPLE.contains(from), "{what}: the case changes the file");
        let d = read_aero_part(&AERO_EXAMPLE.replacen(from, to, 1));
        assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
        assert!(d.problems[0].starts_with(&format!("{at}: ")) && d.problems[0].contains(words), "{what}: {}", d.problems[0]);
        assert!(d.parts.is_empty(), "{what}: a wrong definition is not used");
    }
}

/// What the aerodynamics does not act on yet is read, checked and kept as
/// written: the section's thickness (FAR's fixed 4.8 %), a wing's and a
/// part's strength (AERO-17), control surfaces (AERO-13) and a canopy's
/// tearing load.
#[test]
fn unused_aero_attributes_are_kept() {
    let d = read_aero_part(AERO_EXAMPLE);
    assert_eq!(d.problems, Vec::<String>::new());
    let p = &d.parts[0];
    let paths = ["aero.max_force_n", "parachute.max_deploy_q_pa", "wing.control", "wing.max_load_pa", "wing.thickness_ratio"];
    for path in paths {
        assert!(defs::UNUSED_ATTRIBUTES.contains(&path), "{path} is listed as unused");
    }
    assert_eq!(p.unused.keys().map(String::as_str).collect::<Vec<_>>(), paths);
    assert_eq!(p.unused["wing.thickness_ratio"].as_float(), Some(0.08));
    assert_eq!(p.unused["wing.max_load_pa"].as_integer(), Some(20_000));
    assert_eq!(p.unused["wing.control"]["chord_fraction"].as_float(), Some(0.3));
    assert_eq!(p.unused["wing.control"]["spoiler"].as_bool(), Some(false));
    assert_eq!(p.unused["parachute.max_deploy_q_pa"].as_integer(), Some(5000));
    assert_eq!(p.unused["aero.max_force_n"].as_integer(), Some(200_000));
    assert!(p.inert.is_empty(), "the wing and the parachute are simulated, not inert");
}

/// The fixture has a nose cone, a fin and a parachute to build aero
/// models from (plan Decision 16): test data, not design.
#[test]
fn the_fixture_catalogue_has_the_aero_fixture_parts() {
    let c = Catalog::builtin();
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]));
    let part = |name: &str| c.part(name).unwrap_or_else(|| panic!("{name} is in the fixture"));

    let nose = part("fixtureNoseCone");
    assert_eq!((nose.dry_mass, nose.wing.is_none(), nose.parachute.is_none()), (50.0, true, true));

    let fin = part("fixtureFin");
    assert_eq!(fin.dry_mass, 20.0);
    let w = fin.wing.as_ref().expect("the fin is a wing");
    assert_eq!((w.span_m, w.root_chord_m, w.tip_chord_m, w.sweep_deg, w.incidence_deg, w.root_offset_m), (1.0, 1.0, 0.5, 30.0, 0.0, [0.0; 3]));
    assert_eq!(fin.unused["wing.thickness_ratio"].as_float(), Some(0.06));

    let chute = part("fixtureChute");
    assert_eq!(chute.dry_mass, 100.0);
    let p = chute.parachute.as_ref().expect("the chute is a parachute");
    assert_eq!(
        (p.min_pressure_atm, p.deploy_altitude_m, p.canopy_area_m2, p.drag_coefficient, p.semi_deployed_fraction, p.deploy_s, p.max_deploy_q_pa),
        (0.04, 1000.0, 50.0, 0.8, 0.02, 2.0, Some(5000.0))
    );
    assert_eq!((p.semi_animation.as_str(), p.full_animation.as_str(), p.canopy_transform.as_str()), ("", "", ""));
}
