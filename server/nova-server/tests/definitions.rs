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
    close, copy_dir, extracted_definitions, fixture_gamedata, fixture_part_files, ksp_nodes, loaded_parts, server_args, shipped_definitions,
    payload_catalog, shipped_part_files, slice_definitions, STRUCTURE, stock_catalog, stock_definitions, stock_shaped_gamedata, TestServer, SLICE_PARTS,
};
use nova_proto::control as cp;
use nova_scripted_client::client::DT;
use nova_scripted_client::ScriptedClient;
use nova_server::catalog::{Catalog, Console, CraftDef, CraftPart, DecouplerDef, NodeKind, FIXTURE_CONFIGS, FIXTURE_DEFINITIONS, G0, TIER_BAC, TIER_MLI};
use nova_server::crafts::MUN_ROCKET;
use nova_server::defs;
use nova_server::meshes::ShapeKey;
use nova_server::world::{tank_feeds_stage, Kinematics, Situation, World};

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
        // Stock's: Kerbin's sea and its highest ground.
        ocean: Some(name == "Kerbin"),
        highest_terrain_m: Some(if name == "Kerbin" { 6_767.0 } else { 0.0 }),
        lattice: (name == "Kerbin").then(|| nova_scripted_client::ground::lattice_to_proto(&nova_sim::QuadLattice::cube(9))),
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
/// Focus 1); and a vessel of them has nothing to collide with, so it stays
/// on rails, with a warning (design §5.2). Every other warning is one
/// these tests are about.
fn shapeless(warning: &str) -> bool {
    warning.contains("has no shape for the air") || warning.contains("has no part with a collider")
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
    let simulated = format!("{} parts simulated (0 stand-ins), {} resources, {} crafts", fixture_part_files(), builtin.resources().count(), builtin.crafts().count());
    assert!(server.process.log_text().contains(&simulated), "{}", server.process.log_text());
    no_warnings(&server);
}

#[test]
fn the_fixture_parts_are_what_their_definition_files_say() {
    let c = Catalog::builtin();
    assert_eq!((c.problems(), c.warnings()), (&[] as &[String], &[] as &[String]));
    // One part per file, each read from its own.
    assert_eq!(c.parts().count(), fixture_part_files());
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
    assert_eq!((cell.watts, cell.waste_heat_w, cell.start_below, cell.stop_above), (50.0, 55.0, 0.20, 0.80));
    assert_eq!(cell.reactants, vec![("Liquid Hydrogen".to_string(), 1.25e-5), ("Liquid Oxygen".to_string(), 5.8e-6)]);
    assert_eq!(part("decoupler").decoupler, Some(DecouplerDef { ejection_impulse: 500.0, explosive_node: nova_server::catalog::ExplosiveNode::Stack("top") }));
    assert!(part("boosterTank").decoupler.is_none() && !part("boosterTank").command);
    // A pod with Flight Controls and a Remote Console (CREW-8).
    let pod = part("crewPod");
    assert_eq!((pod.title.as_str(), pod.dry_mass, pod.command, pod.probe.is_none()), ("Fixture Crew Pod", 1000.0, true, true));
    let seats: Vec<(Option<Console>, f64)> = pod.seats.iter().map(|s| (s.console, s.remote_command_bytes_per_s)).collect();
    assert_eq!(seats, vec![(Some(Console::Flight), 0.0), (Some(Console::Remote), 200.0)]);

    let hydrogen = c.resource("Liquid Hydrogen").unwrap();
    assert_eq!((hydrogen.density, hydrogen.boiloff_per_second), (0.07, 5.0e-6));
    assert_eq!(c.resource("Electric Charge").unwrap().density, 0.0);
    assert_eq!(c.resources().filter(|r| !r.fluid).map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["Electric Charge", "Solid Propellant"]);

    // A solid motor, whose tank holds only its grain; and a tank volume
    // with room to spare beyond its default loadout.
    let solid = part("solidBooster");
    assert!(solid.engine.as_ref().is_some_and(|e| e.solid && e.chemistry == "srb"));
    assert_eq!(solid.tank_volume.as_ref().and_then(|v| v.holds.clone()), Some(vec!["Solid Propellant".to_string()]));
    assert!(!part("boosterEngine").engine.as_ref().unwrap().solid);
    let service = part("serviceTank");
    assert_eq!((service.tank_volume.as_ref().map(|v| v.volume), nova_server::defs::tank_footprint(&service.tanks)), (Some(400.0), 300.0));

    // No KSP has these parts, so nobody knows their attach nodes: a
    // fixture craft is placed only where it says where its parts are, and
    // the slice, stacked from stock's nodes, is not offered.
    assert!(c.parts().all(|p| p.attach_nodes.is_empty() && p.surface_node.is_none()));
    assert!(c.crafts().all(|c| c.name != "slice"), "the slice needs stock's parts");
}

#[test]
fn a_kerbal_weighs_what_novas_data_says() {
    // CREW-16: Crew/kerbal.toml, in what Nova ships and in the fixture.
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    assert_eq!(shipped.kerbal_mass_kg(), 45.0);
    assert_eq!(Catalog::builtin().kerbal_mass_kg(), 45.0);
    assert_eq!(std::fs::read_to_string(shipped_definitions().join("Crew/kerbal.toml")).unwrap(), FIXTURE_DEFINITIONS.iter().find(|(p, _)| *p == "Nova/Data/Crew/kerbal.toml").unwrap().1);

    // Definitions with no crew file: kerbals weigh nothing, and the server
    // says so once; games proceed.
    let definitions = copy_dir(&slice_definitions(), "no-crew");
    std::fs::remove_file(definitions.join("Crew/kerbal.toml")).unwrap();
    let c = Catalog::from_dirs(Some(&stock_shaped_gamedata()), &[definitions, extracted_definitions()]);
    assert_eq!(c.problems(), &[] as &[String]);
    assert_eq!(c.kerbal_mass_kg(), 0.0);
    // (The stock-shaped install has no model files: its parts' shapeless
    // warnings are not about the crew.)
    let warnings = definition_warnings(c.warnings());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("no file gives a kerbal's mass"), "{}", warnings[0]);
    assert!(c.craft("slice").is_some());
}

#[test]
fn therm_7_a_part_that_burns_the_coolant_is_refused() {
    let resources = "[[resource]]\nname = \"Fuel\"\ndensity_kg_per_l = 1\n[[resource]]\nname = \"Coolant\"\ndensity_kg_per_l = 0.5\ncoolant = { specific_heat_j_per_kg_k = 1000, swing_k = 20, evaporation_j_per_kg = 300000 }\n";
    let groups = std::fs::read_to_string(shipped_definitions().join("Parts/groups.toml")).unwrap();
    let head = format!("part = \"thing\"\ngroup = \"tanks.xenon\"\ndry_mass_kg = 1\n{STRUCTURE}");
    let read = |body: &str| {
        defs::read(&[
            defs::SourceFile { path: "groups.toml".into(), text: groups.clone() },
            defs::SourceFile { path: "r.toml".into(), text: resources.into() },
            defs::SourceFile { path: "thing.toml".into(), text: format!("{head}\n{body}") },
        ])
    };
    for (what, body) in [
        ("an engine", "[engine]\nthrust_n = 1\nisp_s = 300\n[[engine.propellant]]\nresource = \"Fuel\"\nratio = 1\n[[engine.propellant]]\nresource = \"Coolant\"\nratio = 1\n"),
        ("RCS", "[rcs]\nthrust_n = 1\nisp_s = 230\n[[rcs.propellant]]\nresource = \"Coolant\"\nratio = 1\n"),
        ("a fuel cell", "[fuel_cell]\npower_w = 50\nwaste_heat_w = 55\nstart_below = 0.2\nstop_above = 0.8\n[[fuel_cell.reactant]]\nresource = \"Coolant\"\nrate_l_per_s = 0.001\n"),
    ] {
        // The same part burning something else is sound.
        assert_eq!(read(&body.replace("Coolant", "Fuel")).problems, Vec::<String>::new(), "{what}");
        let text = format!("{head}\n{body}");
        let line = 1 + text.lines().position(|l| l.contains("Coolant")).unwrap();
        let d = read(body);
        assert_eq!(d.problems, vec![format!("thing.toml:{line}:12: \"Coolant\" is the coolant: nothing can burn it")], "{what}");
        assert!(d.parts.is_empty(), "{what}");
    }
    // A tank can be loaded with it.
    assert_eq!(read("[[tank]]\nresource = \"Coolant\"\ncapacity_l = 10\n").problems, Vec::<String>::new());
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

    // The resources that are designed, with their densities; boil-off a day.
    let expected = [
        ("Ammonia", "NH3", 0.6, 0.0),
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
    for (name, abbreviation, density, boiloff) in expected {
        let r = shipped.resource(name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!((r.abbreviation.as_str(), r.density), (abbreviation, density), "{name}");
        assert!(close(r.boiloff_per_second * 86_400.0, boiloff, 1e-15), "{name}: {} a day", r.boiloff_per_second * 86_400.0);
    }

    // One of them is the coolant (THERM-7), a storable any tank volume can
    // hold: 113 kJ and 720 kJ a litre.
    let coolants: Vec<_> = shipped.resources().filter_map(|r| Some((r, r.coolant?))).collect();
    let [(ammonia, coolant)] = coolants[..] else { panic!("{coolants:?}") };
    assert!(ammonia.name == "Ammonia" && ammonia.fluid && ammonia.boiloff_per_second == 0.0);
    assert!(close(coolant.held_j_per_l, 112_800.0, 1e-9) && close(coolant.evaporation_j_per_l, 720_000.0, 1e-9), "{coolant:?}");

    // One file per part, in the directory of where the part comes from.
    let stock = shipped.parts().filter(|p| p.file.contains("/Parts/Stock/")).count();
    let restock = shipped.parts().filter(|p| p.file.contains("/Parts/Restock/")).count();
    let nova = shipped.parts().filter(|p| p.file.contains("/Parts/Nova/")).count();
    assert_eq!(
        (stock, restock, nova, shipped.parts().count()),
        (shipped_part_files("Stock"), shipped_part_files("Restock"), shipped_part_files("Nova"), shipped_part_files(""))
    );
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

    // What is simulated of them today, and what is carried inert: every
    // part has exactly what its own file declares, none dropped and none
    // made up, so the counts are the files' and no test states them.
    for p in shipped.parts() {
        let file = shipped_definitions().join(&p.file[p.file.find("Parts/").unwrap()..]);
        let doc: toml::Table = std::fs::read_to_string(&file).unwrap().parse().unwrap();
        let declares = |path: &str| declares(&doc, path);
        let simulated = [
            ("engine", p.engine.is_some()),
            ("tank_volume", !p.tanks.is_empty()),
            ("battery", p.battery.is_some()),
            ("evaporator", p.evaporator.is_some()),
            ("command", p.command),
            ("decoupler", p.decoupler.is_some()),
            ("fuel_cell", p.fuel_cell.is_some()),
            ("solar", p.solar.is_some()),
            ("solar.deploy_animation", p.solar.as_ref().is_some_and(|s| s.deploy.is_some())),
            ("rtg", p.generator_watts > 0.0 && p.rtg_half_life.is_some() && p.rtg_heat.is_some()),
            ("light", p.light_watts > 0.0),
            ("antenna", p.antenna.is_some()),
            ("load.test_power_w", p.test_load_watts > 0.0),
            ("seat", !p.seats.is_empty()),
            ("radiator", p.radiator.is_some()),
            ("radiator.deploy_animation", p.radiator.as_ref().is_some_and(|r| r.deploy.is_some())),
            ("probe", p.probe.is_some()),
            ("reaction_wheel", p.wheel.is_some()),
            ("rcs", p.rcs.is_some()),
            ("engine.gimbal", p.engine.as_ref().is_some_and(|e| e.gimbal.is_some())),
            ("data_storage", p.data_storage_bytes.is_some()),
            ("thermometer", p.thermometer_watts.is_some()),
        ];
        for (path, has) in simulated {
            assert_eq!(has, declares(path), "{}: {path}", p.name);
        }
        for kind in defs::INERT_COMPONENTS {
            assert_eq!(p.inert.contains_key(*kind), declares(kind), "{}: {kind}", p.name);
        }
        // Every antenna is simulated (COMM-2), and the RTG decays (POW-13),
        // by the rows above; and every command part has a test load
        // (POW-21), every fuel cell a manifold (POW-16).
        assert!(!p.command || p.test_load_watts > 0.0, "{}: a command part with no test load (POW-21)", p.name);
        assert!(p.fuel_cell.as_ref().is_none_or(|c| c.manifold.is_some()), "{}: a fuel cell with no manifold (POW-16)", p.name);
    }
    let cupola = shipped.part("cupola").unwrap();
    assert!(!cupola.command && cupola.test_load_watts > 0.0, "the cupola is not a command part (CMD-1) and has a test load (POW-21)");
}

#[test]
fn pow_14_a_fuel_cells_power_and_heat_are_the_energy_of_its_hydrogen() {
    // Burnt to water vapour, hydrogen gives 120 MJ/kg.
    let hydrogen_j_per_kg = 120.0e6;
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    for catalog in [&shipped, Catalog::builtin()] {
        let density = catalog.resource("Liquid Hydrogen").unwrap().density;
        let mut cells = 0;
        for p in catalog.parts() {
            let Some(cell) = &p.fuel_cell else { continue };
            let litres: f64 = cell.reactants.iter().filter(|r| r.0 == "Liquid Hydrogen").map(|r| r.1).sum();
            let burnt = litres * density * hydrogen_j_per_kg;
            let given = cell.watts + cell.waste_heat_w;
            assert!((given - burnt).abs() <= 0.01 * burnt, "{}: {given} W of power and heat from {burnt} W of hydrogen", p.name);
            cells += 1;
        }
        assert!(cells > 0, "there is a fuel cell to check");
    }
}

/// Whether a definition file declares `path` (dotted): a table, a key, or
/// an array of tables with at least one entry; `command` is a flag.
fn declares(doc: &toml::Table, path: &str) -> bool {
    let mut value = None::<&toml::Value>;
    let mut table = Some(doc);
    for key in path.split('.') {
        value = table.and_then(|t| t.get(key));
        table = match value {
            Some(toml::Value::Table(t)) => Some(t),
            Some(toml::Value::Array(a)) => a.first().and_then(|v| v.as_table()),
            _ => None,
        };
    }
    match value {
        None => false,
        Some(toml::Value::Boolean(b)) => *b,
        Some(toml::Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    }
}

#[test]
fn the_shipped_definitions_of_the_slices_seven_parts_are_novas_design_for_them() {
    // On an install shaped like stock's, with the extracted attach nodes.
    let c = stock_catalog();
    assert_eq!((c.problems(), definition_warnings(c.warnings())), (&[] as &[String], Vec::new()));
    // No model files there: each part has no shape, and says so.
    assert_eq!(c.warnings().len(), SLICE_PARTS.len(), "{:?}", c.warnings());
    for name in SLICE_PARTS {
        assert!(c.part(name).unwrap().shapes.is_empty());
        assert!(c.warnings().iter().any(|w| shapeless(w) && w.contains(&format!("{name:?}"))), "{name}");
    }
    assert_eq!(c.parts().count(), SLICE_PARTS.len(), "the strut has a PART config and no definition: it is not simulated");
    assert!(c.part("strutCube").is_none());
    let part = |name: &str| c.part(name).unwrap();

    // Dry masses are stock's: the old design left them alone.
    let dry: Vec<f64> = SLICE_PARTS.iter().map(|n| part(n).dry_mass).collect();
    assert_eq!(dry, vec![100.0, 10.0, 62.5, 500.0, 40.0, 250.0, 1500.0]);
    assert_eq!(dry.iter().sum::<f64>(), SLICE_DRY);
    let core = part("probeCoreOcto.v2");
    // The old patch's battery: 100 Wh, a core's class, not stock's 10 units at 9 kJ (part-data.md §7).
    assert_eq!((core.battery, core.load_watts, core.command), (Some(360_000.0), 5.0, true));
    assert!(core.inert.is_empty());
    assert_eq!(core.data_storage_bytes, Some(102_400.0), "its data storage (science.md SCI-2)");
    assert!(core.antenna.is_some(), "probe core internal antenna is simulated (COMM-2)");
    let wheel = core.wheel.as_ref().unwrap();
    assert_eq!((wheel.torque_nm, wheel.power_w), ([300.0; 3], 15.0));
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
    let gimbal = booster.gimbal.as_ref().unwrap();
    assert_eq!((gimbal.range_deg, gimbal.transform.as_str()), (3.0, "Gimbal"));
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

/// A real install's GameData, where there is one.
fn stock_gamedata() -> Option<PathBuf> {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if !dir.is_dir() {
        eprintln!("no KSP install at {}: skipped", dir.display());
        return None;
    }
    Some(dir)
}

#[test]
fn a_real_ksp_install_has_every_part_the_shipped_definitions_name() {
    let Some(dir) = stock_gamedata() else { return };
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
    // Every ReStock definition is a warning on an install without ReStock
    // Plus, every one of Nova's on an install without its built parts, and
    // every stock definition is used.
    let expected_warnings =
        if restock { 0 } else { shipped_part_files("Restock") } + if nova_parts { 0 } else { shipped_part_files("Nova") };
    assert_eq!(c.warnings().len(), expected_warnings);
    assert_eq!(c.parts().filter(|p| p.file.contains("/Parts/Stock/")).count(), shipped_part_files("Stock"));
    // The real configs give the titles the stock-shaped fixture was written
    // with, and nothing else is taken from them: the slice's seven parts
    // are the same in both catalogues, but for where their files were read.
    let shaped = stock_catalog();
    for name in SLICE_PARTS {
        let (mut real, mut fixture) = ((**c.part(name).unwrap()).clone(), (**shaped.part(name).unwrap()).clone());
        real.file.clear();
        fixture.file.clear();
        // The shapes and colliders are assembled from the install's `.mu` models, which
        // the stock-shaped fixture (configs only) has none of; what they
        // are is `tests/meshes.rs`'s to check against the install.
        real.shapes.clear();
        fixture.shapes.clear();
        real.colliders.clear();
        fixture.colliders.clear();
        assert_eq!(real, fixture);
    }
    assert_eq!(c.craft("slice").unwrap(), shaped.craft("slice").unwrap());
    assert!(c.parts().all(|p| !p.title.is_empty() && !p.title.starts_with('#')), "stock's dictionary has every stock title");
}

/// THERM-2: which way stock's fixed radiators face, from their own models
/// and attach nodes: the two flat panels outward, away from what they are
/// mounted on, and the edge panel, which stands on its edge, to either side.
/// What KSP itself reports is checked in KSP (`full/radiator`).
#[test]
fn therm_2_stocks_flat_radiators_face_outward_and_the_edge_panel_sideways() {
    let Some(dir) = stock_gamedata() else { return };
    let mut c = Catalog::from_dirs(Some(&dir), &[shipped_definitions()]);
    let names = ["radPanelSm", "radPanelLg", "radPanelEdge"];
    let v = |v: &[f64]| Some(cp::Vec3d { x: v[0], y: v[1], z: v[2] });
    let mut outward = std::collections::BTreeMap::new();
    let loaded: Vec<cp::LoadedPart> = names
        .iter()
        .map(|name| {
            let config = std::fs::read(dir.join(format!("Squad/Parts/Thermal/RadiatorPanels/{name}.cfg"))).unwrap();
            let parsed = ksp_cfg::parse_bytes(&config);
            let part = parsed.root.node("PART").unwrap();
            // Where it attaches, and which way of the part's own stock's
            // editor turns away from the surface (EditorLogic: it turns the
            // part by LookRotation(surface normal) * LookRotation(node)).
            let node = ksp_cfg::numbers(part.get("node_attach").unwrap()).unwrap();
            outward.insert(*name, [-node[3], -node[4], node[5]]);
            let (min, max) = c.shape(name, nova_server::meshes::ShapeKey::Fixed).unwrap().bounds().unwrap();
            cp::LoadedPart {
                name: name.to_string(),
                surface_node: Some(cp::AttachNode { id: "srfAttach".into(), kind: cp::NodeKind::Surface as i32, position: v(&node[..3]), orientation: v(&node[3..6]), size: 1 }),
                bounds: Some(cp::Bounds { min: v(&min), max: v(&max) }),
                ..Default::default()
            }
        })
        .collect();
    c.accept_report(&loaded, &[], &Default::default()).unwrap();
    for name in names {
        let r = c.part(name).unwrap().radiator.clone().unwrap();
        let normal = r.normal.unwrap_or_else(|| panic!("{name} faces no way"));
        let along: f64 = (0..3).map(|i| normal[i] * outward[name][i]).sum();
        match r.faces {
            nova_server::thermal::Faces::One => assert!(along > 0.99, "{name} faces {normal:?}, and outward is {:?}", outward[name]),
            _ => assert!(along.abs() < 0.01, "{name}'s broad faces look along {normal:?}, and outward is {:?}", outward[name]),
        }
    }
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
        defs::SourceFile { path: "Data/Parts/thing.toml".into(), text: format!("part = \"thing\"\n{part_body}dry_mass_kg = 1\n{STRUCTURE}") },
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
            .map(|n| defs::SourceFile { path: format!("Data/Parts/{n}.toml"), text: format!("part = \"{n}\"\ngroup = \"tanks.xenon\"\ndry_mass_kg = 1\n{STRUCTURE}") })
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
    assert_eq!(shipped.parts().count(), shipped_part_files(""), "every file read");
}

/// Every shipped part states its strength: what its joints stand before they
/// break and the speed of impact it stands (specs/architecture.md D34, §5.6;
/// the rule in `nova_physics::loads`). Checked on every file shipped.
#[test]
fn every_shipped_part_has_structure() {
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    assert_eq!(shipped.problems(), &[] as &[String]);
    assert_eq!(shipped.parts().count(), shipped_part_files(""), "every file read");
    for p in shipped.parts() {
        let s = &p.structure;
        assert!(s.breaking_force_kn > 0.0 && s.breaking_force_kn.is_finite(), "{}: breaking_force_kn = {}", p.file, s.breaking_force_kn);
        assert!(s.breaking_torque_knm > 0.0 && s.breaking_torque_knm.is_finite(), "{}: breaking_torque_knm = {}", p.file, s.breaking_torque_knm);
        assert!(s.crash_tolerance_m_s > 0.0 && s.crash_tolerance_m_s.is_finite(), "{}: crash_tolerance_m_s = {}", p.file, s.crash_tolerance_m_s);
    }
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
                text: format!("part = \"thing\"\ngroup = \"payload.payload\"\ndry_mass_kg = 0\n[shape]\n{shape}\n{STRUCTURE}"),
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
    // The tick that ran the tank dry ends within a tick of it.
    assert!(late.abs() <= DT, "thrust ended {late} s after the analytic depletion time");
    let rp1_left = BOOSTER_RP1 - rp1_flow * burn;
    assert!(rp1_left > 0.0 && rp1_left < 0.01, "what the boiled oxygen would have burnt: {rp1_left} L");
    let after = SLICE_DRY + rp1_left * RP1 + UPPER_METHANE * METHANE + UPPER_LOX * LOX - slice_boiloff(false) * (c.ut - launched);
    assert!(close(c.mass(&c.vessels[&v]).unwrap(), after, 1e-5), "{} vs {after}; rp1_left {rp1_left}", c.mass(&c.vessels[&v]).unwrap());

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
    assert_eq!(install.parts.len(), SLICE_PARTS.len() - 1);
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
    std::fs::write(definitions.join("Parts/ghost.toml"), format!("part = \"ghostPart\"\ngroup = \"structural.separation\"\ndry_mass_kg = 1\n{STRUCTURE}")).unwrap();
    // And one that names a part by its config name, not by KSP's.
    std::fs::write(definitions.join("Parts/underscore.toml"), format!("part = \"Decoupler_1\"\ngroup = \"structural.separation\"\ndry_mass_kg = 1\n{STRUCTURE}")).unwrap();
    let dirs = [definitions.clone(), extracted_definitions()];
    let c = Catalog::from_dirs(Some(&stock_shaped_gamedata()), &dirs);
    assert_eq!(c.problems(), &[] as &[String], "a missing part is not a wrong file");
    let warnings = definition_warnings(c.warnings());
    assert_eq!(warnings.len(), 2, "{:?}", c.warnings());
    assert!(warnings[0].ends_with("Parts/ghost.toml: defines part \"ghostPart\", which no PART config defines; the definition is not used"), "{}", warnings[0]);
    assert!(warnings[1].contains("Parts/underscore.toml: defines part \"Decoupler_1\", which no PART config defines (KSP's name for it is \"Decoupler.1\")"), "{}", warnings[1]);
    assert!(c.part("ghostPart").is_none() && c.part("Decoupler_1").is_none());
    assert_eq!(c.parts().count(), SLICE_PARTS.len(), "the rest are in use");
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
    args.extend(common::DEV_ON_FREE_PORTS);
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
    assert_eq!(bare.parts().count(), SLICE_PARTS.len());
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

    // THERM-2: which way a fixed radiator faces is KSP's box and surface
    // node, and until it has said, nothing.
    let mut c = Catalog::from_dirs(None, &[shipped_definitions()]);
    let normal = |c: &Catalog, name: &str| c.part(name).unwrap().radiator.as_ref().unwrap().normal;
    let names = ["radPanelLg", "radPanelEdge", "foldingRadSmall"];
    assert!(names.iter().all(|n| normal(&c, n).is_none()));
    let radiators: Vec<cp::LoadedPart> = names
        .iter()
        .map(|name| cp::LoadedPart {
            name: name.to_string(),
            surface_node: Some(cp::AttachNode { id: "srfAttach".into(), kind: 0, position: Some(cp::Vec3d::default()), orientation: Some(cp::Vec3d { x: 0.0, y: 0.0, z: -1.0 }), size: 1 }),
            bounds: Some(cp::Bounds { min: Some(cp::Vec3d { x: -0.5, y: -1.0, z: -0.1 }), max: Some(cp::Vec3d { x: 0.5, y: 1.0, z: 0.0 }) }),
            ..Default::default()
        })
        .collect();
    c.accept_report(&radiators, &[], &Default::default()).unwrap();
    assert_eq!(normal(&c, "radPanelLg"), Some([0.0, 0.0, -1.0]), "away from where it attaches");
    assert_eq!(normal(&c, "radPanelEdge").map(|n| n.map(f64::abs)), Some([0.0, 0.0, 1.0]));
    assert_eq!(normal(&c, "foldingRadSmall"), None, "edge-on to the sun");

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
    assert_eq!((install.parts.len(), install.warnings.len(), install.problems.len()), (0, fixture_part_files(), 0), "{:?}", install.warnings);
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
    assert_eq!(result.install.unwrap().parts.len(), SLICE_PARTS.len());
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
    std::fs::write(gamedata.join("Nova/Data/Parts/rtg.toml"), format!("part = \"rtg\"\ngroup = \"power.generation\"\ndry_mass_kg = 80\n[generator]\npower_watts = 40\n{STRUCTURE}")).unwrap();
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
        defs::SourceFile { path: "Parts/aero.toml".into(), text: format!("{text}{STRUCTURE}") },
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
/// part's strength (AERO-17) and control surfaces (AERO-13). A canopy's
/// strength is used: it travels in the model (AERO-17).
#[test]
fn unused_aero_attributes_are_kept() {
    let d = read_aero_part(AERO_EXAMPLE);
    assert_eq!(d.problems, Vec::<String>::new());
    let p = &d.parts[0];
    let paths = ["aero.max_force_n", "wing.control", "wing.max_load_pa", "wing.thickness_ratio"];
    for path in paths {
        assert!(defs::UNUSED_ATTRIBUTES.contains(&path), "{path} is listed as unused");
    }
    assert_eq!(p.unused.keys().map(String::as_str).collect::<Vec<_>>(), paths);
    assert_eq!(p.unused["wing.thickness_ratio"].as_float(), Some(0.08));
    assert_eq!(p.unused["wing.max_load_pa"].as_integer(), Some(20_000));
    assert_eq!(p.unused["wing.control"]["chord_fraction"].as_float(), Some(0.3));
    assert_eq!(p.unused["wing.control"]["spoiler"].as_bool(), Some(false));
    assert!(!defs::UNUSED_ATTRIBUTES.contains(&"parachute.max_deploy_q_pa"), "a canopy's strength is used");
    assert_eq!(p.parachute.as_ref().and_then(|c| c.max_deploy_q_pa), Some(5000.0));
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
    assert_eq!((p.semi_animation.as_str(), p.full_animation.as_str(), p.canopy_transform.as_str()), ("", "", "canopy"), "its canopy is the model's `canopy` object");
}

// ---- Bodies: each body's air in Nova's data (aero plan Task 11, D29) ------------

/// Stock's air at the altitudes the `bodies` test hook samples (0, 1, 5,
/// 10, 20 and 40 km, half the depth, 1 m below the top): stock KSP
/// 1.12.5's `CelestialBody.GetPressure` (× 1000, Pa), `GetTemperature`
/// (K), `GetDensity` (kg/m³) and `GetSpeedOfSound` (m/s), read from a
/// running game with the debug channel on 2026-12-16 (every number
/// printed with "R": nothing rounded).
const STOCK_AIR: &[(&str, f64, f64, f64, f64, f64)] = &[
    ("Sun", 0.0, 16000.0, 5840.0, 0.0007249286157282296, 5617.982478910309),
    ("Sun", 1000.0, 15444.319725036621, 5577.60205078125, 0.0007326716148406234, 5490.32077912833),
    ("Sun", 5000.0, 8300.000190734863, 4823.06640625, 0.00045534751272986685, 5105.468225143991),
    ("Sun", 10000.0, 680.0000071525574, 4465.0, 4.029726412459255e-05, 4912.297812953407),
    ("Sun", 20000.0, 256.530225276947, 4324.361328125, 1.569656690363382e-05, 4834.314989232033),
    ("Sun", 40000.0, 241.470605134964, 4085.89208984375, 1.5637433857700864e-05, 4699.129386647534),
    ("Sun", 300000.0, 131.47719204425812, 5841.9453125, 5.9549900609232554e-06, 5618.91808007456),
    ("Sun", 599999.0, -5.4569682106375694e-09, 9999.935546875, 0.0, 0.0),
    ("Kerbin", 0.0, 101324.99694824219, 288.1499938964844, 1.2249770572558254, 340.29716921006724),
    ("Kerbin", 1000.0, 87185.05096435547, 280.0265808105469, 1.084607837482932, 335.46611395081095),
    ("Kerbin", 5000.0, 45624.51171875, 247.56480407714844, 0.6420063122053469, 315.42308852735647),
    ("Kerbin", 10000.0, 17932.945251464844, 216.64999389648438, 0.28835196259614815, 295.0722508877357),
    ("Kerbin", 20000.0, 2546.128034591675, 221.55227661132812, 0.04003446156424372, 298.39197404115157),
    ("Kerbin", 40000.0, 78.98525893688202, 270.6499938964844, 0.0010166418766024146, 329.8018138486722),
    ("Kerbin", 35000.0, 174.53274130821228, 260.7145080566406, 0.0023320705310125385, 323.6917485283624),
    ("Kerbin", 69999.0, 1.1641532182693481e-07, 186.9459991455078, 2.1693215877030607e-12, 274.09878890944367),
    ("Eve", 0.0, 506625.0, 420.0, 6.238371388856237, 312.17514852011095),
    ("Eve", 1000.0, 463664.6728515625, 409.5423889160156, 5.855163787654651, 308.26421434039787),
    ("Eve", 5000.0, 316277.40478515625, 366.05780029296875, 4.4684036777584835, 291.43956809685073),
    ("Eve", 10000.0, 182072.44873046875, 315.31573486328125, 2.9862935031182762, 270.487066269855),
    ("Eve", 20000.0, 44334.922790527344, 257.17535400390625, 0.8915598651217199, 244.2802495393707),
    ("Eve", 40000.0, 3500.0, 190.22213745117188, 0.09515703177646608, 210.08943373417316),
    ("Eve", 45000.0, 1125.089406967163, 182.65847778320312, 0.03185525612862134, 205.87025328424656),
    ("Eve", 89999.0, 2.5727786123752594e-05, 249.99411010742188, 5.322388103329064e-10, 240.84551879923444),
    ("Duna", 0.0, 6755.000114440918, 233.0, 0.14993510888175884, 232.5153571035579),
    ("Duna", 1000.0, 6076.035976409912, 232.8000030517578, 0.13498056904370712, 232.41554520437225),
    ("Duna", 5000.0, 3774.068593978882, 226.3909912109375, 0.08621534054299011, 229.19400427840367),
    ("Duna", 10000.0, 1797.1301078796387, 209.7161407470703, 0.044318143838183395, 220.59192488719304),
    ("Duna", 20000.0, 240.9999966621399, 167.97836303710938, 0.007419892129325903, 197.4241851437081),
    ("Duna", 40000.0, 4.917612299323082, 150.0, 0.00016954966145539012, 186.560334317225),
    ("Duna", 25000.0, 91.7263776063919, 153.6999969482422, 0.0030864147357906463, 188.84722662737332),
    ("Duna", 49999.0, 1.862645149230957e-06, 159.99624633789062, 6.020800424695585e-11, 192.67642459464093),
    ("Jool", 0.0, 5066250.0, 200.0, 6.702622055284341, 1039.6543175498286),
    ("Jool", 1000.0, 4434429.19921875, 198.81546020507812, 5.901680341099616, 1036.5709655481169),
    ("Jool", 5000.0, 2620889.892578125, 194.0478973388672, 3.5737810773836545, 1024.0671480140397),
    ("Jool", 10000.0, 1519875.0, 188.03480529785156, 2.1387387440321692, 1008.0755606318099),
    ("Jool", 20000.0, 772776.123046875, 175.90988159179688, 1.1623892071143378, 975.0324771919425),
    ("Jool", 40000.0, 482627.99072265625, 152.9441680908203, 0.8349638912922057, 909.1602186759787),
    ("Jool", 100000.0, 73015.80810546875, 121.66053771972656, 0.15880174657207988, 810.8655123912026),
    ("Jool", 199999.0, -4.470348358154297e-05, 349.912841796875, 0.0, 0.0),
    ("Laythe", 0.0, 60794.99816894531, 277.0, 0.7645714041262083, 333.6482978398081),
    ("Laythe", 1000.0, 55430.01937866211, 265.5950927734375, 0.7270343896682974, 326.7074608402652),
    ("Laythe", 5000.0, 34494.56024169922, 208.46072387695312, 0.5764429623420846, 289.44173298769283),
    ("Laythe", 10000.0, 17786.05079650879, 206.0, 0.3007753758440717, 287.7283393986416),
    ("Laythe", 20000.0, 4782.405853271484, 228.33270263671875, 0.0729639407943934, 302.9235847979868),
    ("Laythe", 40000.0, 363.48921060562134, 202.16448974609375, 0.006263493347623804, 285.0371493763323),
    ("Laythe", 25000.0, 2671.47159576416, 229.33743286132812, 0.04057939654042794, 303.58932912253795),
    ("Laythe", 49999.0, 5.9604644775390625e-05, 214.0, 9.702782604705928e-10, 293.26208349386394),
];

/// Whether `ours` is KSP's figure `ksp`. KSP evaluates its curves in
/// `float`, so it is 1e-5 relative, and as near zero as a `float` can say
/// next to `scale`, the curve's largest value: 1 m below the top KSP's
/// pressure is rounding (Jool's and the Sun's are below zero there).
fn stock_close(ours: f64, ksp: f64, scale: f64) -> bool {
    (ours - ksp).abs() <= 1e-5 * ksp.abs() + f64::from(f32::EPSILON) * scale
}

/// AERO-2: the air the server evaluates is stock's, body by body: every
/// file in `data/Bodies` gives KSP's pressure, temperature, density and
/// speed of sound at the sampled altitudes, and every body stock gives
/// air has a file.
#[test]
fn stock_atmospheres_are_ksps() {
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    assert_eq!(shipped.problems(), &[] as &[String]);
    let air = shipped.atmospheres();
    let mut bodies: Vec<&str> = STOCK_AIR.iter().map(|s| s.0).collect();
    bodies.dedup();
    assert_eq!(air.keys().map(String::as_str).collect::<Vec<_>>(), {
        let mut sorted = bodies.clone();
        sorted.sort_unstable();
        sorted
    });
    for &(body, h, pa, k, kg_m3, m_s) in STOCK_AIR {
        let a = &air[body];
        let p0 = a.pressure_pa(0.0);
        let rho0 = a.density_kg_m3(0.0);
        let got = (a.pressure_pa(h), a.temperature_k(h), a.density_kg_m3(h), a.speed_of_sound_m_s(h));
        let at = format!("{body} at {h} m: ours {got:?}, KSP's {:?}", (pa, k, kg_m3, m_s));
        assert!(stock_close(got.0, pa, p0), "pressure, {at}");
        assert!(stock_close(got.1, k, 0.0), "temperature, {at}");
        assert!(stock_close(got.2, kg_m3, rho0), "density, {at}");
        assert!(stock_close(got.3, m_s, 0.0), "speed of sound, {at}");
    }
}

/// The fixture's Kerbin is stock's: `data/Bodies/Kerbin.toml`, the
/// fixture's copy and `nova_sim::fixtures::kerbin_atmosphere()` are the
/// same atmosphere, key for key.
#[test]
fn the_fixture_kerbin_is_stocks() {
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    let fixture = Catalog::builtin();
    let rust = nova_sim::fixtures::kerbin_atmosphere();
    assert_eq!(shipped.atmospheres()["Kerbin"], rust);
    assert_eq!(fixture.atmospheres()["Kerbin"], rust);
    assert_eq!(
        std::fs::read_to_string(shipped_definitions().join("Bodies/Kerbin.toml")).unwrap(),
        std::fs::read_to_string(fixture_gamedata().join("Nova/Data/Bodies/Kerbin.toml")).unwrap(),
        "the fixture's file is a copy of the shipped one"
    );
    assert_eq!(fixture.atmospheres().keys().collect::<Vec<_>>(), vec!["Kerbin"]);
}

const BODY: &str = r#"body = "Kerbin"

[atmosphere]
depth_m = 70000
molar_mass_kg_per_mol = 0.029
adiabatic_index = 1.4
pressure = [
  { altitude_m = 0, pa = 101325, in_pa_per_m = 0, out_pa_per_m = -10 },
  { altitude_m = 70000, pa = 0, in_pa_per_m = 0, out_pa_per_m = 0 },
]
temperature = [
  { altitude_m = 0, k = 288, in_k_per_m = 0, out_k_per_m = 0 },
  { altitude_m = 70000, k = 200, in_k_per_m = 0, out_k_per_m = 0 },
]
"#;

fn read_bodies(files: &[(&str, &str)]) -> defs::Definitions {
    defs::read(&files.iter().map(|(path, text)| defs::SourceFile { path: path.to_string(), text: text.to_string() }).collect::<Vec<_>>())
}

/// `path:line:column` of the first `needle` in `text`.
fn place_of(path: &str, text: &str, needle: &str) -> String {
    let offset = text.find(needle).unwrap_or_else(|| panic!("{needle:?} in {text}"));
    let line = text[..offset].matches('\n').count() + 1;
    let column = offset - text[..offset].rfind('\n').map_or(0, |i| i + 1) + 1;
    format!("{path}:{line}:{column}")
}

/// A body file is read strictly: each thing wrong with one is a problem
/// naming the file, line and column, and the body has no air from it.
#[test]
fn body_files_are_read_strictly() {
    let path = "Bodies/Kerbin.toml";
    let sound = read_bodies(&[(path, BODY)]);
    assert_eq!(sound.problems, Vec::<String>::new());
    assert_eq!(sound.bodies.len(), 1);
    let kerbin = &sound.bodies[0];
    assert_eq!((kerbin.name.as_str(), kerbin.file.as_str(), kerbin.atmosphere.depth_m), ("Kerbin", path, 70_000.0));
    assert_eq!(kerbin.atmosphere.pressure_pa(0.0), 101_325.0);
    assert_eq!(kerbin.atmosphere.pressure_curve_pa.keys[0].out_tangent, -10.0);

    // (what replaces what, where the problem is, what it says)
    let cases: &[(&str, &str, &str, &str)] = &[
        ("adiabatic_index = 1.4", "adiabatic_index = 1.4\ncolour = 1", "colour", "unknown field `colour`"),
        ("pa = 101325,", "pa = 101325, hpa = 1,", "hpa", "unknown field `hpa`"),
        ("body = \"Kerbin\"", "body = \"\"", "\"\"", "is not a name"),
        ("depth_m = 70000", "depth_m = 0", "0\nmolar", "`depth_m = 0` is not a number above zero"),
        ("depth_m = 70000", "depth_m = nan", "nan", "`depth_m = NaN` is not a number above zero"),
        ("molar_mass_kg_per_mol = 0.029", "molar_mass_kg_per_mol = -1", "-1", "`molar_mass_kg_per_mol = -1` is not a number above zero"),
        ("adiabatic_index = 1.4", "adiabatic_index = 1", "1\npressure", "`adiabatic_index = 1` is not a number above 1"),
        ("adiabatic_index = 1.4", "adiabatic_index = inf", "inf", "`adiabatic_index = inf` is not a number above 1"),
        (
            "  { altitude_m = 70000, pa = 0, in_pa_per_m = 0, out_pa_per_m = 0 },\n",
            "",
            "[\n  { altitude_m = 0, pa",
            "the pressure curve has 1 keys, not at least two",
        ),
        ("altitude_m = 0, pa", "altitude_m = 10, pa", "10, pa", "the pressure curve starts at `altitude_m = 10`, not 0"),
        ("altitude_m = 70000, k", "altitude_m = 0, k", "0, k = 200", "`altitude_m = 0` is not above the key before it (0)"),
        ("altitude_m = 70000, k", "altitude_m = 80000, k", "80000", "`altitude_m = 80000` is above the top of the atmosphere (70000)"),
        ("out_pa_per_m = -10", "out_pa_per_m = nan", "nan", "`out_pa_per_m = NaN` is not a finite number"),
        ("pa = 0,", "pa = -1,", "-1,", "`pa = -1` is not a number at least 0"),
        ("k = 200", "k = 0", "0, in_k_per_m = 0, out_k_per_m = 0 },\n]", "`k = 0` is not a number above 0"),
        ("k = 288", "k = -inf", "-inf", "`k = -inf` is not a finite number"),
    ];
    for (from, to, at, says) in cases {
        assert!(BODY.contains(from), "{from}");
        let text = BODY.replacen(from, to, 1);
        let read = read_bodies(&[(path, &text)]);
        let want = format!("{}: ", place_of(path, &text, at));
        assert_eq!(read.problems.len(), 1, "{to}: {:?}", read.problems);
        assert!(read.problems[0].starts_with(&want) && read.problems[0].contains(says), "{to}: {:?}, not {want}{says}", read.problems[0]);
        assert!(read.bodies.is_empty(), "{to}");
    }

    // No [atmosphere]: it is a body file's only table, and not optional.
    let bare = "body = \"Kerbin\"\n";
    let read = read_bodies(&[(path, bare)]);
    assert_eq!(read.problems, vec![format!("{path}:1:8: body \"Kerbin\" has no [atmosphere]")]);

    // A second file for the same body: there is no telling which is meant.
    let read = read_bodies(&[(path, BODY), ("Other/Kerbin.toml", BODY)]);
    assert_eq!(read.problems, vec!["Other/Kerbin.toml:1:8: body \"Kerbin\" is already defined in Bodies/Kerbin.toml".to_string()]);
    assert_eq!(read.bodies.len(), 1);
}

/// A body file naming a body KSP's report does not have is a warning
/// naming the file, as a definition of a part KSP did not load is; the
/// game goes on.
#[test]
fn a_body_file_for_a_body_ksp_lacks_is_a_warning() {
    let gamedata = stock_shaped_gamedata();
    let bodies = copy_dir(&shipped_definitions().join("Bodies"), "bodies");
    let mut definitions = stock_definitions();
    definitions.push(bodies.clone());
    let server = server_with(&gamedata, &definitions);
    let mut c = server.client();
    // The report has the Sun, Kerbin and the Mun: no Eve, Duna, Jool or Laythe.
    let result = send_report(&mut c, report(&gamedata));
    assert_eq!(result.status, cp::Status::Ok as i32, "not a refusal: {}", result.message);
    let install = result.install.unwrap();
    assert_eq!(install.problems, Vec::<String>::new());
    let warnings = definition_warnings(&install.warnings);
    let want: Vec<String> = ["Duna", "Eve", "Jool", "Laythe"]
        .iter()
        .map(|b| format!("{}/{b}.toml: KSP has no body {b}", bodies.display()))
        .collect();
    assert_eq!(warnings, want);
    let log = server.process.log_text();
    assert!(log.contains("Laythe.toml: KSP has no body Laythe") && !log.contains("\"ERROR\""), "{log}");
    c.new_game().unwrap();
    c.launch("slice").unwrap();
}

/// KSP's report carries no air: its bodies come from `bodies_from_proto`
/// with none, and `with_air` gives each the data's by name, or none.
#[test]
fn bodies_from_proto_carries_no_air() {
    let r = report(&stock_shaped_gamedata());
    let mut bodies = nova_server::catalog::bodies_from_proto(&r.bodies).unwrap();
    assert!(bodies.iter().all(|b| b.atmosphere.is_none()), "KSP's air is never read");
    let shipped = Catalog::from_dirs(None, &[shipped_definitions()]);
    let warnings = nova_server::catalog::with_air(&mut bodies, &shipped);
    let air = |name: &str| bodies.iter().find(|b| b.name == name).unwrap().atmosphere.clone();
    assert_eq!(air("Kerbin").as_ref(), shipped.atmospheres().get("Kerbin"));
    assert_eq!(air("Sun").as_ref(), shipped.atmospheres().get("Sun"));
    assert_eq!(air("Mun"), None, "a body with no file has no air");
    assert_eq!(warnings.len(), 4, "Eve, Duna, Jool and Laythe are not in this report: {warnings:?}");
}

/// CTL-21: what KSP measures of the actuators is kept by the catalogue
/// beside the definition, survives a new install report, and a report for
/// a part the catalogue lacks, or with a number that is not finite, changes
/// nothing.
#[test]
fn actuator_geometry_reported_by_ksp_is_kept_across_install_reports() {
    use nova_server::core::{Config, Core, Input};
    let mut core = Core::new(Config {
        data_dir: std::env::temp_dir().join(format!("nova-defs-test-{}-geometry", std::process::id())),
        dev: false,
        dev_commands: false,
        token: String::new(),
        build: "b".into(),
        instance: "i".into(),
        topics_url: String::new(),
        log_path: String::new(),
        journal: false,
        nova_terrain: false,
        rules: Default::default(),
    });
    let mut now = 0.0;
    let mut next = 0;
    core.handle(now, Input::ControlOpened(1));
    let hello = cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() });
    core.handle(0.001, Input::Control(1, cp::ClientToServer { kind: Some(hello) }));
    let mut command = |core: &mut Core, op: cp::command::Op| {
        next += 1;
        now += 0.001;
        let kind = cp::client_to_server::Kind::Command(cp::Command { id: next, op: Some(op) });
        let out = core.handle(1.0 + now, Input::Control(1, cp::ClientToServer { kind: Some(kind) }));
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.status),
                _ => None,
            })
            .expect("a result")
    };
    let ok = cp::Status::Ok as i32;
    assert_eq!(command(&mut core, cp::command::Op::ReportInstall(report(&fixture_gamedata()))), ok);

    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    let nozzle = |p: [f64; 3], d: [f64; 3]| cp::Nozzle { position: v(p[0], p[1], p[2]), direction: v(d[0], d[1], d[2]) };
    let rcs = vec![
        nozzle([0.5, 0.0, 0.0], [1.0, 0.0, 0.0]),
        nozzle([-0.5, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        nozzle([0.0, 0.5, 0.0], [0.0, 1.0, 0.0]),
        nozzle([0.0, -0.5, 0.0], [0.0, -1.0, 0.0]),
    ];
    let block = cp::PartGeometry { name: "rcsBlock".into(), rcs_nozzles: rcs.clone(), ..Default::default() };
    let engine = cp::PartGeometry {
        name: "gimbalEngine".into(),
        thrusts: vec![nozzle([0.0, 0.0, -1.0], [0.0, 0.0, -1.0])],
        has_gimbal: true,
        gimbal_pivot: v(0.0, 0.0, -0.5),
        gimbal_x: v(1.0, 0.0, 0.0),
        gimbal_y: v(0.0, 1.0, 0.0),
        has_control: true,
        control_rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
        ..Default::default()
    };
    let bad = cp::PartGeometry { name: "rcsBlock".into(), rcs_nozzles: vec![nozzle([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0])], ..Default::default() };
    let missing = cp::PartGeometry { name: "noSuchPart".into(), rcs_nozzles: rcs.clone(), ..Default::default() };
    assert_eq!(command(&mut core, cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry { parts: vec![block, engine, missing], meshes: vec![] })), ok);

    let check = |core: &Core| {
        let c = core.catalog();
        let b = &c.part("rcsBlock").unwrap().geometry;
        assert_eq!(b.rcs_nozzles.len(), 4);
        assert_eq!(b.rcs_nozzles[1].position, [-0.5, 0.0, 0.0]);
        assert_eq!(b.rcs_nozzles[3].direction, [0.0, -1.0, 0.0]);
        assert!(b.gimbal.is_none() && b.control_rotation.is_none());
        let e = &c.part("gimbalEngine").unwrap().geometry;
        assert_eq!(e.thrusts.len(), 1);
        assert_eq!(e.thrusts[0].direction, [0.0, 0.0, -1.0]);
        let g = e.gimbal.unwrap();
        assert_eq!((g.pivot, g.x, g.y), ([0.0, 0.0, -0.5], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assert_eq!(e.control_rotation, Some([0.0, 0.0, 0.0, 1.0]));
        assert!(c.part("noSuchPart").is_none());
        // Every part without actuators has none recorded.
        for p in c.parts().filter(|p| p.name != "rcsBlock" && p.name != "gimbalEngine") {
            assert_eq!(p.geometry, Default::default(), "{}", p.name);
        }
    };
    check(&core);

    // A report with a non-number leaves that part as it was.
    assert_eq!(command(&mut core, cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry { parts: vec![bad], meshes: vec![] })), ok);
    check(&core);

    // A second install report rebuilds the catalogue and keeps it.
    assert_eq!(command(&mut core, cp::command::Op::ReportInstall(report(&fixture_gamedata()))), ok);
    check(&core);
}

/// CTL-21: the install report names the transforms KSP is to measure.
#[test]
fn the_install_answer_names_the_actuator_transforms() {
    let server = server_with(&fixture_gamedata(), &[]);
    let mut c = server.client();
    let r = send_report(&mut c, report(&fixture_gamedata()));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let simulated = r.install.expect("the install answer").parts;
    let part = |n: &str| simulated.iter().find(|p| p.name == n).unwrap_or_else(|| panic!("{n}"));
    assert_eq!(part("rcsBlock").rcs_transform, "RCSthruster");
    assert_eq!(part("gimbalEngine").gimbal_transform, "thrustTransform");
    assert!(simulated.iter().filter(|p| p.name != "rcsBlock").all(|p| p.rcs_transform.is_empty()));
}

/// `attitude-stock`, the craft `flight/attitude` flies in KSP: on the shipped
/// definitions and the extracted attach nodes, its RCS blocks and its
/// hydrazine tank sit on the FL-T400's side as stock's editor puts a part
/// on a surface: each part's surface node on the tank's surface and the
/// part outside it, the blocks at right angles round the tank.
#[test]
fn attitude_stock_radial_parts_sit_on_the_tank() {
    let c = Catalog::from_dirs(None, &[shipped_definitions(), extracted_definitions()]);
    let craft = c.craft(nova_server::crafts::ATTITUDE_STOCK).expect("attitude-stock is offered on the shipped definitions");
    let names: Vec<&str> = craft.parts.iter().map(|p| p.part.as_str()).collect();
    assert_eq!(names[..3], ["probeCoreOcto.v2", "fuelTank", "liquidEngine2.v2"]);
    let v = |p: &Option<nova_proto::save::Vec3>| p.as_ref().map(|v| [v.x as f64, v.y as f64, v.z as f64]).unwrap();
    let tank_at = v(&craft.parts[1].placement.org_pos);
    let tank_node = c.part("fuelTank").unwrap().surface_node.clone().unwrap();
    let radius = tank_node.position[0].hypot(tank_node.position[2]);
    let mut azimuths = Vec::new();
    for p in &craft.parts[3..] {
        assert_eq!(p.parent, Some(1), "{} is on the tank", p.part);
        let node = c.part(&p.part).unwrap().surface_node.clone().unwrap();
        let at = v(&p.placement.org_pos);
        let q = p.placement.org_rot.as_ref().map(|q| cp::Quatd { x: q.x as f64, y: q.y as f64, z: q.z as f64, w: q.w as f64 }).unwrap();
        let node_at = rotate(&q, node.position);
        let on = [at[0] + node_at[0] - tank_at[0], at[1] + node_at[1] - tank_at[1], at[2] + node_at[2] - tank_at[2]];
        assert!(close(on[0].hypot(on[2]), radius, 1e-5), "{}'s node is on the tank's surface: {on:?}", p.part);
        let out = [at[0] - tank_at[0], at[2] - tank_at[2]];
        assert!(out[0].hypot(out[1]) >= radius - 1e-5, "{} is outside the tank: {at:?}", p.part);
        let a = p.placement.attachment.as_ref().unwrap();
        assert_eq!((a.parent_node_index, a.child_node_index), (-1, -1));
        azimuths.push(on[2].atan2(on[0]).to_degrees());
    }
    let blocks: Vec<f64> = craft.parts[3..].iter().zip(&azimuths).filter(|(p, _)| p.part == "RCSblock.01.small").map(|(_, a)| a.rem_euclid(360.0)).collect();
    assert_eq!(blocks.len(), 4);
    for (i, a) in blocks.iter().enumerate() {
        assert!(close(*a, 90.0 * i as f64, 1e-3) || (i == 0 && close(*a, 360.0, 1e-3)), "the blocks are at right angles round the tank: {blocks:?}");
    }
}

/// `mun-rocket` on the shipped definitions and the extracted attach nodes,
/// and what KSP reports of its parts.
fn mun_rocket() -> (Catalog, CraftDef) {
    let mut c = Catalog::from_dirs(None, &[shipped_definitions(), extracted_definitions()]);
    c.take_geometry(&nova_scripted_client::geometry::attitude_stock_report()).unwrap();
    let craft = CraftDef::clone(c.craft(MUN_ROCKET).expect("mun-rocket is offered on the shipped definitions"));
    (c, craft)
}

/// What a mission to the Mun and back asks of its rocket
/// (docs/superpowers/plans/2026-12-30-mun-mission.md, "The rocket, on
/// paper"), with its pilot aboard.
#[test]
fn the_mun_rocket_has_the_figures_its_mission_needs() {
    let (c, craft) = mun_rocket();
    let (stages, mass) = nova_server::preview::craft_stages(&c, &craft, &[(0, 0)]).unwrap();
    println!("{mass:.0} kg at launch");
    for s in &stages {
        println!("{:.0} m/s, {:.2} g, {:.0} N, {:.0} s, {:.0} to {:.0} kg", s.delta_v, s.twr, s.thrust, s.burn_time, s.start_mass, s.end_mass);
    }
    let [booster, transfer, lander, ..] = &stages[..] else { panic!("{stages:?}") };
    // To a low orbit of the Mun: 3400 m/s to orbit, 860 across, 310 to
    // capture, and 12 % over.
    let out = booster.delta_v + transfer.delta_v;
    assert!(out >= 5130.0, "{out:.0} m/s before the lander's stage");
    // Down, up and home: 790, 720 and 280 m/s, and 6 % over: the transfer
    // stage has some left for the way down.
    assert!(lander.delta_v >= 1900.0, "{:.0} m/s in the lander's stage", lander.delta_v);
    // Slower off the pad, and too much goes on standing against its weight.
    assert!(booster.twr > 1.2, "{:.2} g off the pad", booster.twr);
}

/// Its stages fire in the mission's order. Each of its decouplers leaves
/// with what is below it: the lander has none under its engine and the pod
/// comes away with its parachute alone; and each engine burns the tanks that
/// are dropped with it, and those only.
#[test]
fn the_mun_rocket_comes_apart_between_its_stages() {
    let (c, craft) = mun_rocket();
    let mut world = World::new("rocket");
    let nowhere = Kinematics { body: 1, position: [7e5, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Orbiting };
    let v = world.launch_craft(&c, &craft, nowhere).unwrap();
    let names = |world: &World, v: u32| {
        let mut names: Vec<String> = world.vessels[&v].parts.iter().map(|p| p.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    };
    let (mut order, mut dropped) = (Vec::new(), Vec::new());
    // What feeds each engine as it is lit.
    let mut feeding = std::collections::BTreeMap::new();
    while !world.vessels[&v].stages.is_empty() {
        let vessel = &world.vessels[&v];
        let (goes_with, cuts) = (vessel.discard_stages(), vessel.decoupler_cuts());
        let fired = vessel.stages[0].parts.clone();
        for id in &fired {
            if vessel.part(*id).unwrap().def().unwrap().engine.is_some() {
                let tanks = vessel.parts.iter().filter(|p| !p.tanks.is_empty() && tank_feeds_stage(goes_with[&p.id], &p.feeds, goes_with[id]));
                feeding.insert(*id, tanks.map(|p| p.id).collect::<Vec<_>>());
            }
        }
        let mut firing: Vec<String> = fired.iter().map(|id| vessel.part(*id).unwrap().name.clone()).collect();
        firing.sort();
        order.push(firing);
        // Before anything leaves, as a flight has it: a stage left empty by
        // what leaves goes by itself.
        world.vessels.get_mut(&v).unwrap().stages.remove(0);
        for cut in fired.iter().filter_map(|id| cuts.get(id)) {
            let piece = world.separate(v, *cut).unwrap();
            let parts = &world.vessels[&piece].parts;
            let tanks: Vec<u32> = parts.iter().filter(|p| !p.tanks.is_empty()).map(|p| p.id).collect();
            for engine in parts.iter().filter(|p| p.def().unwrap().engine.is_some()) {
                assert_eq!(feeding[&engine.id], tanks, "the tanks that feed {} are those dropped with it", engine.name);
            }
            dropped.push(names(&world, piece));
        }
    }
    assert_eq!(
        order,
        [
            vec!["engineLargeSkipper.v2"],
            vec!["Decoupler.1", "liquidEngine3.v2"],
            vec!["Decoupler.1", "liquidEngine3.v2"],
            vec!["Decoupler.1"],
            vec!["parachuteSingle"],
        ]
    );
    assert_eq!(
        dropped,
        [
            vec!["Decoupler.1", "Rockomax64.BW", "adapterSize2-Size1", "engineLargeSkipper.v2"],
            vec!["Decoupler.1", "fuelTank.long", "liquidEngine3.v2"],
            vec!["Decoupler.1", "fuelTank", "landingLeg1-2", "liquidEngine3.v2", "solarPanels5"],
        ]
    );
    assert_eq!(names(&world, v), ["mk1pod.v2", "parachuteSingle"]);
}

fn turn_of(p: &CraftPart) -> cp::Quatd {
    p.placement.org_rot.as_ref().map(|q| cp::Quatd { x: q.x as f64, y: q.y as f64, z: q.z as f64, w: q.w as f64 }).unwrap()
}

/// The points of a part's shape in `state` as it sits on the craft, KSP's
/// axes from the root.
fn sits(c: &Catalog, p: &CraftPart, state: ShapeKey) -> Vec<[f64; 3]> {
    let (q, at) = (turn_of(p), p.placement.org_pos.as_ref().unwrap());
    let shape = c.part(&p.part).unwrap().shapes.get(&state).unwrap_or_else(|| panic!("{} has a {state:?} shape", p.part));
    shape
        .vertices
        .iter()
        .map(|v| {
            let v = rotate(&q, *v);
            [at.x as f64 + v[0], at.y as f64 + v[1], at.z as f64 + v[2]]
        })
        .collect()
}

/// The least and the most of `of`.
fn range(of: impl Iterator<Item = f64>) -> (f64, f64) {
    of.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
}

/// With its legs out the lander stands on their feet, and its engine's bell
/// is clear of the ground however far they give. Folded, they are clear of
/// the decoupler that drops the stage below.
#[test]
fn the_mun_rockets_lander_stands_on_its_legs() {
    let (c, craft) = mun_rocket();
    let lander = craft.parts.iter().rposition(|p| p.part == "fuelTank").unwrap();
    let engine = craft.parts.iter().find(|p| p.part == "liquidEngine3.v2" && p.parent == Some(lander)).unwrap();
    let bell = range(sits(&c, engine, ShapeKey::Fixed).iter().map(|v| v[1])).0;
    let legs: Vec<&CraftPart> = craft.parts.iter().filter(|p| p.part == "landingLeg1-2").collect();
    assert_eq!(legs.len(), 4);
    let below = craft.parts.iter().position(|p| std::ptr::eq(p, engine)).unwrap();
    let decoupler = craft.parts.iter().find(|p| p.part == "Decoupler.1" && p.parent == Some(below)).unwrap();
    let dropped = range(sits(&c, decoupler, ShapeKey::Fixed).iter().map(|v| v[1])).1;
    let mut feet = Vec::new();
    for leg in legs {
        // The stand-in's housing reaches lower than KSP's folded leg does.
        let folded = range(sits(&c, leg, ShapeKey::Folded).iter().map(|v| v[1])).0;
        assert!(folded > dropped, "a folded leg down to {folded}, the decoupler up to {dropped}");
        assert_eq!(leg.parent, Some(lander));
        let def = c.part(&leg.part).unwrap().leg.clone().unwrap();
        let g = def.geometry.unwrap();
        let up = |v: [f64; 3]| rotate(&turn_of(leg), v)[1];
        let foot = leg.placement.org_pos.as_ref().unwrap().y as f64 + up(g.foot) - g.sole;
        let pushed_in = foot + def.travel_m * up(g.axis);
        println!("bell {bell:.2}, foot {foot:.2}, pushed in {pushed_in:.2}");
        assert!(pushed_in < bell, "a leg pushed in to its stop leaves the bell on the ground: {pushed_in} over {bell}");
        feet.push(foot);
    }
    let (low, high) = range(feet.iter().copied());
    // Poses are kept in single precision.
    assert!(high - low < 1e-5, "it stands level: feet at {feet:?}");
}

/// Its solar panels sit on the lander's tank, clear of its legs folded and
/// out, and wherever the Sun is round the stack they give twice what the
/// pod's avionics take: half of an orbit is in shadow.
#[test]
fn the_mun_rockets_panels_face_all_ways_and_are_clear_of_its_legs() {
    let (c, craft) = mun_rocket();
    let lander = craft.parts.iter().rposition(|p| p.part == "fuelTank").unwrap();
    let on_tank = |name: &str| craft.parts.iter().filter(|p| p.part == name && p.parent == Some(lander)).collect::<Vec<_>>();
    let up = |points: &[[f64; 3]]| range(points.iter().map(|v| v[1]));
    let tank = up(&sits(&c, &craft.parts[lander], ShapeKey::Fixed));
    let panels = on_tank("solarPanels5");
    // KSP's LT-2, part axes, m: half its width folded, and the highest point
    // of the clamps that swing out to its sides. The stand-in's folded strut
    // is shorter and narrower than KSP's, which reaches up beside both rows
    // of panels: so folded they must be apart round the stack, whatever
    // their heights. Out, all of the leg is below the panels.
    const HALF_WIDTH: f64 = 0.247;
    const CLAMPS_TOP: [f64; 3] = [0.0, 0.705, 0.354];
    let round = |p: &CraftPart| p.placement.org_pos.as_ref().map(|v| (v.z as f64).atan2(v.x as f64)).unwrap();
    let radius = c.part("fuelTank").unwrap().surface_node.as_ref().unwrap().position[0];
    for p in &panels {
        let panel = sits(&c, p, ShapeKey::Fixed);
        let (low, high) = up(&panel);
        assert!(tank.0 < low && high < tank.1, "a panel from {low} to {high} on a tank of {tank:?}");
        let half = range(c.part(&p.part).unwrap().shapes[&ShapeKey::Fixed].vertices.iter().map(|v| v[0])).1;
        for leg in on_tank("landingLeg1-2") {
            let apart = (round(p) - round(leg)).cos().acos();
            let needed = (half / radius).atan() + (HALF_WIDTH / radius).atan();
            assert!(apart > needed, "a panel {:.1} degrees round from a leg, {:.1} needed", apart.to_degrees(), needed.to_degrees());
            let clamps = leg.placement.org_pos.as_ref().unwrap().y as f64 + rotate(&turn_of(leg), CLAMPS_TOP)[1];
            assert!(clamps < low, "a leg that is out reaches up to {clamps}, a panel down to {low}");
        }
    }
    let avionics = c.part("mk1pod.v2").unwrap().load_watts;
    for i in 0..360 {
        let sun = f64::from(i).to_radians();
        let given: f64 = panels
            .iter()
            .map(|p| {
                let solar = c.part(&p.part).unwrap().solar.clone().unwrap();
                let faces = rotate(&turn_of(p), solar.axis.expect("which way it faces"));
                solar.watts * (faces[0] * sun.cos() + faces[2] * sun.sin()).max(0.0)
            })
            .sum();
        assert!(given > 2.0 * avionics, "{given:.0} W with the Sun at {i} degrees");
    }
}


/// Architecture §5.10: the server asks for ground by each body's highest
/// ground and lays the sea by whether it has one, so a body table that
/// leaves either out, or gives a quad lattice that is not a cube's, is
/// refused, naming the body; one that states them is
/// taken (the scripted client's own table, `ground::body_table`, among them).
#[test]
fn an_install_whose_bodies_leave_out_their_surface_is_refused() {
    let gamedata = stock_shaped_gamedata();
    for (what, strip) in [
        ("whether there is a sea", Box::new(|b: &mut cp::BodyDef| b.ocean = None) as Box<dyn Fn(&mut cp::BodyDef)>),
        ("highest terrain", Box::new(|b: &mut cp::BodyDef| b.highest_terrain_m = None)),
        // A lattice that is not a cube's (architecture §5.10).
        ("quad lattice", Box::new(|b: &mut cp::BodyDef| b.lattice.as_mut().unwrap().faces[2].axis_z = b.lattice.as_ref().unwrap().faces[2].axis_x)),
        ("quad lattice", Box::new(|b: &mut cp::BodyDef| b.lattice.as_mut().unwrap().faces[3].axis_x = b.lattice.as_ref().unwrap().faces[3].centre)),
        ("quad lattice", Box::new(|b: &mut cp::BodyDef| b.lattice.as_mut().unwrap().faces[5].centre = b.lattice.as_ref().unwrap().faces[4].centre.clone())),
        ("quad lattice", Box::new(|b: &mut cp::BodyDef| { b.lattice.as_mut().unwrap().faces.pop(); })),
    ] {
        let server = stock_server();
        let mut c = server.client();
        let mut r = report(&gamedata);
        strip(&mut r.bodies[1]);
        let result = send_report(&mut c, r);
        assert_eq!(result.status, cp::Status::InvalidArgument as i32, "{what}: {}", result.message);
        assert!(result.message.contains(what) && result.message.contains("Kerbin"), "{}", result.message);
    }
    let server = stock_server();
    let mut c = server.client();
    let ephemeris = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let r = cp::ReportInstall { bodies: nova_scripted_client::ground::body_table(&ephemeris), ..report(&gamedata) };
    let result = send_report(&mut c, r);
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
}
