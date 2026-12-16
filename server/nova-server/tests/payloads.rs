//! Payloads in the editor: a procedural part's dimensions are
//! configuration of the craft document, set from the UI, checked against
//! its definition, undoable, saved, counted in every figure and told to
//! KSP (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
//! §1 to §3).

mod common;

use std::collections::BTreeMap;

use common::payload_catalog;
use common::session::{build, editing_with, last_craft, subscribe_craft, Session};
use nova_proto::control as cp;
use nova_proto::topics as tp;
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
