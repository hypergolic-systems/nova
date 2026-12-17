//! Each materialised vessel's aerodynamic model, built by the server
//! (specs/design/aero.md; plan Decision 11): the core driven in-process on
//! the compiled-in fixture catalogue, whose parts have models.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::session::{build_dart, dart_catalog, Session, KSP, UI};
use nova_aero::build::build;
use nova_aero::model::Model;
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::editor::Editor;
use nova_server::aero::{aero_key, doc_shape, vessel_shape, REBUILD_INTERVAL_S};
use nova_server::catalog::{Catalog, DeployDef, PartDef};
use nova_server::core::{Config, Core, Input};
use nova_server::meshes::ShapeKey;

/// [`Session::new`], with development commands on (`DevPlace`).
fn session(name: &str, catalog: Catalog) -> Session {
    let core = Core::with_catalog(
        Config {
            data_dir: common::session::data_dir(&format!("aero-{name}")),
            dev: false,
            dev_commands: true,
            token: "t".into(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: "ws://x/topics".into(),
            log_path: String::new(),
        },
        catalog,
    );
    let mut s = Session { core, now: 0.0, next: 1, outs: Vec::new() };
    s.feed(Input::ControlOpened(KSP));
    s.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
    s.feed(Input::TopicOpened(UI));
    s.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
    s.command(cp::command::Op::NewGame(cp::NewGame::default()));
    s
}

/// A physics frame at `ut`, every separation carried out.
fn frame(s: &mut Session, ut: f64) {
    let seq = s.next as u64;
    s.next += 1;
    let epoch = s.core.epoch();
    s.control(cp::client_to_server::Kind::Frame(cp::FrameInput { seq, epoch, ut, warp_rate: 1.0, separations_applied: u32::MAX, ..Default::default() }));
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
/// own parts once the interval since the last build has passed.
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
    assert!(s.core.aero_pending().contains(&v) && s.core.aero_pending().contains(&new));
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

    // A quicksave answers once KSP has sent the snapshot it asks for.
    let id = s.next;
    s.next += 1;
    let out = s.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(cp::command::Op::Quicksave(cp::Quicksave {})) }));
    let snapshot = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SnapshotRequest(r)) => Some(r.id),
            _ => None,
        })
        .expect("a snapshot asked for");
    let seq = s.next as u64;
    s.next += 1;
    let epoch = s.core.epoch();
    s.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
        seq,
        epoch,
        ut: 0.02,
        warp_rate: 1.0,
        separations_applied: u32::MAX,
        snapshots: vec![cp::Snapshot { id: snapshot, vessels: vec![] }],
        ..Default::default()
    }));
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    frame(&mut s, 0.02);
    let (loaded, _) = s.core.aero_models().get(v).map(|(m, n)| (m.clone(), n)).expect("a model after the quickload");
    assert!(Arc::ptr_eq(&launched, &loaded), "the quickload took the model kept, not a new build");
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
    assert!(!s.core.aero_pending().contains(&ghost));

    // Out of flight nothing is materialised: no model is kept.
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 }));
    frame(&mut s, 4.0);
    assert!(s.core.bubble().is_empty());
    assert!(s.core.aero_models().get(active).is_none() && s.core.aero_models().get(ghost).is_none());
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
