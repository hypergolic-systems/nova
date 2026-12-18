//! Payloads in the editor: a procedural part's dimensions are
//! configuration of the craft document, set from the UI, checked against
//! its definition, undoable, saved, counted in every figure and told to
//! KSP (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
//! §1 to §3).

mod common;

use std::collections::BTreeMap;

use common::payload_catalog;
use common::session::{build, build_on_nodes, editing_with, last_craft, subscribe_craft, Session};
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::compose;
use nova_server::preview;
use nova_server::shape::{self, Shape};
use tp::command::Op;

const PAYLOAD: &str = "NovaPayload";
const ADAPTER: &str = "NovaPayloadAdapter";

/// A small launcher: a probe core, a tank and an engine, a decoupler on
/// the core and a Payload on the decoupler. The decoupler is in no stage,
/// so that the Payload rides the whole burn. Returns the document's ids,
/// in that order.
fn launcher(s: &mut Session) -> Vec<u32> {
    let ids = build(s, "Launcher", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1)), ("decoupler", Some(0)), (PAYLOAD, Some(3))]);
    s.ui(Op::SetPartStage(tp::SetPartStage { parts: vec![ids[3]], to: Some(tp::set_part_stage::To::Unstaged(true)), vessel: 0 }));
    ids
}

fn session(name: &str) -> Session {
    let mut s = Session::new(name, payload_catalog());
    subscribe_craft(&mut s);
    s
}

fn set_shape(part: u32, dims: &[(&str, f64)]) -> Op {
    Op::SetPartShape(tp::SetPartShape { part, dims: dims.iter().map(|(k, v)| (k.to_string(), *v)).collect() })
}

/// The Payload's dimensions as the document resolves them.
fn payload_dims(s: &Session, part: u32) -> shape::PayloadDims {
    let doc = s.doc();
    let p = doc.part(part).expect("the Payload");
    let def = p.def.as_ref().and_then(|d| d.shape.as_ref()).expect("a shape");
    match shape::resolve(def, &p.config.shape) {
        Shape::Payload(d) => d,
        other => panic!("{other:?}"),
    }
}

/// The preview of the stage the engine fires in.
fn engine_stage(craft: &tp::EditorCraft, engine: u32) -> tp::StagePreview {
    craft.stages.iter().find(|st| st.parts.contains(&engine)).and_then(|st| st.preview.clone()).expect("the engine's stage has a preview")
}

#[test]
fn a_payloads_mass_is_its_configured_mass_in_every_figure() {
    let mut s = session("pay-mass");
    let ids = launcher(&mut s);
    let payload = ids[4];
    let before = last_craft(&s);
    let dry_before = s.doc().dry_mass();
    assert_eq!(before.parts.iter().find(|p| p.id == payload).unwrap().dry_mass, 2000.0, "the designed default mass");

    s.ui(set_shape(payload, &[(shape::MASS, 5000.0)]));
    let after = last_craft(&s);
    assert_eq!(after.parts.iter().find(|p| p.id == payload).unwrap().dry_mass, 5000.0);
    assert!((s.doc().dry_mass() - dry_before - 3000.0).abs() < 1e-9, "{} against {dry_before}", s.doc().dry_mass());
    let (dv0, dv1) = (engine_stage(&before, ids[2]).delta_v, engine_stage(&after, ids[2]).delta_v);
    assert!(dv1 < dv0, "the heavier payload is carried by the engine's stage: {dv1} m/s against {dv0} m/s");
    let (m0, m1) = (engine_stage(&before, ids[2]).start_mass, engine_stage(&after, ids[2]).start_mass);
    assert!((m1 - m0 - 3000.0).abs() < 1e-6, "{m1} against {m0}");
}

#[test]
fn an_adapter_counts_in_no_figure() {
    let figures = |with_adapter: bool| {
        let mut s = session(if with_adapter { "adapter-with" } else { "adapter-without" });
        let mut parts = vec![("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))];
        if with_adapter {
            parts.push((ADAPTER, Some(2)));
        }
        build(&mut s, "Spacecraft", &parts);
        let craft = last_craft(&s);
        let catalog = s.core.catalog().clone();
        let mass = s.doc().loaded_mass(&catalog);
        let stages: Vec<Option<tp::StagePreview>> = craft.stages.iter().map(|st| st.preview.clone()).collect();
        assert!(craft.preview_problem.is_empty(), "{}", craft.preview_problem);
        (craft.power_budget, mass, stages)
    };
    let (without, with) = (figures(false), figures(true));
    assert!(without.2.iter().any(|p| p.as_ref().is_some_and(|p| p.delta_v > 0.0)), "the spacecraft has a stage that burns");
    assert_eq!(with, without);
}

#[test]
fn a_shape_out_of_range_is_refused_whole() {
    let mut s = session("pay-range");
    let ids = launcher(&mut s);
    let payload = ids[4];
    let revision = s.doc().revision;
    let r = s.ui_result(set_shape(payload, &[(shape::LENGTH, 4.5), (shape::DIAMETER, 11.0)]));
    assert_eq!(r.status, tp::CommandStatus::InvalidArgument as i32, "{}", r.message);
    assert!(r.message.contains("diameter_m"), "{}", r.message);
    assert_eq!(s.doc().revision, revision);
    assert_eq!(payload_dims(&s, payload).length, 4.0);

    // A dimension the part does not have.
    let r = s.ui_result(set_shape(payload, &[(shape::LENGTH, 4.5), ("width_m", 1.0)]));
    assert_eq!(r.status, tp::CommandStatus::InvalidArgument as i32, "{}", r.message);
    assert!(r.message.contains("width_m"), "{}", r.message);
    // Not a number.
    let r = s.ui_result(set_shape(payload, &[(shape::LENGTH, f64::NAN)]));
    assert_eq!(r.status, tp::CommandStatus::InvalidArgument as i32, "{}", r.message);
    assert_eq!(s.doc().revision, revision);
    assert!(s.doc().part(payload).unwrap().config.shape.is_empty());

    // A part with no shape, and a part that is not there.
    let r = s.ui_result(set_shape(ids[1], &[(shape::LENGTH, 4.5)]));
    assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
    assert!(!r.message.contains(&ids[1].to_string()), "a message names parts by title: {}", r.message);
    let r = s.ui_result(set_shape(9999, &[(shape::LENGTH, 4.5)]));
    assert_eq!(r.status, tp::CommandStatus::UnknownTarget as i32, "{}", r.message);
    assert_eq!(s.doc().revision, revision);

    // The same value again changes nothing.
    s.ui(set_shape(payload, &[(shape::LENGTH, 4.5)]));
    let revision = s.doc().revision;
    s.ui(set_shape(payload, &[(shape::LENGTH, 4.5)]));
    assert_eq!(s.doc().revision, revision, "setting what is already set is no change");
}

#[test]
fn undo_restores_the_dimensions() {
    let mut s = session("pay-undo");
    let payload = launcher(&mut s)[4];
    s.ui(set_shape(payload, &[(shape::LENGTH, 6.0)]));
    s.ui(set_shape(payload, &[(shape::LENGTH, 8.0), (shape::MASS, 900.0)]));
    assert_eq!((payload_dims(&s, payload).length, payload_dims(&s, payload).mass), (8.0, 900.0));
    s.ui(Op::UndoCraft(tp::UndoCraft {}));
    assert_eq!((payload_dims(&s, payload).length, payload_dims(&s, payload).mass), (6.0, 2000.0));
    s.ui(Op::RedoCraft(tp::RedoCraft {}));
    assert_eq!((payload_dims(&s, payload).length, payload_dims(&s, payload).mass), (8.0, 900.0));
    // What the editor is told to hold after each says the same.
    let told = s.told();
    let part = told.parts.iter().find(|p| p.id == payload).unwrap();
    assert_eq!(part.shape.as_ref().unwrap().dims[shape::LENGTH], 8.0);
}

#[test]
fn dimensions_survive_saving_and_opening() {
    let mut s = session("pay-files");
    let payload = launcher(&mut s)[4];
    s.ui(set_shape(payload, &[(shape::LENGTH, 8.0)]));
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "Launcher".into() }));
    s.ui(Op::NewCraft(tp::NewCraft {}));
    assert!(s.doc().parts.is_empty());
    s.ui(Op::OpenCraft(tp::OpenCraft { name: "Launcher".into() }));
    let doc = s.doc();
    let opened = doc.parts.iter().find(|p| p.name == PAYLOAD).expect("the Payload");
    assert_eq!(opened.config.shape, BTreeMap::from([(shape::LENGTH.to_string(), 8.0)]));
    assert_eq!(payload_dims(&s, opened.id).length, 8.0);
    let craft = last_craft(&s);
    assert_eq!(craft.parts.iter().find(|p| p.id == opened.id).unwrap().shape, BTreeMap::from([(shape::LENGTH.to_string(), 8.0)]));
}

#[test]
fn ksp_is_told_the_resolved_shape() {
    let mut s = session("pay-ksp");
    let ids = launcher(&mut s);
    let payload = ids[4];
    let from = s.outs.len();
    s.ui(set_shape(payload, &[(shape::DIAMETER, 3.75)]));
    let sent: Vec<cp::EditorShapes> = s.outs[from..]
        .iter()
        .flat_map(|o| &o.control)
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::EditorShapes(e)) => Some(e.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "told once");
    let shapes = &sent[0].shapes;
    assert_eq!(shapes.len(), 1, "only the part that changed: {shapes:?}");
    let p = &shapes[0];
    assert_eq!((p.part, p.kind.as_str()), (payload, "payload"));
    let keys: Vec<&str> = p.dims.keys().map(String::as_str).collect();
    let mut expected = shape::ShapeKind::Payload.keys().to_vec();
    expected.sort();
    assert_eq!(keys, expected, "every dimension, defaults included");
    assert_eq!(p.dims[shape::DIAMETER], 3.75);
    assert_eq!((p.dims[shape::LENGTH], p.dims[shape::MASS]), (4.0, 2000.0));

    // Undo puts the old shape back in what the editor holds; every shaped
    // part carries its whole shape there, and no other part has one.
    s.ui(Op::UndoCraft(tp::UndoCraft {}));
    let told = s.told();
    let held = told.parts.iter().find(|p| p.id == payload).and_then(|p| p.shape.clone()).expect("a shaped part carries its shape");
    assert_eq!((held.part, held.kind.as_str(), held.dims.len()), (payload, "payload", 7));
    assert_eq!(held.dims[shape::DIAMETER], 2.5);
    assert!(told.parts.iter().filter(|p| p.id != payload).all(|p| p.shape.is_none()), "only a procedural part has a shape");
    s.ui(Op::RedoCraft(tp::RedoCraft {}));

    // A change that changes no dimension tells KSP nothing.
    let from = s.outs.len();
    s.ui(set_shape(payload, &[(shape::DIAMETER, 3.75)]));
    s.ui(Op::RenameCraft(tp::RenameCraft { name: "Other".into() }));
    assert!(!s.outs[from..].iter().flat_map(|o| &o.control).any(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::EditorShapes(_)))));
}

/// Every EditorShapes sent since `from`, in order.
fn shapes_sent(s: &Session, from: usize) -> Vec<cp::EditorShapes> {
    s.outs[from..]
        .iter()
        .flat_map(|o| &o.control)
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::EditorShapes(e)) => Some(e.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_copy_of_a_resized_payload_is_told_to_ksp_with_its_dimensions() {
    let (mut s, mut e) = editing_with("pay-copy", payload_catalog());
    let probe = e.pick("probeCore");
    s.report(&mut e);
    let decoupler = e.add("decoupler", probe);
    s.report(&mut e);
    let from = s.outs.len();
    let original = e.add(PAYLOAD, decoupler);
    s.report(&mut e);
    let payload = e.id(original);
    // A part new to the document is told with its shape, defaults and all.
    let sent = shapes_sent(&s, from);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].shapes.iter().map(|p| (p.part, p.dims[shape::DIAMETER])).collect::<Vec<_>>(), vec![(payload, 2.5)]);

    s.ui(set_shape(payload, &[(shape::DIAMETER, 3.75), (shape::LENGTH, 6.0)]));

    // Copied in KSP's editor and reported: the copy starts as its source
    // is configured, and KSP is told so under the copy's new id, after the
    // answer that gives it that id.
    let from = s.outs.len();
    let copy = e.copy(original)[0];
    let answer = s.command(cp::command::Op::StructureChanged(e.report())).editor.expect("ids");
    e.take_ids(&answer.part_ids).unwrap();
    let copy_id = e.id(copy);
    assert!(copy_id != 0 && copy_id != payload);
    let sent = shapes_sent(&s, from);
    assert_eq!(sent.len(), 1, "told once: {sent:?}");
    let told: Vec<(u32, f64, f64)> = sent[0].shapes.iter().map(|p| (p.part, p.dims[shape::DIAMETER], p.dims[shape::LENGTH])).collect();
    assert_eq!(told, vec![(copy_id, 3.75, 6.0)], "only the new part");
    let control = &s.outs.last().unwrap().control;
    let result_at = control.iter().position(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::Result(_)))).expect("a result");
    let shapes_at = control.iter().position(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::EditorShapes(_)))).expect("EditorShapes");
    assert!(shapes_at > result_at, "the shapes follow the answer that gives the copy its id");

    // A report that restates the document tells nothing.
    let from = s.outs.len();
    s.report(&mut e);
    assert!(shapes_sent(&s, from).is_empty());
}

/// The last CRAFT_FILES list the UI was sent.
fn last_craft_files(s: &Session) -> Vec<tp::CraftFileSummary> {
    s.outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter().rev())
        .flat_map(|(_, m)| m.events.iter().rev())
        .find_map(|e| match &e.kind {
            Some(tp::server_event::Kind::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::CraftFiles(c)) => Some(c.crafts.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("a CRAFT_FILES frame")
}

#[test]
fn craft_files_say_what_is_a_launcher_and_what_a_payload() {
    let mut s = session("pay-kinds");
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 78, topic: Some(tp::TopicRef { kind: tp::TopicKind::CraftFiles as i32, id: 0 }) }));
    let save = |s: &mut Session, name: &str| s.ui(Op::SaveCraft(tp::SaveCraft { name: name.into() }));

    let ids = build(&mut s, "Launcher", &[("probeCore", None), ("decoupler", Some(0)), (PAYLOAD, Some(1)), ("decoupler", Some(0)), (PAYLOAD, Some(3))]);
    assert_eq!(ids.len(), 5);
    save(&mut s, "Launcher");

    let ids = build(&mut s, "Spacecraft", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1)), (ADAPTER, Some(2))]);
    s.ui(set_shape(ids[3], &[(shape::DIAMETER, 1.25)]));
    save(&mut s, "Spacecraft");

    build(&mut s, "Twice", &[("probeCore", None), (ADAPTER, Some(0)), ("boosterTank", Some(0)), (ADAPTER, Some(2))]);
    save(&mut s, "Twice");

    build(&mut s, "Plain", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    save(&mut s, "Plain");

    let files = last_craft_files(&s);
    let kinds: Vec<(&str, u32, u32, f64)> = files.iter().map(|c| (c.name.as_str(), c.payload_slots, c.adapters, c.adapter_diameter)).collect();
    assert_eq!(kinds, vec![("Launcher", 2, 0, 0.0), ("Plain", 0, 0, 0.0), ("Spacecraft", 0, 1, 1.25), ("Twice", 0, 2, 0.0)]);
}

// ---- Launching a mission (design §4 to §6) ------------------------------------

/// A session on the catalogue composition needs (KSP's nodes for the
/// fixture's parts), with LAUNCH_SETUP subscribed.
fn mission_session(name: &str) -> Session {
    let mut s = Session::new(name, common::composing_catalog(1));
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 79, topic: Some(tp::TopicRef { kind: tp::TopicKind::LaunchSetup as i32, id: 0 }) }));
    s
}

/// Saved as craft file "L": a probe core, a tank and an engine under it, a
/// decoupler on its top and a Payload on the decoupler. The engine's stage
/// fires first, then the decoupler's. Returns the document's ids.
fn save_launcher(s: &mut Session) -> Vec<u32> {
    let ids = build_on_nodes(
        s,
        "L",
        &[
            ("probeCore", None),
            ("boosterTank", Some((0, "bottom", "top"))),
            ("boosterEngine", Some((1, "bottom", "top"))),
            ("decoupler", Some((0, "top", "bottom"))),
            (PAYLOAD, Some((3, "top", "bottom"))),
        ],
    );
    let last = s.doc().stages.len() as u32;
    s.ui(Op::SetPartStage(tp::SetPartStage { parts: vec![ids[3]], to: Some(tp::set_part_stage::To::NewStageAt(last)), vessel: 0 }));
    let doc = s.doc();
    let stage_of = |id: u32| doc.stages.iter().position(|st| st.parts.contains(&id));
    assert!(stage_of(ids[2]).is_some() && stage_of(ids[2]) < stage_of(ids[3]), "the engine fires before the decoupler: {:?}", doc.stages);
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "L".into() }));
    ids
}

/// Saved as craft file "P": a probe core, a tank, a vacuum engine and a
/// Payload Adapter under the engine.
fn save_payload(s: &mut Session) -> Vec<u32> {
    let ids = build_on_nodes(
        s,
        "P",
        &[
            ("probeCore", None),
            ("boosterTank", Some((0, "bottom", "top"))),
            ("vacEngine", Some((1, "bottom", "top"))),
            (ADAPTER, Some((2, "bottom", "top"))),
        ],
    );
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "P".into() }));
    ids
}

fn to_space_centre(s: &mut Session) {
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
}

fn draft(launcher: &str, payloads: &[&str]) -> tp::LaunchDraft {
    tp::LaunchDraft { launcher: launcher.into(), payloads: payloads.iter().map(|p| p.to_string()).collect(), ..Default::default() }
}

fn launch_mission(s: &mut Session, launcher: &str, payloads: &[&str]) -> tp::CommandResult {
    s.ui_result(Op::LaunchMission(tp::LaunchMission { draft: Some(draft(launcher, payloads)) }))
}

/// The last LAUNCH_SETUP frame.
fn last_setup(s: &Session) -> tp::LaunchSetup {
    s.outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter().rev())
        .flat_map(|(_, m)| m.events.iter().rev())
        .find_map(|e| match &e.kind {
            Some(tp::server_event::Kind::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::LaunchSetup(l)) => Some(l.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("a LAUNCH_SETUP frame")
}

fn part_names(v: &nova_server::world::Vessel) -> Vec<String> {
    v.parts.iter().map(|p| p.name.clone()).collect()
}

#[test]
fn a_mission_launches_the_launcher_with_its_payload() {
    let mut s = mission_session("mission-launch");
    save_launcher(&mut s);
    save_payload(&mut s);
    let payload_stages = s.doc().stages.iter().filter(|st| !st.parts.is_empty()).count();
    to_space_centre(&mut s);

    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let world = s.core.world();
    assert_eq!(world.scene, nova_server::world::Scene::Flight);
    assert_eq!(world.vessels.len(), 1);
    let v = &world.vessels[&world.active_vessel];
    assert_eq!(v.name, "P on L", "one payload: the mission is named for it");
    let names = part_names(v);
    assert!(names.iter().all(|n| n != PAYLOAD && n != ADAPTER), "no stand-in and no adapter flies: {names:?}");
    assert!(names.contains(&"vacEngine".to_string()), "the payload's parts fly: {names:?}");

    // The launcher's stages fire first; the decoupler's lets the payload go,
    // a vessel with exactly the stages it was built with.
    let launcher_stages = v.stages.len() - payload_stages;
    for _ in 0..launcher_stages {
        s.command(cp::command::Op::Stage(cp::Stage {}));
    }
    let world = s.core.world();
    assert_eq!(world.vessels.len(), 2, "the decoupler separated the payload");
    let payload = world.vessels.values().find(|v| v.parts.iter().any(|p| p.name == "vacEngine")).expect("the payload's vessel");
    // Rooted at the part it was mounted by.
    assert_eq!(part_names(payload), vec!["vacEngine", "boosterTank", "probeCore"]);
    assert_eq!(payload.stages.len(), payload_stages, "{:?}", payload.stages);
}

#[test]
fn an_empty_slot_refuses_the_launch() {
    let mut s = mission_session("mission-empty");
    save_launcher(&mut s);
    to_space_centre(&mut s);
    let r = launch_mission(&mut s, "L", &[""]);
    assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
    assert_eq!(r.message, "Payload 1 has no craft");
    assert!(s.core.world().vessels.is_empty());
    assert_eq!(s.core.world().scene, nova_server::world::Scene::SpaceCenter);
}

#[test]
fn a_missing_payload_file_refuses_and_changes_nothing() {
    let mut s = mission_session("mission-missing");
    save_launcher(&mut s);
    save_payload(&mut s);
    to_space_centre(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &["P"])) }));
    assert!(last_setup(&s).launchable, "{}", last_setup(&s).problem);
    s.ui(Op::DeleteCraftFile(tp::DeleteCraftFile { name: "P".into() }));
    assert!(!last_setup(&s).launchable, "the setup is worked out again when the files change");

    let before = nova_server::save::encode(s.core.world());
    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
    assert_eq!(r.message, "No craft file named P");
    assert_eq!(nova_server::save::encode(s.core.world()), before, "nothing changed");
}

#[test]
fn a_payload_craft_launches_alone_without_its_adapter() {
    let mut s = mission_session("mission-solo");
    save_payload(&mut s);
    to_space_centre(&mut s);
    let r = launch_mission(&mut s, "P", &[]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let world = s.core.world();
    assert_eq!(world.vessels.len(), 1);
    let v = &world.vessels[&world.active_vessel];
    assert_eq!(part_names(v), vec!["probeCore", "boosterTank", "vacEngine"]);
    assert_eq!(v.name, "P");
}

#[test]
fn the_last_payload_is_offered_again() {
    let mut s = mission_session("mission-again");
    save_launcher(&mut s);
    save_payload(&mut s);
    to_space_centre(&mut s);
    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    // Not from flight.
    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Unavailable as i32, "{}", r.message);
    assert_eq!(s.core.world().vessels.len(), 1);
    to_space_centre(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &[])) }));
    assert_eq!(last_setup(&s).draft.unwrap().payloads, vec!["P".to_string()]);
    // A choice the request makes is kept.
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("P", &[])) }));
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &["L"])) }));
    assert_eq!(last_setup(&s).draft.unwrap().payloads, vec!["L".to_string()]);
}

#[test]
fn the_setup_warns_without_refusing() {
    let mut s = mission_session("mission-heavy");
    let ids = save_launcher(&mut s);
    // A Payload rated at the least mass there is: any payload is heavier.
    s.ui(set_shape(ids[4], &[(shape::MASS, 10.0)]));
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "L".into() }));
    save_payload(&mut s);
    to_space_centre(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &["P"])) }));
    let setup = last_setup(&s);
    assert!(setup.launchable, "{}", setup.problem);
    assert_eq!(setup.problem, "");
    assert_eq!(setup.launcher_title, "L");
    assert_eq!(setup.default_name, "P on L");
    assert_eq!(setup.slots.len(), 1);
    let slot = &setup.slots[0];
    assert_eq!((slot.slot, slot.position.as_str(), slot.craft.as_str()), (0, "top", "P"));
    assert_eq!((slot.diameter, slot.length, slot.rating_kg), (2.5, 4.0, 10.0));
    assert!(slot.mass_kg > slot.rating_kg, "{} kg against {} kg", slot.mass_kg, slot.rating_kg);
    // The composed vehicle: the launcher's stages and the payload's, and
    // what it all weighs.
    assert_eq!(setup.stages.len(), 3, "{:?}", setup.stages);
    assert!(setup.mass > slot.mass_kg, "{} kg", setup.mass);

    // And it launches.
    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
}

#[test]
fn the_editors_document_launches_through_the_dialog() {
    let craft = |s: &mut Session| {
        build_on_nodes(s, "Plain", &[("probeCore", None), ("boosterTank", Some((0, "bottom", "top"))), ("boosterEngine", Some((1, "bottom", "top")))]);
    };
    let mut by_launch = mission_session("mission-doc-a");
    craft(&mut by_launch);
    by_launch.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] }));

    let mut by_mission = mission_session("mission-doc-b");
    craft(&mut by_mission);
    let r = launch_mission(&mut by_mission, "", &[]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    assert_eq!(by_mission.core.world().vessels.len(), 1);
    assert_eq!(nova_server::save::encode(by_mission.core.world()), nova_server::save::encode(by_launch.core.world()));
}

#[test]
fn reverting_a_pad_launch_opens_the_launcher_in_the_editor() {
    let mut s = mission_session("mission-revert");
    save_launcher(&mut s);
    save_payload(&mut s);
    to_space_centre(&mut s);
    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    s.command(cp::command::Op::RevertToEditor(cp::RevertToEditor {}));
    assert_eq!(s.core.world().scene, nova_server::world::Scene::Editor);
    let doc = s.doc();
    assert_eq!(doc.name, "L");
    assert!(doc.parts.iter().any(|p| p.name == PAYLOAD), "the launcher as it was saved, its Payload part and all");
}

#[test]
fn a_launcher_cannot_go_up_with_an_empty_slot_through_the_old_launch() {
    let mut s = mission_session("mission-old-launch");
    save_launcher(&mut s);
    let status = s.status(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] }));
    assert_eq!(status, cp::Status::Refused);
    assert!(s.core.world().vessels.is_empty(), "a Payload part never flies");
}

#[test]
fn the_composed_figures_are_the_editors_preview_of_the_composed_craft() {
    let mut s = mission_session("mission-figures");
    save_launcher(&mut s);
    let catalog = s.core.catalog().clone();
    let launcher = s.doc().to_craft(&catalog).expect("the launcher");
    save_payload(&mut s);
    let payload = s.doc().to_craft(&catalog).expect("the payload");
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &["P"])) }));
    let setup = last_setup(&s);
    assert!(setup.launchable, "{}", setup.problem);

    // No second rule: the same burn of the same composed craft.
    let composed = compose::compose(&catalog, &launcher, &[payload], &setup.default_name).expect("it composes");
    let (stages, mass) = preview::craft_stages(&catalog, &composed, &[]).expect("its figures");
    let got: Vec<preview::StagePreview> = setup
        .stages
        .iter()
        .map(|st| {
            let p = st.preview.clone().expect("a preview");
            preview::StagePreview { stage: 0, delta_v: p.delta_v, twr: p.twr, thrust: p.thrust, burn_time: p.burn_time, start_mass: p.start_mass, end_mass: p.end_mass }
        })
        .collect();
    let expected: Vec<preview::StagePreview> = stages.into_iter().map(|p| preview::StagePreview { stage: 0, ..p }).collect();
    assert_eq!(got, expected);
    assert_eq!(setup.mass, mass);
    assert!(got.iter().any(|p| p.delta_v > 0.0), "{got:#?}");
}

#[test]
fn the_setup_follows_the_document_in_the_editor() {
    let mut s = mission_session("mission-live");
    let ids = save_launcher(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("", &[])) }));
    assert_eq!(last_setup(&s).slots[0].rating_kg, 2000.0);
    s.ui(set_shape(ids[4], &[(shape::MASS, 3500.0)]));
    assert_eq!(last_setup(&s).slots[0].rating_kg, 3500.0, "the setup is worked out again as the document changes");
}

/// Whether the last LAUNCH_SETUP event is an absence.
fn setup_absent(s: &Session) -> bool {
    s.outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter().rev())
        .flat_map(|(_, m)| m.events.iter().rev())
        .find_map(|e| match &e.kind {
            Some(tp::server_event::Kind::Data(d)) if matches!(d.payload, Some(tp::topic_data::Payload::LaunchSetup(_))) => Some(false),
            Some(tp::server_event::Kind::Absent(a)) if a.sub == 79 => Some(true),
            _ => None,
        })
        .unwrap_or(false)
}

#[test]
fn a_launcher_carrying_its_own_adapter_is_refused() {
    // PAY-13: no vessel goes up with a stand-in in it. A launcher with a Payload Adapter
    // of its own would take it up with the composed craft.
    let mut s = mission_session("mission-own-adapter");
    build_on_nodes(
        &mut s,
        "L",
        &[
            ("probeCore", None),
            ("boosterTank", Some((0, "bottom", "top"))),
            ("boosterEngine", Some((1, "bottom", "top"))),
            ("decoupler", Some((0, "top", "bottom"))),
            (PAYLOAD, Some((3, "top", "bottom"))),
            (ADAPTER, Some((2, "bottom", "top"))),
        ],
    );
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "L".into() }));
    save_payload(&mut s);
    to_space_centre(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &["P"])) }));
    let setup = last_setup(&s);
    assert!(!setup.launchable);
    assert_eq!(setup.problem, "L carries a Payload Adapter");
    let before = nova_server::save::encode(s.core.world());
    let r = launch_mission(&mut s, "L", &["P"]);
    assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
    assert_eq!(r.message, "L carries a Payload Adapter");
    assert_eq!(nova_server::save::encode(s.core.world()), before, "nothing changed");

    // A plain craft is not touched by the rule.
    let r = launch_mission(&mut s, "P", &[]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
}

#[test]
fn the_interface_names_the_node_the_payload_is_on() {
    // PAY-17, interface: a 2.5 m Payload on a 1.25 m decoupler node, a 2.5 m adapter.
    let mut s = mission_session("mission-interface");
    let ids = save_launcher(&mut s);
    assert_eq!(payload_dims(&s, ids[4]).diameter, 2.5);
    let p = save_payload(&mut s);
    s.ui(set_shape(p[3], &[(shape::DIAMETER, 2.5)]));
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "P".into() }));
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("L", &["P"])) }));
    let slot = last_setup(&s).slots[0].clone();
    assert!(slot.interface_mismatch);
    assert_eq!((slot.adapter_diameter, slot.node_diameter), (2.5, 1.25));
}

#[test]
fn clearing_the_draft_ends_the_setup() {
    let mut s = mission_session("mission-clear");
    let ids = save_launcher(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("", &[])) }));
    assert!(!setup_absent(&s));
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: None }));
    assert!(setup_absent(&s), "LAUNCH_SETUP goes absent");
    let outs = s.outs.len();
    s.ui(set_shape(ids[4], &[(shape::MASS, 3500.0)]));
    assert!(setup_absent(&s), "a document change works nothing out");
    let sent_setup = s.outs[outs..].iter().flat_map(|o| o.topics.iter()).flat_map(|(_, m)| m.events.iter()).any(|e| matches!(&e.kind, Some(tp::server_event::Kind::Data(d)) if matches!(d.payload, Some(tp::topic_data::Payload::LaunchSetup(_)))));
    assert!(!sent_setup);
}

// ---- The crew of a mission (CREW-2, CREW-14) ---------------------------------

/// Saved as craft file "LC": a crew pod with a tank and an engine under
/// it, a decoupler on its top and a Payload on the decoupler.
fn save_crewed_launcher(s: &mut Session) -> Vec<u32> {
    let ids = build_on_nodes(
        s,
        "LC",
        &[
            ("crewPod", None),
            ("boosterTank", Some((0, "bottom", "top"))),
            ("boosterEngine", Some((1, "bottom", "top"))),
            ("decoupler", Some((0, "top", "bottom"))),
            (PAYLOAD, Some((3, "top", "bottom"))),
        ],
    );
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "LC".into() }));
    ids
}

/// Saved as craft file "PC": a crew pod on a Payload Adapter.
fn save_crewed_payload(s: &mut Session) {
    build_on_nodes(s, "PC", &[("crewPod", None), (ADAPTER, Some((0, "bottom", "top")))]);
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "PC".into() }));
}

/// Rows of the setup as (slot, part, seat, payload, kerbal).
fn crew_rows(setup: &tp::LaunchSetup) -> Vec<(u32, u32, u32, String, String)> {
    setup.seats.iter().map(|r| (r.slot, r.part, r.seat, r.payload.clone(), r.kerbal.clone())).collect()
}

fn pick(slot: u32, part: u32, seat: u32, kerbal: &str) -> tp::SeatPick {
    tp::SeatPick { slot, part, seat, kerbal: kerbal.into() }
}

#[test]
fn a_payloads_seats_are_in_the_crew_tab_under_its_name() {
    // CREW-14, rows: the composed vehicle's seats, launcher's then the
    // payload's, each payload's under its title; a file's parts are named
    // 1.. in file order.
    let mut s = mission_session("crew-payload");
    save_crewed_launcher(&mut s);
    save_crewed_payload(&mut s);
    to_space_centre(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("LC", &["PC"])) }));
    let setup = last_setup(&s);
    assert!(setup.launchable, "{}", setup.problem);
    let pilot = |n: &str| n.to_string();
    assert_eq!(crew_rows(&setup), vec![
        (0, 1, 0, String::new(), pilot("Jebediah Kerman")),
        (0, 1, 1, String::new(), pilot("Valentina Kerman")),
        (1, 1, 0, "PC".to_string(), String::new()),
        (1, 1, 1, "PC".to_string(), String::new()),
    ]);
    assert!(setup.seats.iter().all(|r| r.part_title == "Fixture Crew Pod" && r.title == "Pilot"), "{:?}", setup.seats);
    assert_eq!(setup.seats.iter().map(|r| r.console.as_str()).collect::<Vec<_>>(), ["flight", "remote", "flight", "remote"]);

    // The player puts Valentina at the payload's flight controls; it goes up so.
    let mut d = draft("LC", &["PC"]);
    d.set_crew = true;
    d.crew = vec![pick(0, 1, 0, "Jebediah Kerman"), pick(1, 1, 0, "Valentina Kerman")];
    let r = s.ui_result(Op::LaunchMission(tp::LaunchMission { draft: Some(d) }));
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let world = s.core.world();
    let v = &world.vessels[&world.active_vessel];
    let pods: Vec<Vec<Option<String>>> = v.parts.iter().filter(|p| p.name == "crewPod").map(|p| p.crew.clone()).collect();
    assert_eq!(pods, vec![vec![Some("Jebediah Kerman".into()), None], vec![Some("Valentina Kerman".into()), None]]);
}

#[test]
fn changing_a_payload_keeps_launcher_picks_and_drops_the_old_payloads() {
    // CREW-14: the player's picks are kept where the seat still exists;
    // a new payload's seats are pre-filled from the kerbals left.
    let mut s = mission_session("crew-change");
    save_crewed_launcher(&mut s);
    save_crewed_payload(&mut s);
    save_payload(&mut s);
    to_space_centre(&mut s);
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft("LC", &["PC"])) }));
    // Valentina at the launcher's controls, its remote console left empty;
    // Jebediah and Bob in the payload.
    let mut d = draft("LC", &["PC"]);
    d.set_crew = true;
    d.crew = vec![pick(0, 1, 0, "Valentina Kerman"), pick(1, 1, 0, "Jebediah Kerman"), pick(1, 1, 1, "Bob Kerman")];
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(d.clone()) }));
    assert_eq!(last_setup(&s).draft.unwrap().crew, d.crew);

    // Another payload, with no seats: the launcher's pick stays, the old
    // payload's go.
    d.payloads = vec!["P".into()];
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(d.clone()) }));
    let setup = last_setup(&s);
    assert!(setup.launchable, "{}", setup.problem);
    assert_eq!(setup.draft.clone().unwrap().crew, vec![pick(0, 1, 0, "Valentina Kerman")]);
    assert_eq!(crew_rows(&setup), vec![(0, 1, 0, String::new(), "Valentina Kerman".to_string()), (0, 1, 1, String::new(), String::new())]);

    // The crewed payload again: its seats pre-filled from who is left
    // (Jebediah at its flight controls; no pilot left for its remote
    // console), the launcher's seats as the player left them.
    let mut d = setup.draft.unwrap();
    d.payloads = vec!["PC".into()];
    s.ui(Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(d) }));
    let setup = last_setup(&s);
    assert_eq!(setup.draft.clone().unwrap().crew, vec![pick(0, 1, 0, "Valentina Kerman"), pick(1, 1, 0, "Jebediah Kerman")]);
    assert_eq!(crew_rows(&setup), vec![
        (0, 1, 0, String::new(), "Valentina Kerman".to_string()),
        (0, 1, 1, String::new(), String::new()),
        (1, 1, 0, "PC".to_string(), "Jebediah Kerman".to_string()),
        (1, 1, 1, "PC".to_string(), String::new()),
    ]);
}

/// A model with its part ids replaced by their index: a launch gives the
/// vessel's parts new ids, in the document's order.
fn model_by_index(model: &nova_aero::model::Model) -> nova_aero::model::Model {
    let mut m = model.clone();
    let index = |id: u32| model.parts.iter().position(|p| p.id == id).expect("a part of the model") as u32;
    m.unshaped = model.unshaped.iter().map(|id| index(*id)).collect();
    for (i, p) in m.parts.iter_mut().enumerate() {
        p.id = i as u32;
    }
    m
}

/// AERO-15 with PAY-8, PAY-14: a payload craft flies without its adapter, so the
/// editor's aerodynamic model of it has no adapter either, and is the
/// model of the vessel it launches.
#[test]
fn the_editors_model_of_a_payload_craft_has_no_adapter() {
    use nova_server::aero::{doc_shape, vessel_shape};
    let mut s = mission_session("aero-adapter-leaf");
    let ids = save_payload(&mut s);
    let doc = s.doc();
    let shape = doc_shape(&doc);
    assert!(shape.parts.iter().all(|p| p.id != ids[3]), "the adapter is left out");
    assert_eq!(shape.parts.len(), ids.len() - 1);
    to_space_centre(&mut s);
    let r = launch_mission(&mut s, "P", &[]);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let world = s.core.world();
    let v = &world.vessels[&world.active_vessel];
    let (editor, flight) = (nova_aero::build::build(&shape), nova_aero::build::build(&vessel_shape(v)));
    assert_eq!(model_by_index(&editor), model_by_index(&flight), "AERO-15: editor and flight");

    // An adapter at the root hands it to the part it holds, as the launch
    // re-roots the craft there.
    let mut s = mission_session("aero-adapter-root");
    let ids = build_on_nodes(&mut s, "Q", &[(ADAPTER, None), ("vacEngine", Some((0, "top", "bottom"))), ("boosterTank", Some((1, "top", "bottom")))]);
    let shape = doc_shape(&s.doc());
    assert_eq!(shape.parts.iter().map(|p| (p.id, p.parent)).collect::<Vec<_>>(), vec![(ids[1], 0), (ids[2], ids[1])]);
}
