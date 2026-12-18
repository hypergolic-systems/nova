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
use nova_server::aero::{aero_key, air_velocity, doc_shape, model_from_proto, model_to_proto, vessel_shape, REBUILD_INTERVAL_S};
use nova_server::world::{ChuteState, Situation};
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
/// own parts at once, whatever the interval (the `Separate` carries them),
/// and every model built has been sent.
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
    assert!(s.core.aero_pending().is_empty(), "every model built has been sent");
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

// ---- Models on the control channel ------------------------------------------

/// Every control message the session has had, in order.
fn sent(s: &Session) -> Vec<cp::server_to_client::Kind> {
    s.outs.iter().flat_map(|o| &o.control).filter_map(|(_, m)| m.kind.clone()).collect()
}

fn reconciles(s: &Session) -> Vec<cp::Reconcile> {
    sent(s)
        .into_iter()
        .filter_map(|k| match k {
            cp::server_to_client::Kind::Reconcile(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn set_aero_models(s: &Session) -> Vec<cp::AeroModel> {
    sent(s)
        .into_iter()
        .filter_map(|k| match k {
            cp::server_to_client::Kind::SetAeroModel(m) => m.model,
            _ => None,
        })
        .collect()
}

/// AERO-3: what the control channel carries is the model the server
/// built, all of it but the editor's area distribution: the dart's, and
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
    let refused = |what: &str, change: &dyn Fn(&mut cp::AeroModel)| {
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
        p.parts[0].canopy = Some(cp::Canopy { area_m2: f64::NAN, drag_coefficient: 1.0, point: Some(cp::Vec3d::default()), max_deploy_q_pa: 0.0 })
    });
    // No exposed faces at all reads as none exposed.
    let mut none = good.clone();
    none.parts[0].exposed_faces_m2.clear();
    assert_eq!(model_from_proto(&none).expect("no faces is a model").parts[0].exposed_faces_m2, [0.0; 6]);
}

/// AERO-3: a `Reconcile` gives every vessel it materialises its model,
/// each of that vessel's parts, in order.
#[test]
fn reconcile_carries_a_model_for_every_materialised_vessel() {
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
    frame(&mut s, 0.04);
    assert!(s.core.bubble().contains(&dart) && s.core.bubble().contains(&other), "both are materialised");
    let r = reconciles(&s).into_iter().rev().find(|r| r.vessels.len() == 2).expect("a Reconcile materialising both");
    for d in &r.vessels {
        let model = d.aero.as_ref().unwrap_or_else(|| panic!("vessel {} carries a model", d.vessel));
        assert_eq!(model.vessel, d.vessel);
        let parts: Vec<u32> = model.parts.iter().map(|p| p.part).collect();
        assert_eq!(parts, s.core.world().vessels[&d.vessel].part_ids(), "vessel {}'s parts", d.vessel);
        assert!(model_from_proto(model).is_some(), "a model the client can read");
    }
    // Every Reconcile in flight carries one for each vessel it materialises.
    for r in reconciles(&s) {
        assert!(r.vessels.iter().all(|d| d.aero.as_ref().is_some_and(|m| m.vessel == d.vessel)));
    }
}

/// AERO-4: a model rebuilt because the vessel's shape changed (the dart's
/// panel has unfolded) is sent once, after the interval, as a
/// `SetAeroModel` whose serial is above the one the `Reconcile` carried.
#[test]
fn a_rebuild_is_sent_as_set_aero_model_with_a_higher_serial() {
    let mut s = session("set-aero", dart_catalog());
    build_dart(&mut s);
    let v = launch(&mut s, "");
    frame(&mut s, 0.0);
    let first = reconciles(&s)
        .iter()
        .rev()
        .find_map(|r| r.vessels.iter().find(|d| d.vessel == v).and_then(|d| d.aero.clone()))
        .expect("the launch's Reconcile carries the dart's model");
    let panel = s.core.world().vessels[&v].parts.iter().find(|p| p.name == "solarPanel").unwrap().id;
    frame(&mut s, 0.2);
    s.ui(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![panel], extended: true }));
    let mut ut = 0.2;
    while ut < 1.0 {
        ut += 0.02;
        frame(&mut s, ut);
    }
    assert!(set_aero_models(&s).is_empty(), "nothing is sent within the interval");
    while ut < 2.0 * REBUILD_INTERVAL_S {
        ut += 0.02;
        frame(&mut s, ut);
    }
    let sent = set_aero_models(&s);
    assert_eq!(sent.len(), 1, "one rebuild, sent once");
    assert_eq!(sent[0].vessel, v);
    assert!(sent[0].serial > first.serial, "{} after {}", sent[0].serial, first.serial);
    assert_eq!(Some(sent[0].serial), serial(&s, v), "the model the server holds");
    assert_ne!(model_from_proto(&sent[0]), model_from_proto(&first), "the unfolded panel's model");
}

/// AERO-4: a quickload's `Reconcile` gives each vessel the model it had
/// before, taken from those kept, under a new serial.
#[test]
fn a_quickload_sends_the_models_it_kept() {
    let mut s = session("quickload-sends", dart_catalog());
    build_dart(&mut s);
    let v = launch(&mut s, "");
    frame(&mut s, 0.0);
    let model_of = |r: &cp::Reconcile| r.vessels.iter().find(|d| d.vessel == v).and_then(|d| d.aero.clone());
    let before = reconciles(&s).iter().rev().find_map(model_of).expect("the launch's model");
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
    let reconciled = reconciles(&s).len();
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    let after = reconciles(&s)[reconciled..].iter().find_map(model_of).expect("the quickload's Reconcile carries the model");
    assert!(after.serial > before.serial, "a new serial: {} after {}", after.serial, before.serial);
    assert_eq!(cp::AeroModel { serial: 0, ..after }, cp::AeroModel { serial: 0, ..before }, "the same model");
    assert!(set_aero_models(&s).is_empty(), "nothing left to send after");
    frame(&mut s, 0.04);
    assert!(set_aero_models(&s).is_empty(), "nothing left to send after");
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

/// A physics frame at `ut` with the vessel under physics `altitude_m`
/// above the body's radius, falling at 50 m/s.
fn fly(s: &mut Session, v: u32, body: u32, ut: f64, altitude_m: f64) {
    let (radius, _) = kerbin(s, body);
    let seq = s.next as u64;
    s.next += 1;
    let epoch = s.core.epoch();
    let r = radius + altitude_m;
    let kinematics = cp::Kinematics {
        body,
        position: Some(cp::Vec3d { x: r, y: 0.0, z: 0.0 }),
        velocity: Some(cp::Vec3d { x: -50.0, y: 0.0, z: 0.0 }),
        rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
        angular_velocity: Some(cp::Vec3d::default()),
        situation: cp::Situation::Flying as i32,
    };
    s.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
        seq,
        epoch,
        ut,
        warp_rate: 1.0,
        separations_applied: u32::MAX,
        vessels: vec![cp::VesselInput { vessel: v, kinematics: Some(kinematics), packed: false, poses: vec![] }],
        ..Default::default()
    }));
}

fn chute_state(s: &Session, v: u32, chute: u32) -> Option<ChuteState> {
    s.core.world().vessels[&v].part(chute).and_then(|p| p.chute)
}

/// Every output sent for `part`, in order, from frames and reconciles.
fn part_outputs(s: &Session, part: u32) -> Vec<cp::PartOutput> {
    sent(s)
        .into_iter()
        .flat_map(|k| match k {
            cp::server_to_client::Kind::Frame(f) => f.vessels.into_iter().flat_map(|v| v.parts).collect::<Vec<_>>(),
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
    fly(&mut s, v, body, 0.04, dense);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Semi), "dense enough");
    fly(&mut s, v, body, 0.06, dense);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Semi), "above its altitude");
    fly(&mut s, v, body, 0.08, low);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Full { since: 0.08 }), "below its altitude");
    fly(&mut s, v, body, 0.10, dense);
    assert_eq!(chute_state(&s, v, chute), Some(ChuteState::Full { since: 0.08 }), "it stays open");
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

/// AERO-16: the drag share sent is a ramp: 0 stowed and armed, the
/// semi-deployed fraction semi-deployed, then from it at `since` to 1 at
/// `since + deploy_s`; sent when it changes, not every frame.
#[test]
fn chute_drag_share_ramps_from_semi_to_full_over_deploy_s() {
    let (mut s, v, chute, body) = chute_probe("chute-ramp", Catalog::builtin().clone());
    let def = s.core.catalog().part("fixtureChute").unwrap().parachute.clone().unwrap();
    let at = |r: &cp::Ramp, ut: f64| (r.value + r.rate * (ut - r.ut)).clamp(0.0, 1.0);
    let mut ut = 0.0;
    fly(&mut s, v, body, ut, 40_000.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    let before = part_outputs(&s, chute).len();
    for _ in 0..10 {
        ut += 0.02;
        fly(&mut s, v, body, ut, def.deploy_altitude_m * 5.0);
    }
    let semi: Vec<cp::PartOutput> = part_outputs(&s, chute)[before..].to_vec();
    let last = semi.last().expect("the change is sent");
    assert_eq!(last.chute_state, cp::ChuteState::Semi as i32);
    let r = last.chute.unwrap();
    assert_eq!((at(&r, ut), at(&r, ut + 100.0)), (def.semi_deployed_fraction, def.semi_deployed_fraction));
    assert!(semi.len() <= 2, "sent once per change, not per frame: {} outputs", semi.len());

    let before = part_outputs(&s, chute).len();
    ut += 0.02;
    let since = ut;
    fly(&mut s, v, body, ut, def.deploy_altitude_m * 0.5);
    for _ in 0..10 {
        ut += 0.02;
        fly(&mut s, v, body, ut, def.deploy_altitude_m * 0.5);
    }
    let full: Vec<cp::PartOutput> = part_outputs(&s, chute)[before..].to_vec();
    assert_eq!(full.len(), 1, "sent once, as it began");
    assert_eq!(full[0].chute_state, cp::ChuteState::Full as i32);
    let r = full[0].chute.unwrap();
    assert!((at(&r, since) - def.semi_deployed_fraction).abs() < 1e-12);
    assert!((at(&r, since + def.deploy_s / 2.0) - (1.0 + def.semi_deployed_fraction) / 2.0).abs() < 1e-12);
    assert!((at(&r, since + def.deploy_s) - 1.0).abs() < 1e-12);
    assert_eq!(at(&r, since + 10.0 * def.deploy_s), 1.0);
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
    assert_eq!(open, Some(ChuteState::Full { since: 0.02 }));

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
        ut: 0.04,
        warp_rate: 1.0,
        separations_applied: u32::MAX,
        snapshots: vec![cp::Snapshot { id: snapshot, vessels: vec![] }],
        ..Default::default()
    }));
    // Stowed again in the world, then the save loaded.
    s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    let launched = s.core.world().vessels.values().flat_map(|v| &v.parts).find(|p| p.name == "fixtureChute").and_then(|p| p.chute);
    assert_eq!(launched, Some(ChuteState::Stowed), "a revert to launch stows it");
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(chute_state(&s, v, chute), open, "the save's");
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
    let with = |stage: Option<i32>| {
        let mut file = saved.clone();
        let pv = file.vessels.iter_mut().find(|pv| pv.structure.as_ref().is_some_and(|s| s.persistent_id == v)).expect("the vessel saved");
        let st = pv.state.as_mut().unwrap().parts.iter_mut().find(|p| p.id == chute).expect("the chute's state");
        st.parachute = stage.map(|stage| pb::ParachuteState { stage, since: 0.02 });
        nova_server::save::from_proto_with(&catalog, &file)
    };
    let stage_of = |w: &nova_server::world::World| w.vessels[&v].part(chute).and_then(|p| p.chute);
    assert_eq!(stage_of(&with(Some(pb::ChuteStage::Full as i32)).unwrap()), Some(ChuteState::Full { since: 0.02 }));
    assert_eq!(stage_of(&with(None).unwrap()), Some(ChuteState::Stowed), "no state: stowed");
    assert!(with(Some(pb::ChuteStage::Unspecified as i32)).is_err(), "an unspecified stage");
    assert!(with(Some(99)).is_err(), "a stage that is none");
}

/// AERO-17: a canopy's strength travels in the model it is flown with
/// (`Canopy.max_deploy_q_pa`, the definition's); 0 for a definition that
/// gives none.
#[test]
fn the_canopy_s_strength_travels_in_the_model() {
    let canopy = |catalog: Catalog| {
        let (mut s, v, chute, body) = chute_probe("chute-strength", catalog);
        fly(&mut s, v, body, 0.0, 40_000.0);
        let r = reconciles(&s).into_iter().rev().find_map(|r| r.vessels.into_iter().find(|d| d.vessel == v)).expect("the launch's Reconcile");
        let model = r.aero.expect("a model");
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

// ---- The aerodynamic moment in the attitude prediction (architecture §5.1, CTL-10)

/// The `attitude` craft launched, SAS on if `sas`, flown four frames,
/// with the player pitching if `pitch_first` (so that the measured answer
/// is far from those in flight), every answer `delay` frames behind, then
/// one frame with the stick let go; all at `altitude_m` above the body's
/// radius, `speed` m/s through the air at 10° to its axis. Returns the session, the vessel, the
/// vessel before that frame and after it, and that frame's step (as the
/// core takes it: the difference of the two frames' UTs).
fn held_in_air(name: &str, altitude_m: f64, speed: f64, sas: bool, pitch_first: bool, delay: u64) -> (Session, u32, nova_server::world::Vessel, nova_server::world::Vessel, f64) {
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
    let mut ut = 0.0;
    let mut fly = |s: &mut Session, pitch: Option<f64>| {
        ut += 0.02;
        let seq = s.next as u64;
        s.next += 1;
        let epoch = s.core.epoch();
        let kinematics = cp::Kinematics {
            body,
            position: Some(cp::Vec3d { x: r, y: 0.0, z: 0.0 }),
            velocity: Some(cp::Vec3d { x: velocity[0], y: velocity[1], z: velocity[2] }),
            rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
            angular_velocity: Some(cp::Vec3d::default()),
            situation: cp::Situation::Flying as i32,
        };
        s.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq,
            epoch,
            ut,
            warp_rate: 1.0,
            separations_applied: u32::MAX,
            applied: seq.saturating_sub(1 + delay),
            vessels: vec![cp::VesselInput { vessel: v, kinematics: Some(kinematics), packed: false, poses: vec![] }],
            controls: pitch.map(|p| cp::Controls { vessel: 0, throttle: 0.0, pitch: p, ..Default::default() }),
            ..Default::default()
        }));
    };
    // SAS switched on where the vessel is flown, so that it holds that
    // attitude (CTL-9), not the pad's.
    fly(&mut s, pitch_first.then_some(1.0));
    if sas {
        s.ui(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    }
    for _ in 0..3 {
        fly(&mut s, pitch_first.then_some(1.0));
    }
    let (before, ut_before) = (s.core.world().vessels[&v].clone(), s.core.world().ut);
    fly(&mut s, None);
    let after = s.core.world().vessels[&v].clone();
    let dt = s.core.world().ut - ut_before;
    let k = &after.kinematics;
    let moving = air_velocity(&b, k);
    for i in 0..3 {
        assert!((moving[i] - through_air[i]).abs() < 1e-6, "{moving:?}");
    }
    assert_eq!(after.attitude.sas, sas);
    (s, v, before, after, dt)
}

/// The vessel as `control_attitude` met it this frame: `after`, with
/// what attitude control keeps from frame to frame as it was `before`.
fn as_met(before: &nova_server::world::Vessel, after: &nova_server::world::Vessel) -> nova_server::world::Vessel {
    let mut copy = after.clone();
    let (a, b) = (&mut copy.attitude, &before.attitude);
    a.hold = b.hold;
    a.integral = b.integral;
    a.sent = b.sent.clone();
    a.authority = b.authority;
    a.authority_kept = b.authority_kept.clone();
    a.controlled_from = b.controlled_from;
    copy
}

/// The answer `attitude::control_vessel` gives the vessel as the core met
/// it, three answers in flight, with `external` as the torque predicted.
fn answer_with(s: &Session, before: &nova_server::world::Vessel, after: &nova_server::world::Vessel, dt: f64, external: &dyn Fn(&nova_server::attitude::sas::State, [f64; 3]) -> [f64; 3]) -> nova_server::attitude::Allocation {
    let w = s.core.world();
    let mut copy = as_met(before, after);
    nova_server::attitude::control_vessel(&mut copy, &w.roster, w.kerbal_mass_kg, Some(&[0.0; 6]), w.ut, dt, 3, external)
        .expect("a controlled vessel")
}

/// Architecture §5.1, CTL-10: the prediction across the answers in flight
/// steps the aerodynamic moment of the model the core holds, in air; above
/// the atmosphere it steps none.
#[test]
fn the_prediction_steps_the_aerodynamic_moment() {
    let (s, v, before, after, dt) = held_in_air("prediction-in-air", 3000.0, 150.0, true, true, 3);
    let answer = after.attitude.sent.back().expect("an answer").1.clone();
    let (model, _) = s.core.aero_models().get(v).expect("a model");
    let w = s.core.world();
    let b = s.core.bodies().bodies().iter().find(|b| b.id.0 == after.kinematics.body).unwrap();
    let p = after.kinematics.position;
    let altitude = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - b.radius;
    let air = nova_server::aero::air(b.atmosphere.as_ref(), altitude);
    assert!(air.density_kg_m3 > 0.0, "in air");
    let com = nova_server::attitude::mass::mass_props(&as_met(&before, &after), w.ut, w.kerbal_mass_kg).com;
    let exhaust = after.parts.iter().filter(|p| p.def().is_some_and(|d| d.engine.is_some())).map(|p| (p.id, p.thrust_fraction)).collect();
    let chutes = after.parts.iter().filter_map(|p| p.chute_share(w.ut).map(|l| (p.id, l.at(w.ut, 1.0)))).collect();
    let aero = nova_server::aero::prediction_torque(model, air, air_velocity(b, &after.kinematics), exhaust, chutes);
    let still = nova_server::attitude::sas::State { rotation: after.kinematics.rotation, angular_velocity: after.kinematics.angular_velocity };
    let moment = aero(&still, com);
    assert!(moment.iter().any(|m| m.abs() > 1.0), "the air turns the vessel: {moment:?}");

    assert_eq!(answer, answer_with(&s, &before, &after, dt, &aero), "the core's answer steps the moment");
    assert_ne!(answer, answer_with(&s, &before, &after, dt, &|_, _| [0.0; 3]), "and the moment changes it");

    let (s, _, before, after, dt) = held_in_air("prediction-in-vacuum", 100_000.0, 150.0, true, true, 3);
    let answer = after.attitude.sent.back().expect("an answer").1.clone();
    assert_eq!(answer, answer_with(&s, &before, &after, dt, &|_, _| [0.0; 3]), "above the atmosphere no moment is predicted");
}

/// The aerodynamic moment on the craft as the core foresees it this frame:
/// the model it holds, at the vessel's state and centre of mass now.
fn moment_now(s: &Session, v: u32, after: &nova_server::world::Vessel) -> [f64; 3] {
    let (model, _) = s.core.aero_models().get(v).expect("a model");
    let w = s.core.world();
    let b = s.core.bodies().bodies().iter().find(|b| b.id.0 == after.kinematics.body).unwrap();
    let p = after.kinematics.position;
    let air = nova_server::aero::air(b.atmosphere.as_ref(), (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - b.radius);
    let com = nova_server::attitude::mass::mass_props(after, w.ut, w.kerbal_mass_kg).com;
    let aero = nova_server::aero::prediction_torque(model, air, air_velocity(b, &after.kinematics), Default::default(), Default::default());
    aero(&nova_server::attitude::sas::State { rotation: after.kinematics.rotation, angular_velocity: after.kinematics.angular_velocity }, com)
}

/// CTL-2, CTL-10: with SAS off nothing counters the aerodynamic moment:
/// the player flies, and with the stick let go the wheel is idle.
#[test]
fn with_sas_off_the_aerodynamic_moment_is_not_countered() {
    let (s, v, _, after, _) = held_in_air("sas-off-in-air", 3000.0, 150.0, false, true, 3);
    assert!(moment_now(&s, v, &after).iter().any(|m| m.abs() > 1.0), "the air turns it");
    let answer = after.attitude.sent.back().expect("an answer").1.clone();
    assert!(answer.parts.values().all(|p| p.is_idle()), "{answer:?}");
}

/// CTL-10, CTL-17: SAS takes out a foreseen aerodynamic moment beyond the
/// vessel's authority as far as its authority goes: held still at its
/// attitude with every answer applied at once, each control axis's torque
/// within its authority, against the moment on every axis it turns the
/// vessel about, and the authority used to its limit.
#[test]
fn sas_counters_the_aerodynamic_moment_within_its_authority() {
    let (s, v, _, after, _) = held_in_air("sas-bounded-in-air", 3000.0, 600.0, true, false, 0);
    let moment = moment_now(&s, v, &after);
    let w = s.core.world();
    let axes = nova_server::attitude::actuators::control_axes(&after, &w.roster);
    let authority = after.attitude.authority;
    let about = |t: [f64; 3], i: usize| t[0] * axes[i][0] + t[1] * axes[i][1] + t[2] * axes[i][2];
    assert!((0..3).any(|i| about(moment, i).abs() > authority.torque_pos[i].max(authority.torque_neg[i])), "beyond its authority: {moment:?} against {authority:?}");
    let answer = after.attitude.sent.back().expect("an answer").1.clone();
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

/// CTL-10, CTL-16: held still at its attitude, every answer applied at
/// once (so that the state SAS acts on is the one reported), SAS asks for
/// the opposite of the aerodynamic moment it foresees there, within its
/// authority: the wheel's torque cancels the moment on every control
/// axis.
#[test]
fn sas_cancels_the_aerodynamic_moment_it_foresees() {
    let (s, v, _, after, _) = held_in_air("sas-cancels-in-air", 3000.0, 150.0, true, false, 0);
    let moment = moment_now(&s, v, &after);
    let w = s.core.world();
    let axes = nova_server::attitude::actuators::control_axes(&after, &w.roster);
    let authority = after.attitude.authority;
    let about = |t: [f64; 3], i: usize| t[0] * axes[i][0] + t[1] * axes[i][1] + t[2] * axes[i][2];
    let answer = after.attitude.sent.back().expect("an answer").1.clone();
    let wheel = answer.parts.values().map(|p| p.wheel).fold([0.0; 3], |a, t| [a[0] + t[0], a[1] + t[1], a[2] + t[2]]);
    let size = (0..3).map(|i| about(moment, i).abs()).fold(0.0, f64::max);
    assert!(size > 0.05 * authority.torque_pos[0], "the moment is worth countering: {moment:?}");
    for (i, &t) in wheel.iter().enumerate() {
        let m = about(moment, i);
        assert!(m.abs() < authority.torque_pos[i].min(authority.torque_neg[i]), "within authority on axis {i}");
        assert!((t + m).abs() < 1e-6 * size, "axis {i}: {t} N m against {m} N m");
    }
}
