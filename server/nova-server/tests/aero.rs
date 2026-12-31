//! Each materialised vessel's aerodynamic model, built by the server
//! (specs/design/aero.md; plan Decision 11): the core driven in-process on
//! the compiled-in fixture catalogue, whose parts have models.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::made::{self, Rig};
use common::session::{build_dart, dart_catalog, Session, KSP, UI};
use nova_aero::build::build;
use nova_aero::model::Model;
use nova_physics::V3;
use nova_proto::control as cp;
use nova_proto::debug as dp;
use nova_proto::topics as tp;
use nova_scripted_client::editor::Editor;
use nova_server::aero::{aero_key, air_velocity, doc_shape, model_from_proto, model_to_proto, vessel_shape, REBUILD_INTERVAL_S};
use nova_server::world::{ChuteState, Situation};
use nova_server::catalog::{Catalog, DeployDef, PartDef};
use nova_server::core::{Config, Core, Input};
use nova_server::made_ground::surface_height;
use nova_server::meshes::ShapeKey;

/// [`Session::new`], with development commands on (`DevPlace`).
fn session(name: &str, catalog: Catalog) -> Session {
    let dir = common::session::data_dir(&format!("aero-{name}"));
    let core = Core::with_catalog(
        Config {
            data_dir: dir.clone(),
            dev: false,
            dev_commands: true,
            token: "t".into(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: "ws://x/topics".into(),
            log_path: String::new(),
            journal: false,
            nova_terrain: false,
            rules: Default::default(),
        },
        catalog,
    );
    let mut s = Session { core, dir, now: 0.0, next: 1, outs: Vec::new(), recorder: None, recorded: Vec::new() };
    s.feed(Input::ControlOpened(KSP));
    s.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
    s.feed(Input::TopicOpened(UI));
    s.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
    s.command(cp::command::Op::NewGame(cp::NewGame::default()));
    s
}

/// The clock to `ut`.
fn frame(s: &mut Session, ut: f64) {
    s.tick_to(ut);
}

fn launch(s: &mut Session, craft: &str) -> u32 {
    s.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: "LaunchPad".into(), crew: vec![] })).vessel
}

fn serial(s: &Session, v: u32) -> Option<u64> {
    s.core.aero_models().get(v).map(|(_, serial)| serial)
}

/// A model with its part ids replaced by their index: a launch gives the
/// vessel's parts new ids, in the document's order.
fn by_index(model: &Model) -> Model {
    let mut m = model.clone();
    let index = |id: u32| model.parts.iter().position(|p| p.id == id).expect("a part of the model") as u32;
    m.unshaped = model.unshaped.iter().map(|id| index(*id)).collect();
    for (i, p) in m.parts.iter_mut().enumerate() {
        p.id = i as u32;
    }
    m
}

/// AERO-15: the editor's model of a document and the model of the vessel
/// it launches are the same, part for part; the vessel's is the one the
/// server built for it.
fn editor_equals_flight(s: &mut Session) {
    let doc = s.core.world().editor.clone().expect("a document");
    let editor = build(&doc_shape(&doc));
    let v = launch(s, "");
    assert!(s.core.bubble().contains(&v), "the launched vessel is materialised");
    let ut = s.core.world().ut;
    frame(s, ut);
    let (built, _) = s.core.aero_models().get(v).expect("the launched vessel has a model");
    let vessel = &s.core.world().vessels[&v];
    let names = |ids: Vec<u32>, of: &dyn Fn(u32) -> String| ids.into_iter().map(of).collect::<Vec<_>>();
    let craft: Vec<&nova_server::craft::DocPart> = doc.parts.iter().filter(|p| !p.loose).collect();
    assert_eq!(
        names(vessel.parts.iter().map(|p| p.id).collect(), &|id| vessel.part(id).unwrap().name.clone()),
        craft.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        "the vessel's parts are the document's, in its order"
    );
    assert_eq!(**built, build(&vessel_shape(vessel)), "the model built is the vessel's");
    assert!(editor.unshaped.is_empty(), "every part has a shape: {:?}", editor.unshaped);
    assert_eq!(by_index(built), by_index(&editor), "AERO-15: editor and flight");
}

/// AERO-15: a document and the vessel launched from it have the same model,
/// a panel that unfolds folded in both (AERO-4). With a stock install, the
/// slice on its shipped definitions too.
#[test]
fn a_launched_vessel_gets_a_model_and_the_editor_the_same_one() {
    let mut s = session("dart", dart_catalog());
    build_dart(&mut s);
    // The panel's folded shape is not its fixed one: the document and the
    // vessel both take the folded.
    let doc = s.core.world().editor.clone().unwrap();
    let panel = doc.parts.iter().find(|p| p.name == "solarPanel").unwrap();
    let def = panel.def.as_ref().unwrap();
    assert_ne!(def.shape(ShapeKey::Folded), def.shape(ShapeKey::Fixed));
    let shape = doc_shape(&doc);
    let index = doc.parts.iter().filter(|p| !p.loose).position(|p| p.id == panel.id).unwrap();
    assert_eq!(shape.parts[index].shape.as_ref(), def.shape(ShapeKey::Folded), "the document's panel is folded");
    editor_equals_flight(&mut s);
    // The fins are wings, and each part has its share of the body.
    let v = s.core.world().active_vessel;
    let (model, _) = s.core.aero_models().get(v).unwrap();
    assert_eq!(model.parts.iter().filter(|p| p.wing.is_some()).count(), 4, "the dart's four fins");
    assert!(model.reference_length_m > 4.0, "{}", model.reference_length_m);

    let Some(gamedata) = stock_gamedata() else { return };
    let catalog = Catalog::from_dirs(Some(&gamedata), &[common::slice_definitions(), common::extracted_definitions()]);
    let mut s = session("slice", catalog);
    let fixture = s.core.catalog().craft(nova_server::crafts::SLICE).expect("the slice fixture").clone();
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
    let mut e = Editor::new("Nova Slice");
    let mut keys = Vec::new();
    for part in &fixture.parts {
        let key = match part.parent {
            None => e.pick(&part.part),
            Some(parent) => e.add(&part.part, keys[parent]),
        };
        let p = part.placement.org_pos.unwrap();
        e.place(key, [p.x, p.y, p.z], part.placement.attachment);
        keys.push(key);
    }
    s.report(&mut e);
    editor_equals_flight(&mut s);
}

fn stock_gamedata() -> Option<PathBuf> {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if dir.join("Squad").is_dir() {
        Some(dir)
    } else {
        eprintln!("no KSP install at {}: the slice's model is not checked", dir.display());
        None
    }
}

/// AERO-4: staging a decoupler makes two vessels; each has a model of its
/// own parts at once, whatever the interval.
#[test]
fn staging_rebuilds_both_vessels() {
    let mut s = session("staging", Catalog::builtin().clone());
    let v = launch(&mut s, "two-stage");
    frame(&mut s, 0.0);
    let first = serial(&s, v).expect("built at launch");
    // The booster engine, then the decoupler.
    s.command(cp::command::Op::Stage(cp::Stage {}));
    s.command(cp::command::Op::Stage(cp::Stage {}));
    let vessels: Vec<u32> = s.core.world().vessels.keys().copied().collect();
    assert_eq!(vessels.len(), 2, "the decoupler made two vessels");
    let new = *vessels.iter().find(|id| **id != v).unwrap();
    let mut ut = 0.0;
    while ut < REBUILD_INTERVAL_S {
        ut += 0.02;
        frame(&mut s, ut);
    }
    for id in [v, new] {
        assert!(s.core.bubble().contains(&id), "vessel {id} is materialised");
        let vessel = &s.core.world().vessels[&id];
        let (model, _) = s.core.aero_models().get(id).expect("a model for each vessel");
        assert_eq!(**model, build(&vessel_shape(vessel)), "vessel {id}'s model is of its own parts");
        assert_eq!(model.parts.len(), vessel.parts.len());
    }
    assert!(serial(&s, v).unwrap() > first, "the vessel that lost its booster was rebuilt");
}

/// AERO-4, Decision 11: a panel that ends unfolding changes the vessel's
/// shape; the model is not rebuilt within 1.6 s of UT of the last build,
/// and is rebuilt once that has passed. While it moves its shape is still
/// the one it last settled in.
#[test]
fn a_panel_that_ends_unfolding_is_rebuilt_once_the_interval_has_passed() {
    // The fixture's panel, made one that unfolds in half a second.
    let mut catalog = Catalog::builtin().clone();
    let mut panel = PartDef::clone(catalog.part("solarPanel").unwrap());
    panel.solar.as_mut().unwrap().deploy = Some(DeployDef { animation: "deploy".into(), retractable: true, seconds: Some(0.5) });
    catalog.insert_part_for_test(Arc::new(panel));
    let mut s = session("panel", catalog);
    let v = launch(&mut s, "power-sat");
    frame(&mut s, 0.0);
    let built = serial(&s, v).expect("built at launch");
    let panel = s.core.world().vessels[&v].parts.iter().find(|p| p.name == "solarPanel").unwrap().id;
    let state = |s: &Session| aero_key(&s.core.world().vessels[&v]).states;
    assert_eq!(state(&s), vec![(panel, ShapeKey::Folded)]);

    frame(&mut s, 0.2);
    s.ui(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![panel], extended: true }));
    frame(&mut s, 0.4);
    assert_eq!(state(&s), vec![(panel, ShapeKey::Folded)], "unfolding, it is still folded");
    frame(&mut s, 0.8);
    assert_eq!(state(&s), vec![(panel, ShapeKey::Extended)], "it has ended unfolding");
    for ut in [0.8, 1.0, 1.5, 1.58] {
        frame(&mut s, ut);
        assert_eq!(serial(&s, v), Some(built), "no rebuild at {ut}: within the interval");
    }
    frame(&mut s, 1.6);
    let rebuilt = serial(&s, v).unwrap();
    assert!(rebuilt > built, "rebuilt once the interval has passed");
    frame(&mut s, 3.4);
    assert_eq!(serial(&s, v), Some(rebuilt), "nothing changed since: no rebuild");
}

/// A quickload or a revert replaces the world but not the vessels' shapes:
/// each vessel takes the model already built from the same inputs, the
/// very same one, and builds nothing; it is the model a build gives.
#[test]
fn a_revert_or_quickload_takes_the_models_already_built() {
    let mut s = session("kept", Catalog::builtin().clone());
    let v = launch(&mut s, "two-stage");
    frame(&mut s, 0.0);
    let (launched, first) = s.core.aero_models().get(v).map(|(m, n)| (m.clone(), n)).expect("built at launch");
    assert_eq!(*launched, build(&vessel_shape(&s.core.world().vessels[&v])));

    s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    frame(&mut s, 0.0);
    let (reverted, serial) = s.core.aero_models().get(v).map(|(m, n)| (m.clone(), n)).expect("a model after the revert");
    assert!(serial > first, "the reverted vessel is given its model again");
    assert!(Arc::ptr_eq(&launched, &reverted), "the revert took the model kept, not a new build");

    // A quicksave, written at once.
    s.tick_to(0.02);
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    frame(&mut s, 0.02);
    let (loaded, _) = s.core.aero_models().get(v).map(|(m, n)| (m.clone(), n)).expect("a model after the quickload");
    assert!(Arc::ptr_eq(&launched, &loaded), "the quickload took the model kept, not a new build");
}

// ---- Models on the control channel ------------------------------------------

/// Every control message the session has had, in order.
fn sent(s: &Session) -> Vec<cp::server_to_client::Kind> {
    s.outs.iter().flat_map(|o| &o.control).filter_map(|(_, m)| m.kind.clone()).collect()
}

/// AERO-3: what the debug channel carries (`AeroModelOf`) is the model the
/// server built, all of it but the editor's area distribution: the dart's, and
/// each fixture part's alone (its wings and canopies among them).
#[test]
fn models_round_trip_through_the_protocol() {
    let mut s = session("round-trip", dart_catalog());
    build_dart(&mut s);
    let v = launch(&mut s, "");
    frame(&mut s, 0.0);
    let vessel = s.core.world().vessels[&v].clone();
    let (dart, serial) = s.core.aero_models().get(v).map(|(m, n)| (Model::clone(m), n)).expect("the dart's model");
    let mut models = vec![dart];
    let names: Vec<String> = s.core.catalog().parts().map(|d| d.name.clone()).collect();
    for name in names {
        common::session::build(&mut s, &name, &[(name.as_str(), None)]);
        models.push(build(&doc_shape(&s.doc())));
    }
    assert!(models.iter().any(|m| m.parts.iter().any(|p| p.wing.is_some())), "a wing is carried");
    assert!(models.iter().any(|m| m.parts.iter().any(|p| p.canopy.is_some())), "a canopy is carried");
    for m in &models {
        let p = model_to_proto(&vessel, serial, m);
        assert_eq!((p.vessel, p.serial), (v, serial));
        assert_eq!(p.parts.iter().map(|x| x.part).collect::<Vec<_>>(), m.parts.iter().map(|x| x.id).collect::<Vec<_>>());
        assert_eq!(model_from_proto(&p), Some(Model { area: Vec::new(), ..m.clone() }));
    }

    // What a model cannot be is refused, never a panic.
    let good = model_to_proto(&vessel, serial, &models[0]);
    let refused = |what: &str, change: &dyn Fn(&mut dp::AeroModel)| {
        let mut p = good.clone();
        change(&mut p);
        assert_eq!(model_from_proto(&p), None, "{what}");
    };
    refused("a short curve", &|p| {
        p.parts[0].body.as_mut().unwrap().skin_m2.pop();
    });
    refused("a long curve", &|p| {
        p.parts[0].alone.as_mut().unwrap().moment_forward_m3.push(0.0);
    });
    refused("an empty curve", &|p| p.parts[0].body.as_mut().unwrap().base_m2.clear());
    let fin = good.parts.iter().position(|x| x.wing.is_some()).expect("the dart's fins");
    refused("a wing's short curve", &|p| {
        p.parts[fin].wing.as_mut().unwrap().k_le.pop();
    });
    refused("five exposed faces", &|p| {
        p.parts[0].exposed_faces_m2.pop();
    });
    refused("seven exposed faces", &|p| p.parts[0].exposed_faces_m2.push(1.0));
    refused("a rotation of length 2", &|p| p.parts[0].rotation = Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 2.0 }));
    refused("a zero rotation", &|p| p.parts[0].rotation = Some(cp::Quatd::default()));
    refused("no rotation", &|p| p.parts[0].rotation = None);
    refused("a NaN rotation", &|p| p.parts[0].rotation = Some(cp::Quatd { x: f64::NAN, y: 0.0, z: 0.0, w: 1.0 }));
    refused("an infinite rotation", &|p| p.parts[0].rotation = Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: f64::INFINITY }));
    refused("a NaN reference length", &|p| p.reference_length_m = f64::NAN);
    refused("an infinite span", &|p| p.span_m = f64::INFINITY);
    refused("a NaN axis", &|p| p.axis = Some(cp::Vec3d { x: f64::NAN, y: 1.0, z: 0.0 }));
    refused("a NaN in a curve", &|p| p.parts[0].body.as_mut().unwrap().skin_m2[3] = f64::NAN);
    refused("a NaN point", &|p| p.parts[0].body.as_mut().unwrap().crossflow_point = Some(cp::Vec3d { x: 0.0, y: f64::NAN, z: 0.0 }));
    refused("a NaN position", &|p| p.parts[0].position = Some(cp::Vec3d { x: f64::NEG_INFINITY, y: 0.0, z: 0.0 }));
    refused("a NaN exposed face", &|p| p.parts[0].exposed_faces_m2[2] = f64::NAN);
    refused("a NaN wetted area", &|p| p.parts[0].wetted_m2 = f64::NAN);
    refused("a NaN wing area", &|p| p.parts[fin].wing.as_mut().unwrap().area_m2 = f64::NAN);
    refused("no body", &|p| p.parts[0].body = None);
    refused("no alone", &|p| p.parts[0].alone = None);
    refused("a canopy with a NaN area", &|p| {
        p.parts[0].canopy = Some(dp::Canopy { area_m2: f64::NAN, drag_coefficient: 1.0, point: Some(cp::Vec3d::default()), max_deploy_q_pa: 0.0 })
    });
    // No exposed faces at all reads as none exposed.
    let mut none = good.clone();
    none.parts[0].exposed_faces_m2.clear();
    assert_eq!(model_from_proto(&none).expect("no faces is a model").parts[0].exposed_faces_m2, [0.0; 6]);
}

/// AERO-3, Decision 11: every vessel materialised has its model at once,
/// of each of that vessel's parts, in order, whatever the interval.
#[test]
fn every_materialised_vessel_has_a_model_at_once() {
    let mut s = session("reconcile", dart_catalog());
    build_dart(&mut s);
    let dart = launch(&mut s, "");
    frame(&mut s, 0.0);
    let other = s
        .command(cp::command::Op::DevPlace(cp::DevPlace {
            craft: "probe".into(),
            name: "Neighbour".into(),
            place: Some(cp::dev_place::Place::Surface(cp::SurfacePlace { site: "LaunchPad".into(), ..Default::default() })),
            activate: false,
        }))
        .vessel;
    assert_ne!(other, 0, "placed");
    frame(&mut s, 0.02);
    assert!(s.core.bubble().contains(&dart) && s.core.bubble().contains(&other), "both are materialised");
    for id in [dart, other] {
        let (model, _) = s.core.aero_models().get(id).unwrap_or_else(|| panic!("vessel {id} has a model"));
        let parts: Vec<u32> = model.parts.iter().map(|p| p.id).collect();
        assert_eq!(parts, s.core.world().vessels[&id].part_ids(), "vessel {id}'s parts");
    }
}

/// AERO-4: a quickload gives each vessel the model it had before, taken
/// from those kept (nothing is built), under a new serial.
#[test]
fn a_quickload_takes_the_models_it_kept() {
    let mut s = session("quickload-sends", dart_catalog());
    build_dart(&mut s);
    let v = launch(&mut s, "");
    frame(&mut s, 0.0);
    let (before, first) = s.core.aero_models().get(v).map(|(m, n)| (Model::clone(m), n)).expect("the launch's model");
    s.tick_to(0.02);
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    let (after, second) = s.core.aero_models().get(v).map(|(m, n)| (Model::clone(m), n)).expect("the quickload's model");
    assert!(second > first, "a new serial: {second} after {first}");
    assert_eq!(after, before, "the same model");
}

/// AERO-5: aerodynamics acts only on vessels under physics, so models are
/// built for materialised vessels only: not for a vessel on rails far
/// away, and none outside flight.
#[test]
fn nothing_is_built_for_ghosts() {
    let mut s = session("ghosts", Catalog::builtin().clone());
    let active = launch(&mut s, "probe");
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let ghost = s
        .command(cp::command::Op::DevPlace(cp::DevPlace {
            craft: "probe".into(),
            name: "Ghost".into(),
            place: Some(cp::dev_place::Place::Orbit(orbit)),
            activate: false,
        }))
        .vessel;
    frame(&mut s, 0.0);
    frame(&mut s, 2.0);
    assert!(s.core.bubble().contains(&active) && !s.core.bubble().contains(&ghost));
    assert!(s.core.aero_models().get(active).is_some());
    assert!(s.core.aero_models().get(ghost).is_none(), "a ghost has no model");

    // Out of flight nothing is materialised: no model is kept.
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 }));
    frame(&mut s, 4.0);
    assert!(s.core.bubble().is_empty());
    assert!(s.core.aero_models().get(active).is_none() && s.core.aero_models().get(ghost).is_none());
}

/// DevPlace with no craft named puts the document open in the editor
/// straight into orbit, as `Launch` would launch it: the same parts, tanks
/// full; and with no document it is refused and makes nothing.
#[test]
fn the_open_document_can_be_placed_in_orbit() {
    let mut s = session("place-document", dart_catalog());
    let orbit = cp::Orbit { body: 1, semi_major_axis: 3_000_000.0, ..Default::default() };
    let place = |orbit: &cp::Orbit| {
        cp::command::Op::DevPlace(cp::DevPlace { craft: String::new(), name: "Dart".into(), place: Some(cp::dev_place::Place::Orbit(orbit.clone())), activate: true })
    };
    assert!(s.core.world().editor.is_none(), "a new game has no document");
    assert_eq!(s.status(place(&orbit)), cp::Status::Unavailable);
    assert!(s.core.world().vessels.is_empty());
    build_dart(&mut s);
    let doc: Vec<String> = s.doc().parts.iter().map(|p| p.name.clone()).collect();
    let r = s.command(place(&orbit));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let w = s.core.world();
    let v = &w.vessels[&r.vessel];
    let mut flown: Vec<String> = v.parts.iter().map(|p| p.name.clone()).collect();
    let mut doc = doc;
    flown.sort();
    doc.sort();
    assert_eq!(flown, doc, "the document's parts");
    assert!(v.on_rails() && v.orbit.is_some() && v.kinematics.situation == Situation::Orbiting);
    assert_eq!(w.active_vessel, r.vessel);
    assert!(v.parts.iter().flat_map(|p| &p.tanks).all(|t| t.level.value == t.capacity), "tanks full");
}

/// What a model build costs, and the models themselves for comparing one
/// version of the build with another (task 12b): the two-stage fixture,
/// the dart, the stock slice (with a stock install) and a 50-part vessel
/// made of the slice's parts (the two-stage's without one), each built
/// on one thread and on the server's pool; and the two-stage and the
/// slice as the server builds them at a launch and again (the model kept). Run in release:
/// `cargo test --release -p nova-server --test aero build_timings -- --ignored --nocapture`;
/// with `NOVA_AERO_DUMP=<dir>` each model's `{:?}` is written there.
#[test]
#[ignore]
fn build_timings() {
    use nova_aero::build::{AeroPart, VesselShape};
    use nova_aero::geometry::Pose;
    let mut shapes: Vec<(&str, VesselShape)> = Vec::new();

    let pool = nova_server::pool::Pool::new(0);
    // As the server builds at a launch (every part's `alone` worked out
    // too), and the same vessel again (the model kept, as at a revert).
    let server = |name: &str, s: &Session, v: u32| {
        let world = s.core.world();
        let mut launch = Vec::new();
        let mut rebuild = Vec::new();
        for _ in 0..5 {
            let mut models = nova_server::aero::AeroModels::default();
            let t = std::time::Instant::now();
            models.build_now(&pool, world, &[v], world.ut);
            launch.push(t.elapsed().as_secs_f64() * 1e3);
            let t = std::time::Instant::now();
            models.build_now(&pool, world, &[v], world.ut);
            rebuild.push(t.elapsed().as_secs_f64() * 1e3);
        }
        launch.sort_by(f64::total_cmp);
        rebuild.sort_by(f64::total_cmp);
        eprintln!("{name}: build_now, {} workers: at launch median {:.1} ms, again (kept) median {:.1} ms", pool.workers(), launch[2], rebuild[2]);
    };
    let mut s = session("timings", Catalog::builtin().clone());
    let v = launch(&mut s, "two-stage");
    let two_stage = vessel_shape(&s.core.world().vessels[&v]);
    shapes.push(("two-stage", two_stage.clone()));
    server("two-stage", &s, v);

    let mut s = session("timings-dart", dart_catalog());
    build_dart(&mut s);
    shapes.push(("dart", doc_shape(&s.core.world().editor.clone().unwrap())));

    if let Some(gamedata) = stock_gamedata() {
        let catalog = Catalog::from_dirs(Some(&gamedata), &[common::slice_definitions(), common::extracted_definitions()]);
        let mut s = session("timings-slice", catalog);
        let v = launch(&mut s, nova_server::crafts::SLICE);
        shapes.push(("slice", vessel_shape(&s.core.world().vessels[&v])));
        server("slice", &s, v);
    }

    // Fifty parts: copies of the slice's (the two-stage's with no stock
    // install), two down the middle, four round it, and more on top.
    let base = shapes.iter().find(|(n, _)| *n == "slice").map_or(two_stage.clone(), |(_, s)| s.clone());
    let ys = base.parts.iter().map(|p| p.pose.position[1]);
    let length = ys.clone().fold(f64::NEG_INFINITY, f64::max) - ys.fold(f64::INFINITY, f64::min) + 3.0;
    let mut parts: Vec<AeroPart> = Vec::new();
    let copy = |offset: [f64; 3], parts: &mut Vec<AeroPart>| {
        for p in &base.parts {
            if parts.len() == 50 {
                return;
            }
            let mut q = p.clone();
            q.pose = Pose { position: [p.pose.position[0] + offset[0], p.pose.position[1] + offset[1], p.pose.position[2] + offset[2]], ..p.pose };
            q.id = parts.len() as u32 + 1;
            q.parent = if parts.is_empty() { 0 } else { 1 };
            parts.push(q);
        }
    };
    copy([0.0, 0.0, 0.0], &mut parts);
    copy([0.0, -length, 0.0], &mut parts);
    for offset in [[2.5, -length / 2.0, 0.0], [-2.5, -length / 2.0, 0.0], [0.0, -length / 2.0, 2.5], [0.0, -length / 2.0, -2.5]] {
        copy(offset, &mut parts);
    }
    let mut up = 1.0;
    while parts.len() < 50 {
        copy([0.0, up * length, 0.0], &mut parts);
        up += 1.0;
    }
    assert_eq!(parts.len(), 50);
    shapes.push(("fifty", VesselShape { parts, controlled: true }));

    let dump = std::env::var_os("NOVA_AERO_DUMP").map(PathBuf::from);
    let time = |f: &dyn Fn() -> Model| {
        let mut times = Vec::new();
        let mut model = None;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            model = Some(f());
            times.push(t.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(f64::total_cmp);
        (model.unwrap(), times[2], times[0])
    };
    for (name, shape) in &shapes {
        let (serial, median, min) = time(&|| build(shape));
        eprintln!("{name}: {} parts, serial: median {median:.1} ms, min {min:.1} ms", shape.parts.len());
        let (pooled, median, min) = time(&|| nova_aero::build::build_on(shape, &|_| None, &pool));
        eprintln!("{name}: {} parts, {} workers: median {median:.1} ms, min {min:.1} ms", shape.parts.len(), pool.workers());
        assert_eq!(format!("{serial:?}"), format!("{pooled:?}"), "{name}: the same on any number of workers");
        if let Some(dir) = &dump {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("{name}.txt")), format!("{serial:#?}")).unwrap();
        }
    }
}

// ---- Parachutes (AERO-16, AERO-17) ---------------------------------------------

/// The `chute-probe` fixture launched: the vessel, its chute's part id,
/// and the body it stands on.
fn chute_probe(name: &str, catalog: Catalog) -> (Session, u32, u32, u32) {
    let mut s = session(name, catalog);
    let v = launch(&mut s, "chute-probe");
    assert_ne!(v, 0, "launched");
    let vessel = &s.core.world().vessels[&v];
    let chute = vessel.parts.iter().find(|p| p.name == "fixtureChute").expect("the chute").id;
    let body = vessel.kinematics.body;
    (s, v, chute, body)
}

/// The body's radius and its atmosphere's pressure at an altitude, atm.
fn kerbin(s: &Session, body: u32) -> (f64, nova_sim::Atmosphere) {
    let b = s.core.bodies().bodies().iter().find(|b| b.id.0 == body).expect("the body");
    (b.radius, b.atmosphere.clone().expect("an atmosphere"))
}

/// The vessel put `altitude_m` above the body's radius, falling at 50
/// m/s through the air, which turns with the body (as if it had flown
/// there: the server's physics holds it), and the clock ticked to `ut`:
/// the step that ends there starts from that state. Slow enough that no
/// canopy is out too fast (AERO-17).
fn fly(s: &mut Session, v: u32, body: u32, ut: f64, altitude_m: f64) {
    let kinematics = falling(s, body, altitude_m);
    s.core.set_motion_for_test(v, kinematics);
    // KSP has sent the ground under it.
    common::ground_under(&mut s.core, s.now, body, kinematics.position, 200.0);
    s.tick_to(ut);
}

/// Falling at 50 m/s through the air, which turns with the body.
fn falling(s: &Session, body: u32, altitude_m: f64) -> nova_server::world::Kinematics {
    let (radius, _) = kerbin(s, body);
    let r = radius + altitude_m;
    let spin = nova_server::world::spin(s.core.bodies().bodies().iter().find(|b| b.id.0 == body).expect("the body"));
    nova_server::world::Kinematics {
        body,
        position: [r, 0.0, 0.0],
        velocity: [-50.0, spin * r, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Flying,
    }
}

/// [`fly`] over whatever ground KSP has sent.
fn fly_over(s: &mut Session, v: u32, body: u32, ut: f64, altitude_m: f64) {
    s.core.set_motion_for_test(v, falling(s, body, altitude_m));
    s.tick_to(ut);
}

/// The share of its canopy's drag the chute makes now.
fn share(s: &Session, v: u32, chute: u32) -> f64 {
    s.core.world().vessels[&v].part(chute).and_then(|p| p.chute_share(s.core.ut())).expect("a chute")
}

fn chute_state(s: &Session, v: u32, chute: u32) -> Option<ChuteState> {
    s.core.world().vessels[&v].part(chute).and_then(|p| p.chute)
}

/// Every output sent for `part`, in order, from frames and reconciles.
fn part_outputs(s: &Session, part: u32) -> Vec<cp::PartOutput> {
    sent(s)
        .into_iter()
        .flat_map(|k| match k {
            cp::server_to_client::Kind::PartUpdates(f) => f.vessels.into_iter().flat_map(|v| v.parts).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .filter(|p| p.part == part)
        .collect()
}

/// AERO-16: a chute whose stage has fired is armed; in air at its
/// `min_pressure_atm` or more it semi-deploys, and at or below its
/// `deploy_altitude_m` it deploys fully.
#[test]
fn a_staged_chute_semi_deploys_in_dense_air_and_opens_fully_below_its_altitude() {
    let (mut s, v, chute, body) = chute_probe("chute-deploys", Catalog::builtin().clone());
    let def = s.core.catalog().part("fixtureChute").unwrap().parachute.clone().unwrap();
    let (_, air) = kerbin(&s, body);
    // Altitudes either side of the design's thresholds.
    let thin = 40_000.0;
    let dense = def.deploy_altitude_m * 5.0;
    let low = def.deploy_altitude_m * 0.9;
    assert!(air.pressure_atm(thin) < def.min_pressure_atm && air.pressure_atm(dense) >= def.min_pressure_atm);

    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Stowed), "launched stowed");
    fly(&mut s, v, body, 0.0, thin);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Armed), "its stage fired");
    fly(&mut s, v, body, 0.02, thin);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Armed), "air too thin");
    // From the step that starts in dense air (0.02 to 0.04).
    fly(&mut s, v, body, 0.04, dense);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Semi { since: 0.02 }), "dense enough");
    fly(&mut s, v, body, 0.06, dense);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Semi { since: 0.02 }), "above its height");
    // Fully from the step that starts below its height (0.06 to 0.08).
    fly(&mut s, v, body, 0.08, low);
    let full = chute_state(&s, v, chute);
    assert!(matches!(full, Some(ChuteState::Full { since, .. }) if since == 0.06), "below its height: {full:?}");
    fly(&mut s, v, body, 0.10, dense);
    assert_eq!(chute_state(&s, v, chute), full, "it stays open");
    // What KSP is told, as it changed.
    let states: Vec<i32> = part_outputs(&s, chute).iter().map(|o| o.chute_state).collect();
    let mut changes = states.clone();
    changes.dedup();
    let expected = [cp::ChuteState::Stowed, cp::ChuteState::Armed, cp::ChuteState::Semi, cp::ChuteState::Full].map(|c| c as i32);
    assert!(changes.ends_with(&expected[1..]), "{changes:?}");
}

/// AERO-16: a chute is armed only by its stage firing; in dense air below
/// its altitude an unstaged chute stays stowed.
#[test]
fn an_unstaged_chute_never_opens() {
    let (mut s, v, chute, body) = chute_probe("chute-unstaged", Catalog::builtin().clone());
    let def = s.core.catalog().part("fixtureChute").unwrap().parachute.clone().unwrap();
    let mut ut = 0.0;
    for altitude in [def.deploy_altitude_m * 5.0, def.deploy_altitude_m * 0.5, 10.0] {
        fly(&mut s, v, body, ut, altitude);
        ut += 0.02;
    }
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Stowed));
    assert!(part_outputs(&s, chute).iter().all(|o| o.chute.as_ref().is_some_and(|r| r.value == 0.0 && r.rate == 0.0)));
}

/// AERO-16: the drag share KSP is sent is a ramp for each opening, sent once
/// as it begins, that gives the server's own share at every tick: 0 stowed
/// and armed, up to the semi-deployed share and staying there, then up to 1.
#[test]
fn ksp_is_sent_each_opening_once_and_it_gives_the_servers_share() {
    let (mut s, v, chute, body) = chute_probe("chute-ramp", Catalog::builtin().clone());
    let def = s.core.catalog().part("fixtureChute").unwrap().parachute.clone().unwrap();
    // As the client reads it (proto/nova_control.proto, PartOutput.chute).
    let read = |o: &cp::PartOutput, ut: f64| {
        let r = o.chute.unwrap();
        let top = if o.chute_state == cp::ChuteState::Semi as i32 { def.semi_deployed_fraction } else { 1.0 };
        (r.value + r.rate * (ut - r.ut)).clamp(0.0, top)
    };
    let ticks = (def.deploy_s / 0.02) as usize + 20;
    let mut ut = 0.0;
    fly(&mut s, v, body, ut, 40_000.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    for (height, state, top) in [(def.deploy_altitude_m * 5.0, cp::ChuteState::Semi, def.semi_deployed_fraction), (def.deploy_altitude_m * 0.5, cp::ChuteState::Full, 1.0)] {
        let before = part_outputs(&s, chute).len();
        for _ in 0..ticks {
            ut += 0.02;
            fly(&mut s, v, body, ut, height);
            let last = part_outputs(&s, chute).pop().expect("the change is sent");
            assert_eq!(last.chute_state, state as i32);
            assert!((read(&last, ut) - share(&s, v, chute)).abs() < 1e-12, "{state:?} at {ut}");
        }
        assert_eq!(part_outputs(&s, chute).len(), before + 1, "{state:?} is sent once, as it begins");
        assert_eq!(share(&s, v, chute), top, "{state:?} is over");
    }
}

/// AERO-16: through both openings the share grows, and by no more in a tick
/// than its opening's rate: also of a chute armed below the height it opens
/// fully at, and of one that comes to it before it is semi-deployed.
#[test]
fn an_opening_has_no_jump() {
    let def = Catalog::builtin().part("fixtureChute").unwrap().parachute.clone().unwrap();
    let (high, low) = (def.deploy_altitude_m * 5.0, def.deploy_altitude_m * 0.5);
    let whole = (def.deploy_s / 0.02).round() as usize;
    for (name, semi_ticks) in [("low", 0), ("half", whole / 2), ("whole", whole + 10)] {
        let (mut s, v, chute, body) = chute_probe(&format!("chute-smooth-{name}"), Catalog::builtin().clone());
        fly(&mut s, v, body, 0.0, 40_000.0);
        s.command(cp::command::Op::Stage(cp::Stage {}));
        let mut last = share(&s, v, chute);
        assert_eq!(last, 0.0);
        for i in 0..semi_ticks + whole + 10 {
            fly(&mut s, v, body, (i + 1) as f64 * 0.02, if i < semi_ticks { high } else { low });
            let now = share(&s, v, chute);
            // The semi-deployed share, or what is left to the whole, over
            // the deploy time.
            let rate = if i < semi_ticks { def.semi_deployed_fraction } else { 1.0 } / def.deploy_s;
            assert!(now >= last && now - last <= rate * 0.02 + 1e-12, "{name}, tick {i}: {last} to {now}");
            last = now;
        }
        assert_eq!(last, 1.0, "{name}: open");
    }
}

/// AERO-16: the height a chute opens fully at is above the ground beneath
/// it, however high that is: on Nova's ground, and on KSP's.
#[test]
fn a_chute_opens_fully_above_high_ground() {
    let mut rig = Rig::new("chute-high-ground", 0);
    let b = rig.body("Kerbin");
    let t = rig.terrain(b.id.0);
    let (lat, lon) = place(|dir| surface_height(&t, dir) > 2000.0);
    opens_at_its_height(&mut rig, b.id.0, lat, lon);

    let (mut s, v, chute, body) = chute_probe("chute-high-quads", Catalog::builtin().clone());
    let def = s.core.catalog().part("fixtureChute").unwrap().parachute.clone().unwrap();
    let ground = 3000.0;
    for (height, open) in [(def.deploy_altitude_m + 5.0, false), (def.deploy_altitude_m - 5.0, true)] {
        // The quads KSP sends for the place, before the vessel is there.
        let at = [kerbin(&s, body).0 + ground + height, 0.0, 0.0];
        let wanted = s.core.ask_ground_for_test(body, at, 200.0).expect("ground to ask for");
        let quads = common::flat_quads(&wanted, s.core.bodies(), ground);
        s.command(cp::command::Op::TerrainQuads(quads));
        if !open {
            s.command(cp::command::Op::Stage(cp::Stage {}));
        }
        let ut = s.core.ut() + 0.02;
        fly_over(&mut s, v, body, ut, ground + height);
        let state = chute_state(&s, v, chute);
        assert_eq!(matches!(state, Some(ChuteState::Full { .. })), open, "{height} m above KSP's ground at {ground} m: {state:?}");
        let above = s.core.height_above_ground(v).unwrap();
        assert!((above - height).abs() < 3.0, "{above} for {height}");
    }
}

/// AERO-16: over the sea the height is from its surface, not from the
/// ground under it: on Nova's ground, and on KSP's.
#[test]
fn over_the_sea_the_height_is_from_the_sea() {
    let mut rig = Rig::new("chute-sea", 0);
    let b = rig.body("Kerbin");
    let t = rig.terrain(b.id.0);
    let (lat, lon) = place(|d| t.height([d.x, d.y, d.z]) < -500.0);
    opens_at_its_height(&mut rig, b.id.0, lat, lon);

    let (mut s, v, _, body) = chute_probe("chute-sea-quads", Catalog::builtin().clone());
    let at = [kerbin(&s, body).0 + 1500.0, 0.0, 0.0];
    let wanted = s.core.ask_ground_for_test(body, at, 200.0).expect("ground to ask for");
    let quads = common::flat_quads(&wanted, s.core.bodies(), -800.0);
    s.command(cp::command::Op::TerrainQuads(quads));
    let ut = s.core.ut() + 0.02;
    fly_over(&mut s, v, body, ut, 1500.0);
    let above = s.core.height_above_ground(v).unwrap();
    assert!((above - 1500.0).abs() < 3.0, "{above}");
}

/// A direction (latitude, longitude) with 3 km around it that `is`: of a
/// grid of places on the body.
fn place(is: impl Fn(V3) -> bool) -> (f64, f64) {
    let dir = |lat: f64, lon: f64| V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
    let grid = (-60..=60).step_by(2).flat_map(|a| (-180..180).step_by(2).map(move |o| (f64::from(a).to_radians(), f64::from(o).to_radians())));
    let around = [(0.0, 0.0), (0.005, 0.0), (-0.005, 0.0), (0.0, 0.005), (0.0, -0.005)];
    grid.into_iter().find(|(lat, lon)| around.iter().all(|(a, o)| is(dir(lat + a, lon + o)))).expect("such a place")
}

/// `chute-probe` falling over a place on Nova's ground from a little above
/// the height its chute opens fully at, the chute armed: it opens fully in
/// the first tick that starts below that height above the ground or the sea.
fn opens_at_its_height(rig: &mut Rig, body: u32, lat: f64, lon: f64) {
    let v = rig.landed("chute-probe", body, lat, lon);
    let chute = rig.core.world().vessels[&v].parts.iter().find(|p| p.name == "fixtureChute").expect("the chute").id;
    let full_at = rig.core.catalog().part("fixtureChute").unwrap().parachute.as_ref().unwrap().deploy_altitude_m;
    rig.set_flying(v, lat, lon, full_at + 30.0, [0.0, 0.0, -50.0]);
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    let state = |rig: &Rig| rig.core.world().vessels[&v].part(chute).and_then(|p| p.chute);
    for _ in 0..200 {
        let above = made::height(rig, v);
        assert!((rig.core.height_above_ground(v).unwrap() - above).abs() < 1e-6);
        rig.tick();
        let open = matches!(state(rig), Some(ChuteState::Full { .. }));
        assert_eq!(open, above <= full_at, "{above} m up: {:?}", state(rig));
        if open {
            return;
        }
    }
    panic!("never fully open: {:?}", state(rig));
}

/// AERO-16, by each shipped parachute's own figures: a main canopy brings
/// its rated mass down at 8 m/s at sea level at home, a drogue at 36 m/s.
#[test]
fn a_shipped_parachute_brings_its_rated_mass_down_at_its_speed() {
    let s = session("chute-shipped", Catalog::builtin().clone());
    let home = s.core.bodies().bodies().iter().find(|b| b.name == "Kerbin").expect("Kerbin").clone();
    let density = nova_server::aero::air(home.atmosphere.as_ref(), 0.0).density_kg_m3;
    let g = home.mu / (home.radius * home.radius);
    let shipped = Catalog::from_dirs(None, &[common::shipped_definitions()]);
    assert_eq!((shipped.problems(), shipped.warnings()), (&[] as &[String], &[] as &[String]));
    let drogues = [("radialDrogue", 1000.0), ("parachuteDrogue", 3000.0)];
    let mains = ["parachuteSingle", "parachuteRadial", "parachuteLarge"];
    for name in mains.iter().chain(drogues.iter().map(|(n, _)| n)) {
        assert!(shipped.part(name).is_some_and(|p| p.parachute.is_some()), "{name} is a parachute");
    }
    for part in shipped.parts() {
        let Some(chute) = &part.parachute else { continue };
        let (rated, speed) = match drogues.iter().find(|(n, _)| *n == part.name) {
            Some((_, rated)) => (*rated, 36.0),
            None => (10.0 * part.dry_mass, 8.0),
        };
        let falls = (2.0 * rated * g / (density * chute.drag_coefficient * chute.canopy_area_m2)).sqrt();
        assert!((falls / speed - 1.0).abs() < 0.05, "{}: {rated} kg at {falls:.2} m/s, not {speed}", part.name);
    }
}

/// The chute's state is the vessel's, saved with it: a quickload gives it
/// back, `since` and all.
#[test]
fn the_chute_state_survives_a_save_and_load() {
    let (mut s, v, chute, body) = chute_probe("chute-save", Catalog::builtin().clone());
    fly(&mut s, v, body, 0.0, 40_000.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    fly(&mut s, v, body, 0.02, 500.0);
    let open = chute_state(&s, v, chute);
    assert!(matches!(open, Some(ChuteState::Full { .. })), "{open:?}");

    s.tick_to(0.04);
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    // Stowed again in the world, then the save loaded.
    s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    let launched = s.core.world().vessels.values().flat_map(|v| &v.parts).find(|p| p.name == "fixtureChute").and_then(|p| p.chute);
    assert_eq!(launched, Some(ChuteState::Stowed), "a revert to launch stows it");
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(chute_state(&s, v, chute), open, "the save's");
}

/// AERO-16: a save made in the middle of either opening goes on with it: the
/// share is what it was, and grows on as it would have.
#[test]
fn a_half_open_chute_survives_a_save() {
    let def = Catalog::builtin().part("fixtureChute").unwrap().parachute.clone().unwrap();
    let half = (def.deploy_s / 0.02 / 2.0) as usize;
    for (name, semi_ticks, full_ticks) in [("semi", half, 0), ("full", half, half)] {
        let (mut s, v, chute, body) = chute_probe(&format!("chute-half-{name}"), Catalog::builtin().clone());
        fly(&mut s, v, body, 0.0, 40_000.0);
        s.command(cp::command::Op::Stage(cp::Stage {}));
        for i in 0..semi_ticks + full_ticks {
            fly(&mut s, v, body, (i + 1) as f64 * 0.02, def.deploy_altitude_m * if i < semi_ticks { 5.0 } else { 0.5 });
        }
        let (state, opened, ut) = (chute_state(&s, v, chute), share(&s, v, chute), s.core.ut());
        assert!(opened > 0.0 && opened < 1.0 && opened != def.semi_deployed_fraction, "{name}: half open at {opened}");
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        assert_eq!((chute_state(&s, v, chute), share(&s, v, chute), s.core.ut()), (state, opened, ut), "{name}");
        s.tick_to(ut + 0.02);
        assert!(share(&s, v, chute) > opened, "{name}: it opens on");
    }
}

/// A saved chute stage that is none is a damaged save, refused like any
/// other value that is not one; a chute saved with no state at all is
/// stowed.
#[test]
fn a_chute_stage_that_is_none_refuses_the_save() {
    use nova_proto::save as pb;
    let (mut s, v, chute, body) = chute_probe("chute-stage", Catalog::builtin().clone());
    fly(&mut s, v, body, 0.0, 40_000.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    fly(&mut s, v, body, 0.02, 500.0);
    let catalog = s.core.catalog().clone();
    let saved = nova_server::save::to_proto(s.core.world());
    let with_from = |stage: Option<i32>, from: f64| {
        let mut file = saved.clone();
        let pv = file.vessels.iter_mut().find(|pv| pv.structure.as_ref().is_some_and(|s| s.persistent_id == v)).expect("the vessel saved");
        let st = pv.state.as_mut().unwrap().parts.iter_mut().find(|p| p.id == chute).expect("the chute's state");
        st.parachute = stage.map(|stage| pb::ParachuteState { stage, since: 0.02, from });
        nova_server::save::from_proto_with(&catalog, &file)
    };
    let with = |stage| with_from(stage, 0.0);
    let stage_of = |w: &nova_server::world::World| w.vessels[&v].part(chute).and_then(|p| p.chute);
    assert_eq!(stage_of(&with(Some(pb::ChuteStage::Full as i32)).unwrap()), Some(ChuteState::Full { since: 0.02, from: 0.0 }));
    assert_eq!(stage_of(&with(Some(pb::ChuteStage::Semi as i32)).unwrap()), Some(ChuteState::Semi { since: 0.02 }));
    assert_eq!(stage_of(&with(None).unwrap()), Some(ChuteState::Stowed), "no state: stowed");
    assert!(with(Some(pb::ChuteStage::Unspecified as i32)).is_err(), "an unspecified stage");
    assert!(with(Some(99)).is_err(), "a stage that is none");
    assert!(with_from(Some(pb::ChuteStage::Full as i32), 1.5).is_err(), "a share that is none");
}

/// AERO-17: a canopy's strength travels in the model it is flown with
/// (`Canopy.max_deploy_q_pa`, the definition's); 0 for a definition that
/// gives none.
#[test]
fn the_canopy_s_strength_travels_in_the_model() {
    let canopy = |catalog: Catalog| {
        let (mut s, v, chute, body) = chute_probe("chute-strength", catalog);
        fly(&mut s, v, body, 0.0, 40_000.0);
        let (model, serial) = s.core.aero_models().get(v).expect("a model");
        let model = model_to_proto(&s.core.world().vessels[&v], serial, model);
        model.parts.into_iter().find(|p| p.part == chute).and_then(|p| p.canopy).expect("the chute's canopy")
    };
    let builtin = Catalog::builtin().clone();
    let strength = builtin.part("fixtureChute").unwrap().parachute.as_ref().unwrap().max_deploy_q_pa.expect("the fixture's");
    assert_eq!(canopy(builtin).max_deploy_q_pa, strength);

    let mut catalog = Catalog::builtin().clone();
    let mut chute = PartDef::clone(catalog.part("fixtureChute").unwrap());
    chute.parachute.as_mut().unwrap().max_deploy_q_pa = None;
    catalog.insert_part_for_test(Arc::new(chute));
    assert_eq!(canopy(catalog).max_deploy_q_pa, 0.0);
}

/// AERO-2: the air turns with its body and there is no wind: a vessel at
/// rest on the ground has no airspeed, and one at rest in the inertial
/// frame meets the air at the ground's speed there.
#[test]
fn the_air_turns_with_its_body() {
    let s = session("air-velocity", Catalog::builtin().clone());
    let b = s.core.bodies().bodies().iter().find(|b| nova_server::world::spin(b) != 0.0).expect("a body that turns").clone();
    let omega = nova_server::world::spin(&b);
    let p = [b.radius * 0.6, b.radius * 0.8, 1000.0];
    let ground = [-omega * p[1], omega * p[0], 0.0];
    let k = |velocity: [f64; 3]| nova_server::world::Kinematics {
        body: b.id.0,
        position: p,
        velocity,
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: nova_server::world::Situation::Flying,
    };
    let still = air_velocity(&b, &k(ground));
    assert!(still.iter().all(|c| c.abs() < 1e-9), "{still:?}");
    let moving = air_velocity(&b, &k([0.0; 3]));
    for i in 0..3 {
        assert!((moving[i] + ground[i]).abs() < 1e-9, "{moving:?}");
    }
}

// ---- The aerodynamic moment SAS foresees (CTL-10)

/// The `attitude` craft launched, SAS on if `sas`, flown four steps, with
/// the player pitching if `pitch_first` (so that the measured answer is
/// far from the last), then one step with the stick let go; each step
/// started from the same state (as if it had flown there: the server's
/// physics holds it), `altitude_m` above the body's radius, `speed` m/s
/// through the air at 10° to its axis. Returns the session, the vessel,
/// the vessel before that step and after it, with `after`'s kinematics
/// the state the step started from (what its answer was worked out on),
/// and the step.
fn held_in_air(name: &str, altitude_m: f64, speed: f64, sas: bool, pitch_first: bool) -> (Session, u32, nova_server::world::Vessel, nova_server::world::Vessel, f64) {
    let mut s = session(name, Catalog::builtin().clone());
    let v = launch(&mut s, "attitude");
    assert_ne!(v, 0, "launched");
    let body = s.core.world().vessels[&v].kinematics.body;
    let b = s.core.bodies().bodies().iter().find(|b| b.id.0 == body).expect("the body").clone();
    let r = b.radius + altitude_m;
    let omega = nova_server::world::spin(&b);
    // The root unturned: its stack axis (protocol +Z) is inertial +Z.
    let (sin, cos) = 10f64.to_radians().sin_cos();
    let through_air = [speed * sin, 0.0, speed * cos];
    let velocity = [through_air[0], through_air[1] + omega * r, through_air[2]];
    let state = nova_server::world::Kinematics {
        body,
        position: [r, 0.0, 0.0],
        velocity,
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Flying,
    };
    let fly = |s: &mut Session, pitch: Option<f64>| {
        s.core.set_motion_for_test(v, state);
        let sample = common::controls(&s.core, [pitch.unwrap_or(0.0), 0.0, 0.0, 0.0, 0.0, 0.0], 0.0);
        s.feed(sample);
        let next = s.core.ut() + 0.02;
        s.tick_to(next);
    };
    // The state is the same against the stars at every step: SAS holds it
    // in the frame in which it is still (CTL-25).
    s.ui(tp::command::Op::SetReferenceFrame(tp::SetReferenceFrame { vessel: v, frame: tp::ReferenceFrame::Orbit as i32 }));
    // SAS switched on where the vessel is flown, so that it holds that
    // attitude (CTL-9), not the pad's.
    s.core.set_motion_for_test(v, state);
    if sas {
        s.ui(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    }
    for _ in 0..4 {
        fly(&mut s, pitch_first.then_some(1.0));
    }
    let (before, ut_before) = (s.core.world().vessels[&v].clone(), s.core.world().ut);
    fly(&mut s, None);
    let mut after = s.core.world().vessels[&v].clone();
    let dt = s.core.world().ut - ut_before;
    after.kinematics = state;
    let moving = air_velocity(&b, &after.kinematics);
    for i in 0..3 {
        assert!((moving[i] - through_air[i]).abs() < 1e-6, "{moving:?}");
    }
    assert_eq!(after.attitude.sas, sas);
    (s, v, before, after, dt)
}

/// The vessel as `control_attitude` met it in the last step: `after`,
/// with what attitude control keeps from step to step as it was `before`.
fn as_met(before: &nova_server::world::Vessel, after: &nova_server::world::Vessel) -> nova_server::world::Vessel {
    let mut copy = after.clone();
    let (a, b) = (&mut copy.attitude, &before.attitude);
    a.hold = b.hold;
    a.integral = b.integral;
    a.applied = b.applied.clone();
    a.authority = b.authority;
    a.authority_kept = b.authority_kept.clone();
    a.controlled_from = b.controlled_from;
    copy
}

/// The answer attitude control gives the vessel as the core met it at the
/// start of the last step, with its body's mass properties then (as the
/// core gives them) and `external` as the torque SAS foresees.
fn answer_with(s: &Session, before: &nova_server::world::Vessel, after: &nova_server::world::Vessel, dt: f64, external: &dyn Fn(&nova_server::attitude::sas::State, [f64; 3]) -> [f64; 3]) -> nova_server::attitude::Allocation {
    let w = s.core.world();
    let mut copy = as_met(before, after);
    let mass = s.core.physics().attitude_mass(w, after.id, w.ut - dt);
    let frame = nova_server::attitude::frame::axes(&copy, s.core.bodies(), w.ut - dt);
    nova_server::attitude::control_vessel_with(&mut copy, &w.roster, w.kerbal_mass_kg, Some(&[0.0; 6]), w.ut - dt, dt, &frame, external, mass)
        .expect("a controlled vessel")
}

/// CTL-10: SAS foresees the aerodynamic moment of the model the core
/// holds at the vessel's state, in air; above the atmosphere none.
#[test]
fn sas_foresees_the_aerodynamic_moment() {
    let (s, v, before, after, dt) = held_in_air("prediction-in-air", 3000.0, 150.0, true, true);
    let answer = after.attitude.applied.clone();
    let (model, _) = s.core.aero_models().get(v).expect("a model");
    let w = s.core.world();
    let b = s.core.bodies().bodies().iter().find(|b| b.id.0 == after.kinematics.body).unwrap();
    let p = after.kinematics.position;
    let altitude = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - b.radius;
    let air = nova_server::aero::air(b.atmosphere.as_ref(), altitude);
    assert!(air.density_kg_m3 > 0.0, "in air");
    let ut = w.ut - dt;
    let com = s.core.physics().attitude_mass(w, v, ut).expect("held").com;
    let exhaust = after.parts.iter().filter(|p| p.def().is_some_and(|d| d.engine.is_some())).map(|p| (p.id, p.thrust_fraction)).collect();
    let chutes = after.parts.iter().filter_map(|p| p.chute_share(ut).map(|x| (p.id, x))).collect();
    let aero = nova_server::aero::prediction_torque(model, air, air_velocity(b, &after.kinematics), exhaust, chutes);
    let still = nova_server::attitude::sas::State { rotation: after.kinematics.rotation, angular_velocity: after.kinematics.angular_velocity };
    let moment = aero(&still, com);
    assert!(moment.iter().any(|m| m.abs() > 1.0), "the air turns the vessel: {moment:?}");

    assert_eq!(answer, answer_with(&s, &before, &after, dt, &aero), "the core's answer takes the moment");
    assert_ne!(answer, answer_with(&s, &before, &after, dt, &|_, _| [0.0; 3]), "and the moment changes it");

    let (s, _, before, after, dt) = held_in_air("prediction-in-vacuum", 100_000.0, 150.0, true, true);
    let answer = after.attitude.applied.clone();
    assert_eq!(answer, answer_with(&s, &before, &after, dt, &|_, _| [0.0; 3]), "above the atmosphere no moment is foreseen");
}

/// The aerodynamic moment on the craft as the core foresaw it in the last
/// step: the model it holds, at the state that step started from and the
/// centre of mass then.
fn moment_now(s: &Session, v: u32, after: &nova_server::world::Vessel) -> [f64; 3] {
    let (model, _) = s.core.aero_models().get(v).expect("a model");
    let w = s.core.world();
    let b = s.core.bodies().bodies().iter().find(|b| b.id.0 == after.kinematics.body).unwrap();
    let p = after.kinematics.position;
    let air = nova_server::aero::air(b.atmosphere.as_ref(), (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - b.radius);
    let com = s.core.physics().attitude_mass(w, v, w.ut - 0.02).expect("held").com;
    let aero = nova_server::aero::prediction_torque(model, air, air_velocity(b, &after.kinematics), Default::default(), Default::default());
    aero(&nova_server::attitude::sas::State { rotation: after.kinematics.rotation, angular_velocity: after.kinematics.angular_velocity }, com)
}

/// CTL-2, CTL-10: with SAS off nothing counters the aerodynamic moment:
/// the player flies, and with the stick let go the wheel is idle.
#[test]
fn with_sas_off_the_aerodynamic_moment_is_not_countered() {
    let (s, v, _, after, _) = held_in_air("sas-off-in-air", 3000.0, 150.0, false, true);
    assert!(moment_now(&s, v, &after).iter().any(|m| m.abs() > 1.0), "the air turns it");
    let answer = after.attitude.applied.clone();
    assert!(answer.parts.values().all(|p| p.is_idle()), "{answer:?}");
}

/// CTL-10, CTL-17: SAS takes out a foreseen aerodynamic moment beyond the
/// vessel's authority as far as its authority goes: held still at its
/// attitude, each control axis's torque
/// within its authority, against the moment on every axis it turns the
/// vessel about, and the authority used to its limit.
#[test]
fn sas_counters_the_aerodynamic_moment_within_its_authority() {
    let (s, v, _, after, _) = held_in_air("sas-bounded-in-air", 3000.0, 600.0, true, false);
    let moment = moment_now(&s, v, &after);
    let w = s.core.world();
    let axes = nova_server::attitude::actuators::control_axes(&after, &w.roster);
    let authority = after.attitude.authority;
    let about = |t: [f64; 3], i: usize| t[0] * axes[i][0] + t[1] * axes[i][1] + t[2] * axes[i][2];
    assert!((0..3).any(|i| about(moment, i).abs() > authority.torque_pos[i].max(authority.torque_neg[i])), "beyond its authority: {moment:?} against {authority:?}");
    let answer = after.attitude.applied.clone();
    let wheel = answer.parts.values().map(|p| p.wheel).fold([0.0; 3], |a, t| [a[0] + t[0], a[1] + t[1], a[2] + t[2]]);
    for (i, &t) in wheel.iter().enumerate() {
        let (pos, neg) = (authority.torque_pos[i], authority.torque_neg[i]);
        assert!(t <= pos * (1.0 + 1e-9) && -t <= neg * (1.0 + 1e-9), "axis {i}: {t} N m within {pos}/{neg}");
        let m = about(moment, i);
        if m.abs() > 0.01 * pos.max(neg) {
            assert!(t * m < 0.0, "axis {i}: {t} N m against {m} N m");
        }
    }
    assert!((0..3).any(|i| wheel[i].abs() >= 0.99 * authority.torque_pos[i].min(authority.torque_neg[i])), "saturated: {wheel:?}");
}

/// CTL-10, CTL-16: held still at its attitude, SAS asks for
/// the opposite of the aerodynamic moment it foresees there, within its
/// authority: the wheel's torque cancels the moment on every control
/// axis.
#[test]
fn sas_cancels_the_aerodynamic_moment_it_foresees() {
    let (s, v, _, after, _) = held_in_air("sas-cancels-in-air", 3000.0, 150.0, true, false);
    let moment = moment_now(&s, v, &after);
    let w = s.core.world();
    let axes = nova_server::attitude::actuators::control_axes(&after, &w.roster);
    let authority = after.attitude.authority;
    let about = |t: [f64; 3], i: usize| t[0] * axes[i][0] + t[1] * axes[i][1] + t[2] * axes[i][2];
    let answer = after.attitude.applied.clone();
    let wheel = answer.parts.values().map(|p| p.wheel).fold([0.0; 3], |a, t| [a[0] + t[0], a[1] + t[1], a[2] + t[2]]);
    let size = (0..3).map(|i| about(moment, i).abs()).fold(0.0, f64::max);
    assert!(size > 0.05 * authority.torque_pos[0], "the moment is worth countering: {moment:?}");
    for (i, &t) in wheel.iter().enumerate() {
        let m = about(moment, i);
        assert!(m.abs() < authority.torque_pos[i].min(authority.torque_neg[i]), "within authority on axis {i}");
        assert!((t + m).abs() < 1e-6 * size, "axis {i}: {t} N m against {m} N m");
    }
}
