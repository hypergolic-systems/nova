//! Each materialised vessel's aerodynamic model, built by the server
//! (specs/design/aero.md; plan Decision 11): the core driven in-process on
//! the compiled-in fixture catalogue, whose parts have models.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::session::{Session, KSP, UI};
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

/// Builds the dart in the editor: a nose cone on a probe core, on a tank
/// and an engine, with two fins on the tank's sides, as KSP's editor
/// places them (fixtures/make_models.py: each part's origin at its middle).
fn build_dart(s: &mut Session) {
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
    let mut e = Editor::new("Dart");
    let probe = e.pick("probeCore");
    let nose = e.add("fixtureNoseCone", probe);
    e.place(nose, [0.0, 0.4, 0.0], None);
    let tank = e.add("boosterTank", probe);
    e.place(tank, [0.0, -1.7, 0.0], None);
    let engine = e.add("boosterEngine", tank);
    e.place(engine, [0.0, -3.8, 0.0], None);
    // A fin's span is along its −X: one as it is on the −X side, one
    // turned half round Y on the +X side.
    let left = e.add("fixtureFin", tank);
    e.place(left, [-0.625, -2.7, 0.0], None);
    let right = e.add("fixtureFin", tank);
    e.place(right, [0.625, -2.7, 0.0], None);
    e.rotate(right, [0.0, 1.0, 0.0, 0.0]);
    s.report(&mut e);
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

/// AERO-15: a document and the vessel launched from it have the same model.
/// With a stock install, the slice on its shipped definitions too.
#[test]
fn a_launched_vessel_gets_a_model_and_the_editor_the_same_one() {
    let mut s = session("dart", Catalog::builtin().clone());
    build_dart(&mut s);
    editor_equals_flight(&mut s);
    // The fins are wings, and each part has its share of the body.
    let v = s.core.world().active_vessel;
    let (model, _) = s.core.aero_models().get(v).unwrap();
    assert_eq!(model.parts.iter().filter(|p| p.wing.is_some()).count(), 2);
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

/// Models are built for materialised vessels only: not for a vessel on
/// rails far away, and none outside flight.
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
