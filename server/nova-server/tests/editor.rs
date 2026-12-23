//! The editor through the protocol (specs/architecture.md §9;
//! specs/topic-protocol.md §5.4): a craft built in the stand-in for KSP's
//! editor is a document on the server, with the server's ids and the
//! server's staging, and launches as the vessel it describes.

mod common;

use std::collections::BTreeSet;

use common::session::{build, editing, last_craft, subscribe_craft, Session, KSP};
use common::{stock_catalog, TestServer};
use nova_proto::control as cp;
use nova_proto::save as pb;
use nova_proto::topics as tp;
use nova_scripted_client::editor::{Editor, Key};
use nova_scripted_client::topics::TopicState;
use nova_scripted_client::{ScriptedClient, TopicProbe};
use nova_server::catalog::Catalog;
use nova_server::core::Input;
use nova_server::crafts;
use nova_server::world::Vessel;
use tp::command::Op;
use tp::server_event::Kind as Ev;
use tp::TopicKind;

use common::session::OK;

/// A server in the editor, an empty document, its KSP stand-in and a UI.
fn in_the_editor() -> (TestServer, ScriptedClient, TopicProbe) {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.request_scene(cp::Scene::Editor).unwrap();
    assert_eq!(c.scene, cp::Scene::Editor);
    c.new_craft().unwrap();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::EditorCraft, 0).unwrap();
    (server, c, ui)
}

struct TwoStage {
    probe: Key,
    upper_tank: Key,
    upper: Key,
    decoupler: Key,
    booster_tank: Key,
    booster: Key,
}

/// The `two-stage` fixture's parts, put together one at a time as a player
/// would, with a report after each.
fn build_two_stage(e: &mut Editor, c: &mut ScriptedClient) -> TwoStage {
    let probe = e.pick("probeCore");
    e.sync(c).unwrap();
    let mut add = |name: &str, parent: Key| {
        let key = e.add(name, parent);
        e.sync(c).unwrap();
        key
    };
    add("rtg", probe);
    let upper_tank = add("cryoTank", probe);
    add("monoTank", upper_tank);
    let upper = add("vacEngine", upper_tank);
    let decoupler = add("decoupler", upper);
    let booster_tank = add("boosterTank", decoupler);
    let booster = add("boosterEngine", booster_tank);
    TwoStage { probe, upper_tank, upper, decoupler, booster_tank, booster }
}

fn craft(ui: &mut TopicProbe) -> tp::EditorCraft {
    ui.sync().unwrap();
    ui.editor_craft.clone().expect("the editor's craft")
}

fn firing_order(craft: &tp::EditorCraft) -> Vec<Vec<u32>> {
    craft.stages.iter().map(|s| s.parts.clone()).collect()
}

/// What the topic promises of every frame (specs/topic-protocol.md §5.4).
fn check_frame(craft: &tp::EditorCraft) {
    let ids: Vec<u32> = craft.parts.iter().map(|p| p.id).collect();
    let set: BTreeSet<u32> = ids.iter().copied().collect();
    assert_eq!(set.len(), ids.len(), "part ids are distinct");
    assert!(!set.contains(&0));
    assert_eq!(craft.root, ids.first().copied().unwrap_or(0));
    let mut seen = BTreeSet::new();
    for (i, p) in craft.parts.iter().enumerate() {
        assert_eq!(p.parent == 0, i == 0, "exactly the first part is the root");
        assert!(p.parent == 0 || seen.contains(&p.parent), "parents come before children");
        seen.insert(p.id);
        assert!(p.symmetry.iter().all(|s| set.contains(s) && *s != p.id));
    }
    let mut staged = BTreeSet::new();
    let mut stage_ids = BTreeSet::new();
    for s in &craft.stages {
        assert!(s.id != 0 && stage_ids.insert(s.id), "stage ids are distinct and never zero");
        for id in &s.parts {
            let part = craft.parts.iter().find(|p| p.id == *id).expect("a staged part is a part of the craft");
            assert!(part.stageable);
            assert_eq!(part.stage, s.id, "a part says the stage that lists it");
            assert!(staged.insert(*id), "a part is in one stage");
        }
    }
    for p in &craft.parts {
        assert!(p.stage == 0 || staged.contains(&p.id));
        assert_eq!(p.stageable, p.engine || p.decoupler);
    }
    assert_eq!(craft.launchable, craft.problem.is_empty());
}

fn ok(ui: &mut TopicProbe, op: Op) -> usize {
    let (result, index) = ui.command(op).unwrap();
    assert_eq!(result.status, OK, "{}", result.message);
    index
}

fn status(ui: &mut TopicProbe, op: Op) -> tp::CommandStatus {
    tp::CommandStatus::try_from(ui.command(op).unwrap().0.status).unwrap()
}

fn set_stage(parts: Vec<u32>, to: tp::set_part_stage::To) -> Op {
    Op::SetPartStage(tp::SetPartStage { parts, to: Some(to), vessel: 0 })
}

#[test]
fn a_craft_built_part_by_part_has_server_ids_and_a_default_firing_order() {
    let (_server, mut c, mut ui) = in_the_editor();
    let empty = craft(&mut ui);
    assert_eq!((empty.root, empty.parts.len(), empty.launchable), (0, 0, false));

    let mut e = Editor::new("Nova Explorer");
    let k = build_two_stage(&mut e, &mut c);
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert_eq!(doc.name, "Nova Explorer");
    assert_eq!(doc.parts.len(), 8);
    // The editor's parts carry the ids the document has.
    assert_eq!(doc.parts.iter().map(|p| p.id).collect::<BTreeSet<_>>(), e.parts.values().map(|p| p.id).collect::<BTreeSet<_>>());
    assert_eq!(doc.root, e.id(k.probe));
    // Burn the booster, drop it, burn the upper stage.
    assert_eq!(firing_order(&doc), vec![vec![e.id(k.booster)], vec![e.id(k.decoupler)], vec![e.id(k.upper)]]);
    assert!(doc.launchable);
    let part = |key| doc.parts.iter().find(|p| p.id == e.id(key)).unwrap();
    assert!(part(k.probe).command && !part(k.probe).stageable);
    assert!(part(k.booster).engine && part(k.decoupler).decoupler);
    assert!(!part(k.upper_tank).tanks.is_empty() && !part(k.booster_tank).tanks.is_empty(), "a tank shows its default loadout");

    // A report that changes nothing mints nothing and keeps every id.
    let ids: Vec<u32> = e.parts.values().map(|p| p.id).collect();
    e.sync(&mut c).unwrap();
    assert_eq!(e.parts.values().map(|p| p.id).collect::<Vec<_>>(), ids);
}

#[test]
fn staging_commands_show_their_effect_before_their_result() {
    let (_server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Staging");
    let k = build_two_stage(&mut e, &mut c);
    let (upper, decoupler, booster) = (e.id(k.upper), e.id(k.decoupler), e.id(k.booster));
    let before = craft(&mut ui);
    let stage_of = |craft: &tp::EditorCraft, part: u32| craft.parts.iter().find(|p| p.id == part).unwrap().stage;

    // The decoupler into the booster's stage: its own stage empties and goes.
    let index = ok(&mut ui, set_stage(vec![decoupler], tp::set_part_stage::To::Stage(stage_of(&before, booster))));
    let message = &ui.messages[index];
    assert!(
        matches!(&message.events[..], [tp::ServerEvent { kind: Some(Ev::Data(d)) }, tp::ServerEvent { kind: Some(Ev::Result(_)) }] if !d.delta),
        "one message: the whole craft, then the result"
    );
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert!(doc.revision > before.revision);
    assert_eq!(firing_order(&doc), vec![vec![booster, decoupler], vec![upper]]);

    // The upper engine into a new first stage; the stage it left goes.
    ok(&mut ui, set_stage(vec![upper], tp::set_part_stage::To::NewStageAt(0)));
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert_eq!(firing_order(&doc), vec![vec![upper], vec![booster, decoupler]]);
    // Stage ids are stable: the booster's stage is the one it was.
    assert_eq!(stage_of(&doc, booster), stage_of(&before, booster));

    // Reorder the stages; add one, move it, remove it.
    ok(&mut ui, Op::MoveStage(tp::MoveStage { stage: stage_of(&doc, upper), to: 1, vessel: 0 }));
    assert_eq!(firing_order(&craft(&mut ui)), vec![vec![booster, decoupler], vec![upper]]);
    ok(&mut ui, Op::AddStage(tp::AddStage { at: 2, vessel: 0 }));
    let doc = craft(&mut ui);
    check_frame(&doc);
    let added = doc.stages[2].id;
    assert!(doc.stages[2].parts.is_empty());
    assert!(!before.stages.iter().any(|s| s.id == added), "a stage id is not reused");
    ok(&mut ui, Op::MoveStage(tp::MoveStage { stage: added, to: 0, vessel: 0 }));
    assert_eq!(craft(&mut ui).stages[0].id, added);
    ok(&mut ui, Op::RemoveStage(tp::RemoveStage { stage: added, vessel: 0 }));

    // Unstaged: the upper engine never fires.
    ok(&mut ui, set_stage(vec![upper], tp::set_part_stage::To::Unstaged(true)));
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert_eq!((firing_order(&doc), stage_of(&doc, upper)), (vec![vec![booster, decoupler]], 0));

    // What cannot be done is refused and changes nothing.
    let only = doc.stages[0].id;
    use tp::CommandStatus as S;
    let probe = e.id(k.probe);
    for (op, expected) in [
        (set_stage(vec![probe], tp::set_part_stage::To::Stage(only)), S::Refused),
        (set_stage(vec![9999], tp::set_part_stage::To::Stage(only)), S::UnknownTarget),
        (set_stage(vec![upper], tp::set_part_stage::To::Stage(9999)), S::UnknownTarget),
        (set_stage(vec![upper], tp::set_part_stage::To::NewStageAt(7)), S::InvalidArgument),
        (set_stage(vec![], tp::set_part_stage::To::Stage(only)), S::InvalidArgument),
        (Op::SetPartStage(tp::SetPartStage { parts: vec![upper], to: None, vessel: 0 }), S::InvalidArgument),
        (Op::MoveStage(tp::MoveStage { stage: only, to: 1, vessel: 0 }), S::InvalidArgument),
        (Op::MoveStage(tp::MoveStage { stage: 9999, to: 0, vessel: 0 }), S::UnknownTarget),
        (Op::RemoveStage(tp::RemoveStage { stage: only, vessel: 0 }), S::Refused),
        (Op::AddStage(tp::AddStage { at: 5, vessel: 0 }), S::InvalidArgument),
        (Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![probe], tanks: vec![], automatic: true }), S::Refused),
    ] {
        let text = format!("{op:?}");
        assert_eq!(status(&mut ui, op), expected, "{text}");
        assert_eq!(craft(&mut ui), doc, "{text} changed the document");
    }
    drop(c);
}

#[test]
fn a_detached_subtree_keeps_its_ids_and_configuration_and_a_deleted_part_loses_them() {
    let (_server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Held");
    let k = build_two_stage(&mut e, &mut c);
    let (upper, decoupler, booster, booster_tank) = (e.id(k.upper), e.id(k.decoupler), e.id(k.booster), e.id(k.booster_tank));
    // The player configures the lower stage: the decoupler fires with the
    // booster, and the booster tank holds less.
    let built = craft(&mut ui);
    let booster_stage = built.parts.iter().find(|p| p.id == booster).unwrap().stage;
    ok(&mut ui, set_stage(vec![decoupler], tp::set_part_stage::To::Stage(booster_stage)));
    let loadout = vec![tp::LoadoutTank { resource: "RP-1".into(), capacity: 12.5, tier: 0, amount: 12.5 }];
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![booster_tank], tanks: loadout.clone(), automatic: false }));
    let configured = craft(&mut ui);
    assert_eq!(configured.parts.iter().find(|p| p.id == booster_tank).unwrap().tanks, loadout);
    let ids_before: Vec<(Key, u32)> = e.parts.iter().map(|(k, p)| (*k, p.id)).collect();

    // Pull the lower stage off and hold it.
    e.detach(k.decoupler).unwrap();
    e.sync(&mut c).unwrap();
    let held = craft(&mut ui);
    check_frame(&held);
    assert_eq!(held.parts.len(), 5);
    assert_eq!(held.loose_parts, 3);
    assert!(held.parts.iter().all(|p| ![decoupler, booster, booster_tank].contains(&p.id)));
    // Its stage is still there, empty of craft parts, holding its place.
    assert_eq!(held.stages.iter().map(|s| s.id).collect::<Vec<_>>(), configured.stages.iter().map(|s| s.id).collect::<Vec<_>>());
    assert_eq!(firing_order(&held), vec![vec![], vec![upper]]);
    // A UI can tell that stage from an empty one: it holds two detached
    // parts, and is not to be removed.
    assert_eq!(held.stages.iter().map(|s| s.loose_parts).collect::<Vec<_>>(), vec![2, 0]);
    let (refused, _) = ui.command(Op::RemoveStage(tp::RemoveStage { stage: held.stages[0].id, vessel: 0 })).unwrap();
    assert_eq!(refused.status, tp::CommandStatus::Refused as i32);
    assert_eq!(refused.message, "the stage still holds 2 detached parts; move them to another stage first");
    assert!(held.launchable, "what is held is not part of the craft");

    // Copy it while it is held: the copy is new parts with new ids.
    let copies = e.copy(k.decoupler);
    e.sync(&mut c).unwrap();
    let copy_ids = e.ids(&copies);
    assert!(copy_ids.iter().all(|id| *id != 0 && !ids_before.iter().any(|(_, old)| old == id)));
    assert_eq!(craft(&mut ui).loose_parts, 6);
    e.delete(copies[0]);
    e.sync(&mut c).unwrap();

    // Put the original back, on the other tank: ids, staging and loadout
    // are what they were.
    e.attach(k.decoupler, k.upper_tank).unwrap();
    e.sync(&mut c).unwrap();
    assert_eq!(e.parts.iter().map(|(k, p)| (*k, p.id)).collect::<Vec<_>>(), ids_before);
    let back = craft(&mut ui);
    check_frame(&back);
    assert_eq!(firing_order(&back), firing_order(&configured));
    assert_eq!(back.stages.iter().map(|s| s.id).collect::<Vec<_>>(), configured.stages.iter().map(|s| s.id).collect::<Vec<_>>());
    assert_eq!(back.parts.iter().find(|p| p.id == booster_tank).unwrap().tanks, loadout);
    assert_eq!(back.parts.iter().find(|p| p.id == decoupler).unwrap().parent, e.id(k.upper_tank));
    assert_eq!(back.loose_parts, 0);

    // Change the root: nothing but the tree changes.
    e.set_root(k.upper_tank).unwrap();
    e.sync(&mut c).unwrap();
    let rerooted = craft(&mut ui);
    check_frame(&rerooted);
    assert_eq!(rerooted.root, e.id(k.upper_tank));
    assert_eq!(firing_order(&rerooted), firing_order(&configured));
    assert_eq!(e.parts.iter().map(|(k, p)| (*k, p.id)).collect::<Vec<_>>(), ids_before);

    // Delete the booster tank (and the engine on it). Their ids are gone
    // for good: the same parts put back are new parts, default loadout.
    e.delete(k.booster_tank);
    e.sync(&mut c).unwrap();
    let deleted = craft(&mut ui);
    check_frame(&deleted);
    assert!(deleted.parts.iter().all(|p| p.id != booster_tank && p.id != booster));
    assert_eq!(firing_order(&deleted), vec![vec![decoupler], vec![upper]]);
    let tank = e.add("boosterTank", k.decoupler);
    e.sync(&mut c).unwrap();
    assert!(e.id(tank) != booster_tank && !ids_before.iter().any(|(_, id)| *id == e.id(tank)));
    let again = craft(&mut ui);
    assert!(again.parts.iter().find(|p| p.id == e.id(tank)).unwrap().tanks != loadout);
}

#[test]
fn a_symmetric_pair_is_one_group_in_the_document() {
    let (_server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Boosters");
    let probe = e.pick("probeCore");
    let core = e.add("boosterTank", probe);
    let engine = e.add("boosterEngine", core);
    // One placement makes both sides: one report, ids for all six.
    let mut side = || {
        let d = e.add("decoupler", core);
        let t = e.add("boosterTank", d);
        let n = e.add("boosterEngine", t);
        [d, t, n]
    };
    let (left, right) = (side(), side());
    for i in 0..3 {
        e.symmetric(&[left[i], right[i]]);
    }
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert_eq!(doc.parts.len(), 9);
    let ids: BTreeSet<u32> = e.parts.values().map(|p| p.id).collect();
    assert!(ids.len() == 9 && !ids.contains(&0));
    assert_eq!(
        firing_order(&doc),
        vec![vec![e.id(left[2]), e.id(right[2])], vec![e.id(left[0]), e.id(right[0])], vec![e.id(engine)]]
    );
    let part = |key| doc.parts.iter().find(|p| p.id == e.id(key)).unwrap();
    assert_eq!(part(left[0]).symmetry, vec![e.id(right[0])]);
    assert_eq!(part(right[2]).symmetry, vec![e.id(left[2])]);
    // A group moves when a command names all of it.
    ok(&mut ui, set_stage(vec![e.id(left[0]), e.id(right[0])], tp::set_part_stage::To::NewStageAt(3)));
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert_eq!(doc.stages.len(), 3);
    assert_eq!(doc.stages[2].parts, vec![e.id(left[0]), e.id(right[0])]);
    // Removing one side leaves the other without a counterpart.
    e.delete(right[0]);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    check_frame(&doc);
    assert!(doc.parts.iter().find(|p| p.id == e.id(left[0])).unwrap().symmetry.is_empty());
}

#[test]
fn the_document_launches_and_reverting_to_the_editor_gives_it_back() {
    let (_server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::Session, 0).unwrap();
    let mut e = Editor::new("Revertible");
    let k = build_two_stage(&mut e, &mut c);
    // A held part is not launched.
    let spare = e.pick("rtg");
    e.sync(&mut c).unwrap();
    let before = craft(&mut ui);
    assert_eq!(before.loose_parts, 1);

    let v = c.launch_document().unwrap();
    assert_eq!(c.scene, cp::Scene::Flight);
    c.run_for(0.2).unwrap();
    let vessel = c.vessels[&v].clone();
    assert_eq!(vessel.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), before.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
    // The vessel's parts are new parts: the document keeps its own.
    let document_ids: BTreeSet<u32> = e.parts.values().map(|p| p.id).collect();
    assert!(vessel.parts.iter().all(|p| !document_ids.contains(&p.id)));
    // It flies as staged: booster, decoupler, upper engine.
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(0.5).unwrap();
    let booster_at = before.parts.iter().position(|p| p.id == e.id(k.booster)).unwrap();
    assert!(c.outputs[&vessel.parts[booster_at].id].thrust > 0.0, "the first stage is the booster engine");
    c.stage().unwrap();
    c.run_for(0.5).unwrap();
    assert_eq!(c.vessels.len(), 2, "the second stage is the decoupler");
    // The document is still the open one, unchanged by the flight.
    assert_eq!(craft(&mut ui), before);

    // Launch again from the same document: another vessel, other ids.
    // (As the UI would after a revert; here straight back to the editor.)
    let result = c.command(cp::command::Op::RevertToEditor(cp::RevertToEditor {})).unwrap();
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    assert_eq!(c.scene, cp::Scene::Editor);
    assert!(c.vessels.is_empty());
    let after = craft(&mut ui);
    assert_eq!(after, before, "the document is as it was launched");
    assert_eq!(ui.states[&(TopicKind::EditorCraft, 0)], TopicState::Live);
    // The editor still holds the parts, with the ids the document has: a
    // report changes nothing, and a new part gets an id no vessel had.
    e.sync(&mut c).unwrap();
    assert_eq!(craft(&mut ui).parts, before.parts);
    e.attach(spare, k.probe).unwrap();
    let extra = e.add("rtg", k.probe);
    e.sync(&mut c).unwrap();
    assert!(!document_ids.contains(&e.id(extra)));
    let v2 = c.launch_document().unwrap();
    c.run_for(0.1).unwrap();
    assert_eq!(c.vessels[&v2].parts.len(), 10);
}

#[test]
fn what_the_editor_cannot_do_is_refused_and_nothing_a_client_sends_breaks_the_document() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::EditorCraft, 0).unwrap();
    c.new_game().unwrap();
    use cp::command::Op as C;
    let unavailable = cp::Status::Unavailable as i32;
    // No document, and not in the editor.
    assert!(matches!(ui.states[&(TopicKind::EditorCraft, 0)], TopicState::Absent { .. }));
    assert_eq!(c.command(C::NewCraft(cp::NewCraft {})).unwrap().status, unavailable);
    assert_eq!(c.command(C::StructureChanged(cp::StructureChanged::default())).unwrap().status, unavailable);
    assert_eq!(c.command(C::Launch(cp::Launch { site: "LaunchPad".into(), ..Default::default() })).unwrap().status, unavailable);
    assert_eq!(status(&mut ui, Op::AddStage(tp::AddStage { at: 0, vessel: 0 })), tp::CommandStatus::Unavailable);
    for op in [C::Undo(cp::Undo {}), C::Redo(cp::Redo {}), C::SaveCraft(cp::SaveCraft { name: "x".into() }), C::OpenCraft(cp::OpenCraft { name: "x".into() })] {
        assert_eq!(c.command(op).unwrap().status, unavailable);
    }
    assert_eq!(status(&mut ui, Op::UndoCraft(tp::UndoCraft {})), tp::CommandStatus::Unavailable);
    assert_eq!(status(&mut ui, Op::NewCraft(tp::NewCraft {})), tp::CommandStatus::Unavailable);

    c.request_scene(cp::Scene::Editor).unwrap();
    // The first report opens a document if none is open.
    let mut e = Editor::new("Robust");
    let probe = e.pick("probeCore");
    e.sync(&mut c).unwrap();
    assert_eq!(craft(&mut ui).parts.len(), 1);
    // An empty craft cannot be launched; nor one with a part Nova has no
    // definition for, which the document holds all the same.
    c.new_craft().unwrap();
    assert_eq!(c.command(C::Launch(cp::Launch { site: "LaunchPad".into(), ..Default::default() })).unwrap().status, cp::Status::Refused as i32);
    let mut e = Editor::new("Robust");
    let probe2 = e.pick("probeCore");
    let _ = probe;
    let alien = e.add("noSuchPart", probe2);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    assert!(!doc.launchable && doc.problem.contains("noSuchPart"), "{}", doc.problem);
    let refused = c.command(C::Launch(cp::Launch { site: "LaunchPad".into(), ..Default::default() })).unwrap();
    assert_eq!(refused.status, cp::Status::Refused as i32);
    assert!(refused.message.contains("noSuchPart"));
    e.delete(alien);
    e.sync(&mut c).unwrap();
    assert!(craft(&mut ui).launchable);

    // Reports that are not a forest change nothing.
    let good = craft(&mut ui);
    let sound = e.report();
    let part = |parent: i32| cp::EditorPart { part_name: "rtg".into(), parent, ..Default::default() };
    let mut bad: Vec<cp::StructureChanged> = Vec::new();
    for extra in [part(5), part(-7), part(1), cp::EditorPart { symmetry: vec![40], ..part(0) }, cp::EditorPart { part_name: String::new(), ..part(0) }] {
        let mut r = sound.clone();
        r.parts.push(extra);
        bad.push(r);
    }
    let mut two_crafts = sound.clone();
    two_crafts.parts.push(part(-1));
    bad.push(two_crafts);
    bad.push(cp::StructureChanged { root_height: f64::NAN, ..sound.clone() });
    let mut nan = sound.clone();
    nan.parts[0].position = Some(pb::Vec3 { x: f32::INFINITY, y: 0.0, z: 0.0 });
    bad.push(nan);
    for r in bad {
        let text = format!("{r:?}");
        assert_eq!(c.command(C::StructureChanged(r)).unwrap().status, cp::Status::InvalidArgument as i32, "{text}");
        assert_eq!(craft(&mut ui), good, "{text}");
    }
    // An id the document never gave is not honoured, and ids claimed twice
    // go to one part only.
    let mut forged = sound.clone();
    forged.parts.push(cp::EditorPart { id: 4_000_000, ..part(0) });
    forged.parts.push(cp::EditorPart { id: forged.parts[0].id, ..part(0) });
    let answer = c.structure_changed(forged).unwrap();
    assert_eq!(answer.part_ids[0], sound.parts[0].id);
    assert!(answer.part_ids[1] != 4_000_000 && answer.part_ids[2] != answer.part_ids[0] && answer.part_ids[1] != answer.part_ids[2]);
    check_frame(&craft(&mut ui));
    // The server is still there.
    c.new_craft().unwrap();
    assert_eq!(craft(&mut ui).parts.len(), 0);
}

/// Every message a player may be shown says what, never which id.
fn no_ids(message: &str) {
    assert!(!message.is_empty());
    assert!(!message.chars().any(|c| c.is_ascii_digit()) || message.contains(" L"), "{message:?} names an id");
}

#[test]
fn refusals_and_problems_are_worded_for_the_player() {
    let (_server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Words");
    let k = build_two_stage(&mut e, &mut c);
    let doc = craft(&mut ui);
    let title = |key| doc.parts.iter().find(|p| p.id == e.id(key)).unwrap().title.clone();
    assert!(title(k.probe) != "probeCore" && !title(k.probe).is_empty(), "the fixture gives its parts titles");
    let stage = doc.stages[0].id;
    let (r, _) = ui.command(set_stage(vec![e.id(k.probe)], tp::set_part_stage::To::Stage(stage))).unwrap();
    assert_eq!(r.message, format!("{} does nothing when staged", title(k.probe)));
    let (r, _) = ui.command(Op::RemoveStage(tp::RemoveStage { stage, vessel: 0 })).unwrap();
    assert_eq!(r.message, "the stage still holds 1 part; move it to another stage first");
    for op in [
        set_stage(vec![4242], tp::set_part_stage::To::Stage(stage)),
        set_stage(vec![e.id(k.upper)], tp::set_part_stage::To::Stage(4242)),
        Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(k.probe)], tanks: vec![], automatic: true }),
        Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(k.booster_tank)], tanks: vec![tp::LoadoutTank { resource: "RP-1".into(), capacity: 1.0e9, tier: 0, amount: 1.0e9 }], automatic: false }),
    ] {
        let (r, _) = ui.command(op).unwrap();
        assert!(r.status != OK);
        no_ids(&r.message);
    }
    drop(c);

    // A part Nova has no definition for is named as KSP's config titles it.
    let mut s = Session::new("titles", stock_catalog());
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 1, topic: Some(tp::TopicRef { kind: TopicKind::EditorCraft as i32, id: 0 }) }));
    let mut e = Editor::new("Titles");
    let probe = e.pick("probeCoreOcto.v2");
    e.add("strutCube", probe);
    let report = e.report();
    s.command(cp::command::Op::StructureChanged(report));
    let doc = s
        .outs
        .last()
        .unwrap()
        .topics
        .iter()
        .flat_map(|(_, m)| &m.events)
        .find_map(|e| match &e.kind {
            Some(Ev::Data(tp::TopicData { payload: Some(tp::topic_data::Payload::EditorCraft(c)), .. })) => Some(c.clone()),
            _ => None,
        })
        .expect("the craft after the report");
    assert!(!doc.launchable);
    // (The fixture install has no dictionary entry for the strut's title, so
    // its title is the key KSP's config gives; a real install's is the text.)
    let title = stock_catalog().title_of("strutCube");
    assert!(title != "strutCube" && !title.is_empty());
    assert_eq!(doc.problem, format!("the craft uses {title}, which has no Nova definition"));
    assert_eq!(doc.parts[1].title, title);
}

#[test]
fn a_loadout_fits_by_the_definition_loaders_rule_and_a_group_changes_together() {
    let (_server, mut c, mut ui) = in_the_editor();
    let catalog = {
        let mut probe = _server.probe();
        probe.subscribe(TopicKind::Catalog, 0).unwrap();
        probe.catalog.clone().expect("the catalogue")
    };
    // The table a UI checks a choice against.
    assert!(catalog.resources.iter().any(|r| r.name == "Liquid Hydrogen" && r.cryogenic && r.density > 0.0));
    assert!(catalog.resources.iter().any(|r| r.name == "RP-1" && !r.cryogenic));
    assert_eq!(catalog.insulation.iter().map(|i| (i.tier, i.volume_penalty, i.cooling_max_stage)).collect::<Vec<_>>(), vec![(0, 0.0, 0), (1, 0.05, 0), (2, 0.05, 1), (3, 0.10, 2)]);

    let mut e = Editor::new("Loadout");
    let probe = e.pick("probeCore");
    let left = e.add("boosterTank", probe);
    let right = e.add("boosterTank", probe);
    e.symmetric(&[left, right]);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    let part = |doc: &tp::EditorCraft, key| doc.parts.iter().find(|p| p.id == e.id(key)).cloned().unwrap();
    let tank = part(&doc, left);
    assert!(tank.tank_volume > 0.0 && tank.dry_mass > 0.0);
    assert_eq!(part(&doc, probe).tank_volume, 0.0);
    // No engine draws from them: nothing is in them yet.
    assert!(tank.tanks_uninitialised && tank.tanks.is_empty());
    let penalty = |tier: i32| catalog.insulation[tier as usize].volume_penalty;

    // The whole volume under plain insulation fits; under ZBO it does not,
    // as a definition written that way would not load.
    let lox = |capacity: f64, tier: i32| vec![tp::LoadoutTank { resource: "Liquid Oxygen".into(), capacity, tier, amount: capacity }];
    let both = vec![e.id(left), e.id(right)];
    let full = tank.tank_volume;
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: both.clone(), tanks: lox(full, 3), automatic: false })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
    assert_eq!(craft(&mut ui), doc);
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: both.clone(), tanks: lox(full / 1.10, 3), automatic: false }));
    let zbo = craft(&mut ui);
    assert_eq!(part(&zbo, left).tanks, lox(full / 1.10, 3));
    assert_eq!(part(&zbo, right).tanks, part(&zbo, left).tanks, "both sides of the group in one command");
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: both.clone(), tanks: lox(full, 0), automatic: false }));

    // All or nothing: one part that cannot take it, and neither changes.
    let before = craft(&mut ui);
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(left), e.id(probe)], tanks: lox(1.0, 0), automatic: false })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Refused as i32);
    assert_eq!(craft(&mut ui), before);
    // What is loaded fits by the rule the topic states.
    let footprint: f64 = part(&before, left).tanks.iter().map(|t| t.capacity * (1.0 + penalty(t.tier))).sum();
    assert!(footprint <= tank.tank_volume + 1e-6);
    // No tanks: back to automatic loading, for both. With no engine that
    // is uninitialised again.
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: both, tanks: vec![], automatic: true }));
    let after = craft(&mut ui);
    assert!(part(&after, right).tanks_uninitialised && part(&after, right).tanks.is_empty());
    assert_eq!(part(&after, left), part(&doc, left));
}

/// What the topic promises of loadouts and engines, of every frame.
fn check_loadouts(craft: &tp::EditorCraft, catalog: &tp::Catalog) {
    let penalty = |tier: i32| catalog.insulation[tier as usize].volume_penalty;
    for p in &craft.parts {
        let footprint: f64 = p.tanks.iter().map(|t| t.capacity * (1.0 + penalty(t.tier))).sum();
        assert!(footprint <= p.tank_volume + 1e-6, "{} holds {footprint} L in {} L", p.title, p.tank_volume);
        assert!(!p.tanks_uninitialised || (p.tanks.is_empty() && p.tank_volume > 0.0), "an uninitialised tank is a tank with nothing in it");
        for t in &p.tanks {
            let r = catalog.resources.iter().find(|r| r.name == t.resource).expect("a tank names a resource of the catalogue");
            assert!(r.fluid, "{} is in a tank", r.name);
            assert!(p.tank_holds.is_empty() || p.tank_holds.contains(&t.resource));
        }
        assert_eq!(p.engine, !p.propellants.is_empty(), "exactly an engine says what it burns");
        if p.engine {
            assert!((p.propellants.iter().map(|x| x.fraction).sum::<f64>() - 1.0).abs() < 1e-12);
        }
        assert!(!p.solid_motor || p.engine);
        // Exactly an engine has a thrust and a specific impulse: its definition's.
        assert_eq!(p.engine, p.max_thrust > 0.0 && p.isp > 0.0);
        if let Some(def) = nova_server::catalog::part_def(&p.name).and_then(|d| d.engine.clone()) {
            assert_eq!((p.max_thrust, p.isp), (def.max_thrust, def.isp));
        }
        assert!(p.leaves_with >= -1 && p.tank_feeds.iter().all(|s| *s >= -1 && *s != p.leaves_with));
        // The engines a tank names are engines of the craft that are not
        // solid motors; only a tank names any; fixed contents are never
        // uninitialised.
        for id in &p.tank_engines {
            let engine = craft.parts.iter().find(|e| e.id == *id).expect("an engine of the craft");
            assert!(engine.engine && !engine.solid_motor && p.tank_volume > 0.0);
        }
        assert!(p.tank_loaded_for == 0 || craft.parts.iter().any(|e| e.id == p.tank_loaded_for && e.engine));
        assert!(!p.tank_fixed || (p.tank_volume > 0.0 && !p.tanks_uninitialised));
        assert!(!p.tanks_uninitialised || p.tank_engines.is_empty(), "a tank an engine draws from has been loaded");
    }
}

#[test]
fn a_tank_is_empty_until_an_engine_is_connected_and_then_holds_what_that_engine_burns() {
    let (_server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::Catalog, 0).unwrap();
    let catalog = ui.catalog.clone().expect("the catalogue");
    // What a UI needs of the catalogue to offer a resource and label a tier.
    assert_eq!(catalog.resources.iter().filter(|r| !r.fluid).map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["Electric Charge", "Solid Propellant"]);
    assert_eq!(
        catalog.insulation.iter().map(|i| (i.name.as_str(), i.abbreviation.as_str(), i.boiloff_fraction.clone())).collect::<Vec<_>>(),
        vec![
            ("Multi-layer insulation", "MLI", vec![1.0]),
            ("Heavy multi-layer insulation", "Heavy MLI", vec![0.10]),
            ("Broad-area cooling", "BAC", vec![0.10, 0.01]),
            ("Zero boil-off", "ZBO", vec![0.10, 0.01, 0.0]),
        ]
    );
    // What a tier does for a tank of a resource, per litre: boil-off a
    // day and the cooler's power and heat at each stage, by the old
    // design's formulas. The fixture's hydrogen: 5e-6 of capacity a
    // second, 0.07 kg/L, 1000 J/kg, boiling at 20.3 K against 280 K.
    let hydrogen = catalog.resources.iter().find(|r| r.name == "Liquid Hydrogen").unwrap();
    let leak = 5.0e-6 * 0.07 * 1000.0;
    let cop = |carnot: f64| carnot * 20.3 / (280.0 - 20.3);
    let bac = leak * 0.09 / cop(0.20);
    let zbo = leak * 0.10 / cop(0.10);
    let stages = |tier: usize| hydrogen.insulation[tier].stages.iter().map(|s| (s.boiloff_per_day, s.power_per_litre, s.heat_per_litre)).collect::<Vec<_>>();
    let close = |a: &[(f64, f64, f64)], b: &[(f64, f64, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x.0 - y.0).abs() < 1e-12 && (x.1 - y.1).abs() < 1e-15 && (x.2 - y.2).abs() < 1e-15);
    let day = 5.0e-6 * 86_400.0;
    assert!(close(&stages(0), &[(day, 0.0, 0.0)]), "{:?}", stages(0));
    assert!(close(&stages(1), &[(day * 0.10, 0.0, 0.0)]), "{:?}", stages(1));
    let broad = (day * 0.01, bac, bac * (1.0 + cop(0.20)));
    assert!(close(&stages(2), &[(day * 0.10, 0.0, 0.0), broad]), "{:?}", stages(2));
    // Zero boil-off: its first stage is the broad-area cooler; at its
    // second everything that leaks in is removed, at half the efficiency.
    assert!(close(&stages(3), &[(day * 0.10, 0.0, 0.0), broad, (0.0, zbo, zbo * (1.0 + cop(0.10)))]), "{:?}", stages(3));
    // A resource that does not boil off has nothing to preview.
    assert!(catalog.resources.iter().filter(|r| !r.cryogenic).all(|r| r.insulation.is_empty()));
    assert!(catalog.insulation.iter().all(|i| i.boiloff_fraction.len() as u32 == i.cooling_max_stage + 1));

    let mut e = Editor::new("Unloaded");
    let probe = e.pick("probeCore");
    let tank = e.add("cryoTank", probe);
    let service = e.add("serviceTank", tank);
    let mono = e.add("monoTank", probe);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    check_frame(&doc);
    check_loadouts(&doc, &catalog);
    let part = |doc: &tp::EditorCraft, id: u32| doc.parts.iter().find(|p| p.id == id).cloned().unwrap();
    assert!(part(&doc, e.id(tank)).tanks_uninitialised && part(&doc, e.id(service)).tanks_uninitialised);
    // A tank built for one thing holds it from the start.
    let m = part(&doc, e.id(mono));
    assert!(!m.tanks_uninitialised);
    assert_eq!(m.tanks.iter().map(|t| t.resource.as_str()).collect::<Vec<_>>(), vec!["Hydrazine"]);
    // It may be launched as it is: an empty tank does not stop a launch.
    assert!(doc.launchable);
    let (r, _) = ui.command(Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![e.id(tank)], engine: 0 })).unwrap();
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "no engine draws from CT-2 Cryogenic Tank"));

    // The engine goes on: both tanks are in its stage, and each is filled
    // with what it burns, in the proportions it burns them.
    let engine = e.add("vacEngine", service);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    check_frame(&doc);
    check_loadouts(&doc, &catalog);
    let burns = part(&doc, e.id(engine)).propellants;
    assert_eq!(burns.iter().map(|p| p.resource.as_str()).collect::<Vec<_>>(), vec!["Liquid Hydrogen", "Liquid Oxygen"]);
    for key in [tank, service] {
        let t = part(&doc, e.id(key));
        assert!(!t.tanks_uninitialised);
        assert_eq!(t.tanks.len(), burns.len());
        for (tank, p) in t.tanks.iter().zip(&burns) {
            assert_eq!(tank.resource, p.resource);
            assert!((tank.capacity - t.tank_volume * p.fraction).abs() < 1e-9 * t.tank_volume, "{} L of {} in {} L", tank.capacity, tank.resource, t.tank_volume);
        }
    }
    // Each tank says which engines draw from it and which it was loaded
    // for; the monopropellant tank says its contents are fixed.
    for key in [tank, service] {
        let t = part(&doc, e.id(key));
        assert_eq!((t.tank_engines.clone(), t.tank_loaded_for, t.tank_fixed), (vec![e.id(engine)], e.id(engine), false));
    }
    let m = part(&doc, e.id(mono));
    assert!(m.tank_fixed && m.tank_loaded_for == 0);
    assert_eq!(m.tank_engines, vec![e.id(engine)], "it is in the engine's stage all the same");
    // A cast grain is not a fluid: no ordinary tank is loaded with it.
    let grain = vec![tp::LoadoutTank { resource: "Solid Propellant".into(), capacity: 10.0, tier: 0, amount: 10.0 }];
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank)], tanks: grain, automatic: false })).unwrap();
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "CT-2 Cryogenic Tank cannot hold Solid Propellant"));

    // The player's choice stands when the engine is changed for another...
    let own = vec![tp::LoadoutTank { resource: "Liquid Oxygen".into(), capacity: 12.0, tier: 1, amount: 12.0 }];
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(service)], tanks: own.clone(), automatic: false }));
    let loaded = part(&craft(&mut ui), e.id(tank)).tanks;
    e.delete(engine);
    let kerosene = e.add("boosterEngine", service);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    assert_eq!((part(&doc, e.id(tank)).tanks, part(&doc, e.id(service)).tanks), (loaded, own));
    // Loaded by hand, the service tank was loaded for no engine; the other
    // was loaded for an engine that is gone. Both now name the new one as
    // drawing from them.
    assert_eq!((part(&doc, e.id(service)).tank_loaded_for, part(&doc, e.id(tank)).tank_loaded_for), (0, 0));
    assert_eq!(part(&doc, e.id(tank)).tank_engines, vec![e.id(kerosene)]);
    // ...until the player asks for the engine's loadout, by name or not.
    ok(&mut ui, Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![e.id(tank), e.id(service)], engine: e.id(kerosene) }));
    let doc = craft(&mut ui);
    check_loadouts(&doc, &catalog);
    assert_eq!(part(&doc, e.id(tank)).tanks.iter().map(|t| t.resource.as_str()).collect::<Vec<_>>(), vec!["RP-1", "Liquid Oxygen"]);
    // The service tank's oxygen keeps the heavy insulation the player gave
    // it, and the split still fills the tank with that counted.
    let kept = part(&doc, e.id(service));
    assert_eq!(kept.tanks.iter().map(|t| (t.resource.as_str(), t.tier)).collect::<Vec<_>>(), vec![("RP-1", 0), ("Liquid Oxygen", 1)]);
    assert!((kept.tanks[0].capacity + kept.tanks[1].capacity * 1.05 - kept.tank_volume).abs() < 1e-9);
    assert!((kept.tanks[0].capacity / kept.tanks[1].capacity - 45.0 / 55.0).abs() < 1e-12);
    assert_eq!(kept.tank_loaded_for, e.id(kerosene));
    // Automatic is the same loading from nothing: plain insulation.
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank), e.id(service)], tanks: vec![], automatic: true }));
    let auto = craft(&mut ui);
    assert_eq!(part(&auto, e.id(tank)), part(&doc, e.id(tank)));
    assert!(part(&auto, e.id(service)).tanks.iter().all(|t| t.tier == 0));
    check_loadouts(&auto, &catalog);
    let by_name = auto.clone();

    // Charge does not go in a tank.
    let charge = vec![tp::LoadoutTank { resource: "Electric Charge".into(), capacity: 1.0, tier: 0, amount: 1.0 }];
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank)], tanks: charge, automatic: false })).unwrap();
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "Electric Charge is not something a tank holds"));
    let (r, _) = ui.command(Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![e.id(tank)], engine: e.id(probe) })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Refused as i32);
    no_ids(&r.message);
    let (r, _) = ui.command(Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![e.id(tank)], engine: 9999 })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::UnknownTarget as i32);
    assert_eq!(craft(&mut ui).parts, by_name.parts, "a refused command changes nothing");

    // With no loadout ever edited by hand, the craft burns.
    ok(&mut ui, Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![e.id(service)], engine: 0 }));
    let v = c.launch_document().unwrap();
    c.run_for(0.1).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(0.5).unwrap();
    let vessel = c.vessels[&v].clone();
    assert!(vessel.parts.iter().any(|p| p.name == "boosterEngine" && c.outputs[&p.id].thrust > 0.0), "the engine burns what the editor loaded for it");
}

// ---- The same vessel as the fixture ------------------------------------------

/// A vessel with its part ids counted from its first part's, so that two
/// vessels built from the same craft at different points of the id counter
/// compare equal exactly when everything else about them is.
fn renumbered(v: &Vessel) -> Vessel {
    let base = v.parts[0].id - 1;
    let mut v = v.clone();
    v.id = 0;
    for p in &mut v.parts {
        p.id -= base;
        if p.parent != 0 {
            p.parent -= base;
        }
    }
    for stage in &mut v.stages {
        for id in &mut stage.parts {
            *id -= base;
        }
    }
    // What attitude control works out step by step names parts by id; the
    // answers' effect is in the simulation, which is compared.
    v.attitude = v.attitude.saved();
    v
}

/// The slice craft, stacked in the editor from the same attach nodes the
/// fixture is stacked from, and given the fixture's upper-stage loadout.
fn build_slice(s: &mut Session) -> Vec<u32> {
    let catalog = s.core.catalog().clone();
    let fixture = catalog.craft(crafts::SLICE).expect("the slice fixture").clone();
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
    let mut e = Editor::new("Nova Slice");
    let mut keys: Vec<Key> = Vec::new();
    let mut ids = Vec::new();
    for (i, part) in fixture.parts.iter().enumerate() {
        let key = match part.parent {
            None => e.pick(&part.part),
            Some(parent) => e.add(&part.part, keys[parent]),
        };
        let p = part.placement.org_pos.clone().unwrap();
        e.place(key, [p.x, p.y, p.z], part.placement.attachment.clone());
        keys.push(key);
        // A report after every part, as the mod sends them.
        let answer = s.command(cp::command::Op::StructureChanged(e.report())).editor.expect("ids");
        e.take_ids(&answer.part_ids).unwrap();
        ids = answer.part_ids;
        assert_eq!(ids.len(), i + 1);
    }
    let tanks = crafts::slice_upper_tanks()
        .iter()
        .map(|t| tp::LoadoutTank { resource: t.resource.clone(), capacity: t.capacity, tier: t.tier, amount: t.capacity })
        .collect();
    s.ui(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![ids[2]], tanks, automatic: false }));
    ids
}

#[test]
fn launching_a_document_gives_the_same_vessel_as_the_equivalent_fixture() {
    let launch = |craft: &str| cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: "LaunchPad".into(), crew: vec![] });
    let mut fixture = Session::new("fixture", stock_catalog());
    let fv = fixture.command(launch(crafts::SLICE)).vessel;

    let mut built = Session::new("built", stock_catalog());
    let ids = build_slice(&mut built);
    assert_eq!(ids, (1..=7).collect::<Vec<u32>>());
    let bv = built.command(launch("")).vessel;

    let a = &fixture.core.world().vessels[&fv];
    let b = &built.core.world().vessels[&bv];
    assert_eq!(b.parts[0].id, 8, "the vessel's parts are new parts, after the document's");
    // Everything: parts, tree, poses, attachments, tanks and their levels,
    // batteries, stages, where it stands.
    assert_eq!(renumbered(b), renumbered(a));
    // And the simulation makes the same of it.
    for s in [&mut fixture, &mut built] {
        frame_at(s, 0.02, 1.0);
        s.command(cp::command::Op::Stage(cp::Stage {}));
        frame_at(s, 5.0, 1.0);
    }
    let a = &fixture.core.world().vessels[&fv];
    let b = &built.core.world().vessels[&bv];
    assert!(a.parts.iter().any(|p| p.thrust() > 0.0), "the booster burns");
    assert_eq!(renumbered(b), renumbered(a));
}

#[test]
fn the_same_editor_session_gives_the_same_bytes() {
    let run = |name: &str| {
        let mut s = Session::new(name, stock_catalog());
        s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
            sub: 1,
            topic: Some(tp::TopicRef { kind: TopicKind::EditorCraft as i32, id: 0 }),
        }));
        build_slice(&mut s);
        s.ui(Op::AddStage(tp::AddStage { at: 1, vessel: 0 }));
        s.command(cp::command::Op::Launch(cp::Launch { site: "LaunchPad".into(), ..Default::default() }));
        (s.transcript(), nova_server::save::encode(s.core.world()))
    };
    let (a, b) = (run("same-a"), run("same-b"));
    assert!(a.0.contains("EditorCraft"));
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
}

// ---- What the editor loads is what the flight burns ---------------------------

/// The clock to `ut` with KSP's throttle on the real-time channel: a new
/// throttle is taken by the last tick before `ut`.
fn frame_at(s: &mut Session, ut: f64, throttle: f64) {
    s.tick_to(ut - 0.02);
    let sample = common::controls(&s.core, [0.0; 6], throttle);
    s.feed(sample);
    s.tick_to(ut);
}

#[test]
fn an_engine_left_burning_empties_exactly_the_tanks_the_editor_loaded_for_it_and_leaves_nothing_over() {
    // The editor's "draws from" and the flight's must be one rule: every
    // tank the editor loaded for the booster engine is drained by it, to
    // nothing, both propellants together; no other tank is touched.
    let mut s = Session::new("reach", Catalog::builtin().clone());
    let ids = build(
        &mut s,
        "Reach",
        &[
            ("probeCore", None),
            ("cryoTank", Some(0)),      // 1: upper stage
            ("serviceTank", Some(1)),   // 2: upper stage
            ("vacEngine", Some(2)),     // 3
            ("decoupler", Some(3)),     // 4
            ("boosterTank", Some(4)),   // 5: booster stage
            ("serviceTank", Some(5)),   // 6: booster stage
            ("boosterEngine", Some(6)), // 7
        ],
    );
    let doc = s.core.world().editor.clone().expect("the document");
    let drawing = doc.engines_drawing_from();
    assert_eq!((&drawing[&ids[1]], &drawing[&ids[2]]), (&vec![ids[3]], &vec![ids[3]]));
    assert_eq!((&drawing[&ids[5]], &drawing[&ids[6]]), (&vec![ids[7]], &vec![ids[7]]));
    assert!(doc.parts.iter().all(|p| !p.uninitialised()));

    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    frame_at(&mut s, 0.02, 1.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    frame_at(&mut s, 1.0, 1.0);
    let vessel = &s.core.world().vessels[&v];
    assert!(vessel.parts[7].thrust() > 0.0, "the booster burns");
    // Long after it has burnt out.
    frame_at(&mut s, 2_000.0, 1.0);
    let vessel = &s.core.world().vessels[&v];
    assert_eq!(vessel.parts[7].thrust(), 0.0);
    for (i, part) in vessel.parts.iter().enumerate() {
        for tank in &part.tanks {
            let left = tank.level.at(2_000.0, tank.capacity) / tank.capacity;
            if i == 5 || i == 6 {
                assert!(left < 1e-9, "{} of the {} in {} was left over", left, tank.resource, part.name);
            } else if tank.resource == "Liquid Hydrogen" {
                assert!(left > 0.98, "only boil-off takes hydrogen from {}", part.name);
            } else {
                assert_eq!(left, 1.0, "{} in {} is out of the booster's reach", tank.resource, part.name);
            }
        }
    }
}

#[test]
fn a_solid_motor_burns_from_staging_to_empty_whatever_the_throttle_and_after_it_is_dropped() {
    let mut s = Session::new("solid", Catalog::builtin().clone());
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: "solid-boosters".into(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    let solids: Vec<u32> = s.core.world().vessels[&v].parts.iter().filter(|p| p.name == "solidBooster").map(|p| p.id).collect();
    let liquid = s.core.world().vessels[&v].parts.iter().find(|p| p.name == "boosterEngine").unwrap().id;
    assert_eq!(solids.len(), 2);
    let find = |s: &Session, id: u32| {
        let world = s.core.world();
        let vessel = world.vessels.values().find(|v| v.part(id).is_some()).expect("the part is somewhere");
        (vessel.id, vessel.part(id).unwrap().clone())
    };
    // The newest output the client has been sent for a part: what it applies.
    let sent = |s: &Session, id: u32| {
        s.outs
            .iter()
            .flat_map(|o| &o.control)
            .filter_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::PartUpdates(f)) => Some(f),
                _ => None,
            })
            .flat_map(|f| f.vessels.iter().flat_map(|v| &v.parts))
            .filter(|p| p.part == id)
            .last()
            .map(|p| (p.thrust, p.engine_state()))
            .expect("an output for the part")
    };

    // Not staged: nothing burns, at any throttle.
    frame_at(&mut s, 0.02, 1.0);
    assert!(solids.iter().all(|id| find(&s, *id).1.thrust() == 0.0));
    // Staged with the throttle shut: the liquid engine idles, the solids
    // burn at full.
    frame_at(&mut s, 0.04, 0.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    frame_at(&mut s, 1.0, 0.0);
    assert_eq!(find(&s, liquid).1.thrust(), 0.0);
    let full = find(&s, solids[0]).1.def().unwrap().engine.as_ref().unwrap().clone();
    for id in &solids {
        let (_, part) = find(&s, *id);
        assert_eq!((part.thrust_fraction, part.thrust()), (1.0, full.max_thrust));
        assert_eq!(sent(&s, *id), (full.max_thrust, cp::EngineState::Burning));
    }
    // Half throttle changes the liquid engine and not the solids.
    frame_at(&mut s, 2.0, 0.5);
    assert_eq!(find(&s, liquid).1.thrust_fraction, 0.5);
    assert!(solids.iter().all(|id| find(&s, *id).1.thrust_fraction == 1.0));

    // Dropped with most of the grain left: each is a vessel of its own
    // now, nobody's throttle reaches it, and it goes on burning.
    s.command(cp::command::Op::Stage(cp::Stage {}));
    frame_at(&mut s, 3.0, 0.0);
    assert_eq!(s.core.world().vessels.len(), 3);
    for id in &solids {
        let (vessel, part) = find(&s, *id);
        assert_ne!(vessel, v, "the booster was dropped");
        assert_eq!(part.thrust_fraction, 1.0, "a dropped solid motor still burns");
        assert_eq!(sent(&s, *id), (full.max_thrust, cp::EngineState::Burning), "and the client is told of its thrust");
        assert!(part.tanks[0].level.rate < 0.0 && part.tanks[0].level.at(3.0, part.tanks[0].capacity) > 0.8 * part.tanks[0].capacity);
    }
    assert_eq!(find(&s, liquid).1.thrust(), 0.0, "the core's engine follows the throttle");

    // It burns for exactly as long as its grain lasts at full flow, from
    // the moment it was staged, and then stops.
    let flow = full.max_volume_flows()[0].1;
    let capacity = find(&s, solids[0]).1.tanks[0].capacity;
    let burn = capacity / flow;
    frame_at(&mut s, 0.04 + burn - 0.5, 0.0);
    for id in &solids {
        let (_, part) = find(&s, *id);
        assert_eq!(part.thrust_fraction, 1.0);
        let left = part.tanks[0].level.at(0.04 + burn - 0.5, capacity);
        assert!((left - 0.5 * flow).abs() < 1e-6 * capacity, "{left} L left half a second before burn-out; {} expected", 0.5 * flow);
    }
    frame_at(&mut s, 0.04 + burn + 0.5, 0.0);
    for id in &solids {
        let (_, part) = find(&s, *id);
        assert_eq!((part.thrust(), part.tanks[0].level.at(0.04 + burn + 0.5, capacity)), (0.0, 0.0));
        // Out of grain, it flamed out, with the throttle shut (ENG-23).
        assert_eq!(sent(&s, *id), (0.0, cp::EngineState::FlamedOut));
    }
}

// ---- History, craft files, copies (architecture §9) ---------------------------

/// A topic frame with what is not the craft taken out: its revision, how
/// far its history reaches, and how it stands to the craft files.
fn craft_of(doc: &tp::EditorCraft) -> tp::EditorCraft {
    tp::EditorCraft { revision: 0, undo_steps: 0, redo_steps: 0, unsaved: false, saved_file: String::new(), ..doc.clone() }
}

#[test]
fn undo_and_redo_walk_the_history_and_restore_ids_staging_and_loadouts_exactly() {
    let (mut s, mut e) = editing("History");
    // The document after every step of a session that touches everything
    // history holds: placements, a staging command, a loadout, a part
    // moved with the offset tool, a subtree detached and put elsewhere,
    // and the deletion of a part that had been configured.
    let mut states = vec![s.doc()];
    let mut step = |s: &mut Session, e: &mut Editor, change: &mut dyn FnMut(&mut Session, &mut Editor)| {
        change(s, e);
        states.push(s.doc());
    };
    let report = |s: &mut Session, e: &mut Editor| s.report(e);
    let probe = e.pick("probeCore");
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    let tank = e.add("cryoTank", probe);
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    let engine = e.add("vacEngine", tank);
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    let decoupler = e.add("decoupler", engine);
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    let boosters = e.add_symmetric("solidBooster", decoupler, 2);
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    let (tank_id, engine_id, decoupler_id) = (e.id(tank), e.id(engine), e.id(decoupler));
    step(&mut s, &mut e, &mut |s, _| s.ui(Op::SetPartStage(tp::SetPartStage { parts: vec![decoupler_id], to: Some(tp::set_part_stage::To::NewStageAt(0)), vessel: 0 })));
    let own = vec![tp::LoadoutTank { resource: "Liquid Hydrogen".into(), capacity: 100.0, tier: 3, amount: 100.0 }];
    step(&mut s, &mut e, &mut |s, _| s.ui(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![tank_id], tanks: own.clone(), automatic: false })));
    e.offset(boosters[0], [0.25, 0.0, -0.5]);
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    e.detach(decoupler).unwrap();
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    e.attach(decoupler, tank).unwrap();
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    // The configured tank goes, and the engine on it with everything below.
    e.delete(tank);
    step(&mut s, &mut e, &mut |s, e| report(s, e));
    let last = states.len() - 1;
    assert_eq!(states[last].parts.len(), 1, "only the probe is left");
    assert_eq!(s.core.world().editor.as_ref().unwrap().revision, states[last].revision);

    // Every state is distinct, and each was one step.
    for pair in states.windows(2) {
        assert!(!pair[0].same_as(&pair[1]));
    }
    let depths = |s: &mut Session| {
        s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 99, topic: Some(tp::TopicRef { kind: TopicKind::EditorCraft as i32, id: 0 }) }));
        let frame = s.outs.last().unwrap().topics.iter().flat_map(|(_, m)| &m.events).find_map(|ev| match &ev.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::EditorCraft(c)) => Some((c.undo_steps as usize, c.redo_steps as usize)),
                _ => None,
            },
            _ => None,
        });
        frame.expect("the craft topic")
    };
    assert_eq!(depths(&mut s), (last, 0));

    // All the way back, one step at a time. After each: the document is
    // what it was then, part for part (ids, parents, poses, configuration,
    // stage ids and order); the editor, told what to hold, holds it; and
    // its report of that changes nothing, so the way forward stays open.
    for k in (0..last).rev() {
        assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
        let restored = s.doc();
        assert_eq!(restored.craft_only(), states[k].craft_only(), "undo to step {k}");
        assert!(restored.revision > states[last].revision, "an undo is a change: the revision moves on");
        assert_eq!(s.told().parts.iter().map(|p| p.id).collect::<Vec<_>>(), states[k].craft_parts().map(|p| p.id).collect::<Vec<_>>());
        s.follow(&mut e);
        assert_eq!(s.doc().craft_only(), states[k].craft_only(), "the editor's report of what it was told to hold changes nothing");
        assert_eq!(depths(&mut s), (k, last - k));
        restored.check().unwrap();
    }
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Refused, "there is nothing before the empty craft");
    assert!(s.doc().parts.is_empty() && e.parts.is_empty());

    // And forward again to the end: the deleted tank is back under its id
    // with the loadout it had, on the way; the decoupler is in its stage.
    for k in 1..=last {
        assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Ok);
        s.follow(&mut e);
        assert_eq!(s.doc().craft_only(), states[k].craft_only(), "redo to step {k}");
        assert_eq!(depths(&mut s), (k, last - k));
    }
    assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Refused);

    // One step back brings the configured tank and its engine back whole.
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
    s.follow(&mut e);
    let back = s.doc();
    let tank_back = back.part(tank_id).expect("the tank is back under its id");
    assert_eq!(tank_back.config.tanks.as_ref().map(|t| t.iter().map(|t| (t.resource.as_str(), t.capacity, t.tier)).collect::<Vec<_>>()), Some(vec![("Liquid Hydrogen", 100.0, 3)]));
    assert_eq!(back.stage_of(decoupler_id), states[last - 1].stage_of(decoupler_id));
    assert_eq!(back.stage_of(engine_id), states[last - 1].stage_of(engine_id));
    assert_eq!(e.key_of(tank_id).map(|k| e.parts[&k].name.as_str()), Some("cryoTank"), "and the editor holds it under that id");

    // A new change from here closes the way forward.
    let key = e.key_of(tank_id).unwrap();
    e.add("rtg", key);
    s.report(&mut e);
    assert_eq!(depths(&mut s), (last, 0));
    assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Refused);
}

#[test]
fn history_holds_the_last_64_steps_and_forgets_the_oldest() {
    let (mut s, mut e) = editing("Bounded");
    let probe = e.pick("probeCore");
    e.add("boosterEngine", probe);
    s.report(&mut e);
    // Seventy more changes, each its own step.
    let mut states = vec![s.doc()];
    for i in 0..70 {
        s.ui(Op::AddStage(tp::AddStage { at: 0, vessel: 0 }));
        states.push(s.doc());
        assert_eq!(s.doc().stages.len(), i + 2);
    }
    let bound = nova_server::craft::MAX_HISTORY;
    assert_eq!(bound, 64);
    // Exactly the last 64 can be undone, to the state before them; the
    // six steps before that, and the building of the craft, are forgotten.
    for k in 1..=bound {
        assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok, "undo {k}");
        assert_eq!(s.doc().craft_only(), states[70 - k].craft_only());
    }
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Refused, "the 65th step back is not there");
    assert_eq!(s.doc().stages.len(), 7);
    // Forward again, all 64.
    for k in 1..=bound {
        assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Ok, "redo {k}");
    }
    assert_eq!(s.doc().craft_only(), states[70].craft_only());
    assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Refused);
}

#[test]
fn loose_parts_are_outside_history_and_a_restatement_is_no_step() {
    let (mut s, mut e) = editing("Loose");
    let probe = e.pick("probeCore");
    let tank = e.add("boosterTank", probe);
    e.place(tank, [0.0, -1.5, 0.0], None);
    s.report(&mut e);
    let engine = e.add("boosterEngine", tank);
    s.report(&mut e);
    let before_detach = s.doc();
    let depth = |s: &Session| s.core.world().editor.as_ref().map(|d| d.revision).unwrap();

    // A part taken from the list and held is in the document, and is no
    // step of the craft's history; nor is putting it down or renaming.
    let spare = e.pick("rtg");
    s.report(&mut e);
    assert_eq!(s.doc().loose_parts().count(), 1);
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
    // That undid the engine, not the pick: the held part is still held.
    s.follow(&mut e);
    assert!(s.doc().part(e.id(engine)).is_none() && e.parts.contains_key(&spare));
    assert_eq!(s.doc().loose_parts().map(|p| p.id).collect::<Vec<_>>(), vec![e.id(spare)]);
    assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Ok);
    s.follow(&mut e);
    assert_eq!(s.doc().craft_only(), before_detach.craft_only());
    e.delete(spare);
    s.report(&mut e);

    // The engine is pulled off and held: one step. Undone, the craft has
    // it again, and the one that was held is gone from the document and,
    // once the editor has followed, from the editor.
    let engine = e.key_of(before_detach.parts[2].id).unwrap();
    e.detach(engine).unwrap();
    s.report(&mut e);
    assert_eq!((s.doc().craft_parts().count(), s.doc().loose_parts().count()), (2, 1));
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
    assert_eq!((s.doc().craft_parts().count(), s.doc().loose_parts().count()), (3, 0));
    s.follow(&mut e);
    assert_eq!(s.doc().craft_only(), before_detach.craft_only());
    assert!(e.loose.is_empty(), "the stand-in editor no longer holds the copy either");

    // Pulled off and then deleted while held: the pulling off was the
    // step, the deletion of what was then loose was none (the stage that
    // kept its place goes with it, and that is no step either). One undo
    // brings the engine back, staged as it was.
    let engine = e.key_of(before_detach.parts[2].id).unwrap();
    e.detach(engine).unwrap();
    s.report(&mut e);
    e.delete(engine);
    s.report(&mut e);
    assert!(s.doc().stages.is_empty() && s.doc().parts.len() == 2);
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
    s.follow(&mut e);
    assert_eq!(s.doc().craft_only(), before_detach.craft_only());

    // A report that restates the document within what the editor's floats
    // do to it changes nothing: not a pose, not the revision, no step.
    let revision = depth(&s);
    let tank = e.key_of(before_detach.parts[1].id).unwrap();
    e.place(tank, [0.00004, -1.50003, 0.0], None);
    s.report(&mut e);
    assert_eq!(depth(&s), revision);
    assert_eq!(s.doc().part(e.id(tank)).unwrap().placement.org_pos.as_ref().map(|p| p.y), Some(-1.5));
    // A millimetre is a move.
    e.place(tank, [0.0, -1.501, 0.0], None);
    s.report(&mut e);
    assert!(depth(&s) > revision);
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
    assert_eq!(s.doc().part(e.id(tank)).unwrap().placement.org_pos.as_ref().map(|p| p.y), Some(-1.5));
}

#[test]
fn a_copied_part_starts_with_its_sources_configuration_and_place_in_the_order() {
    let (mut s, mut e) = editing("Copies");
    let probe = e.pick("probeCore");
    let tank = e.add("serviceTank", probe);
    let engine = e.add("boosterEngine", tank);
    s.report(&mut e);
    // The player loads the tank their own way and stages the engine apart.
    let own = vec![tp::LoadoutTank { resource: "Hydrazine".into(), capacity: 321.0, tier: 1, amount: 321.0 }];
    s.ui(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank)], tanks: own, automatic: false }));
    s.ui(Op::AddStage(tp::AddStage { at: 0, vessel: 0 }));
    let stage = s.doc().stages[0].id;
    s.ui(Op::SetPartStage(tp::SetPartStage { parts: vec![e.id(engine)], to: Some(tp::set_part_stage::To::Stage(stage)), vessel: 0 }));
    let source = s.doc();

    // Alt-click on the tank: it and the engine on it are copied, and held.
    let copies = e.copy(tank);
    s.report(&mut e);
    let doc = s.doc();
    doc.check().unwrap();
    let (tank_copy, engine_copy) = (doc.part(e.id(copies[0])).unwrap(), doc.part(e.id(copies[1])).unwrap());
    assert!(tank_copy.loose && tank_copy.id != e.id(tank), "a copy is a new part with a new id");
    assert_eq!(tank_copy.config, source.part(e.id(tank)).unwrap().config, "loaded as its source is");
    assert_eq!(doc.stage_of(engine_copy.id), Some(stage), "and in its source's stage");
    // The source is untouched.
    assert_eq!(doc.craft_only(), source.craft_only());

    // Attached, the copy is part of the craft as it was configured; a
    // later change to the source does not reach it.
    e.attach(copies[0], probe).unwrap();
    s.report(&mut e);
    s.ui(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank)], tanks: vec![], automatic: true }));
    let doc = s.doc();
    assert_eq!(doc.part(e.id(copies[0])).unwrap().config.tanks.as_ref().map(|t| t[0].capacity), Some(321.0));
    assert_eq!(doc.stages[0].parts, vec![e.id(engine), e.id(copies[1])]);

    // A symmetric placement: the counterparts are copies of the first.
    // Placed fresh they are all new, and are staged by the default rule.
    let ring = e.add_symmetric("solidBooster", probe, 3);
    s.report(&mut e);
    let doc = s.doc();
    let stages: BTreeSet<Option<u32>> = ring.iter().map(|k| doc.stage_of(e.id(*k))).collect();
    assert!(stages.len() == 1 && !stages.contains(&None), "one stage for the three");
    assert_eq!(doc.part(e.id(ring[0])).unwrap().symmetry.len(), 2);

    // The same when a copy claims its source's id instead of saying so
    // (a part stock rebuilt): the later claimant is the copy.
    let mut report = e.report();
    let tank_at = report.parts.iter().position(|p| p.id == e.id(tank)).unwrap();
    let mut twin = report.parts[tank_at].clone();
    twin.parent = -1;
    twin.loose = true;
    twin.symmetry.clear();
    report.parts.push(twin);
    s.ui(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank)], tanks: vec![tp::LoadoutTank { resource: "RP-1".into(), capacity: 7.0, tier: 0, amount: 7.0 }], automatic: false }));
    let ids = s.command(cp::command::Op::StructureChanged(report)).editor.unwrap().part_ids;
    let twin = *ids.last().unwrap();
    assert!(twin != e.id(tank));
    assert_eq!(s.doc().part(twin).unwrap().config.tanks.as_ref().map(|t| t[0].capacity), Some(7.0));
}

#[test]
fn a_craft_saved_and_opened_again_is_the_same_craft_under_new_ids() {
    let (server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::CraftFiles, 0).unwrap();
    assert_eq!(ui.craft_files.as_ref().map(|f| f.crafts.len()), Some(0), "no craft has been saved");
    // A craft with something of everything a document holds.
    let name = "Kerbal X (v2): \"test/α\"";
    let mut e = Editor::new(name);
    let k = build_two_stage(&mut e, &mut c);
    let pair = e.add_symmetric("solidBooster", k.booster_tank, 2);
    e.offset(pair[0], [0.5, 0.0, 0.0]);
    e.root_position = Some(pb::Vec3 { x: 0.0, y: 15.0, z: 0.0 });
    let spare = e.pick("rtg");
    e.sync(&mut c).unwrap();
    let built = craft(&mut ui);
    ok(&mut ui, set_stage(vec![e.id(k.decoupler)], tp::set_part_stage::To::Stage(built.parts.iter().find(|p| p.id == e.id(k.booster)).unwrap().stage)));
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(k.upper_tank)], tanks: vec![tp::LoadoutTank { resource: "Liquid Hydrogen".into(), capacity: 900.0, tier: 2, amount: 900.0 }], automatic: false }));
    ok(&mut ui, Op::AddStage(tp::AddStage { at: 1, vessel: 0 }));
    let saved = craft(&mut ui);
    assert_eq!(saved.loose_parts, 1);

    // Saved from KSP's side under the craft's own name.
    let result = c.save_craft("").unwrap();
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let listed = c.list_crafts().unwrap();
    assert_eq!(listed.iter().map(|x| (x.name.as_str(), x.parts, x.stages)).collect::<Vec<_>>(), vec![(name, 10, 2)]);
    assert!(listed[0].dry_mass > 0.0);
    ui.sync().unwrap();
    assert_eq!(ui.craft_files.as_ref().unwrap().crafts.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec![name], "the UI's list has it without asking");
    // The file holds no identity of this world: parts 1..n, in order.
    let files: Vec<_> = std::fs::read_dir(server.data_dir.join("crafts")).unwrap().map(|f| f.unwrap().path()).collect();
    assert_eq!(files.len(), 1);
    let bytes = std::fs::read(&files[0]).unwrap();
    let file = <pb::CraftFile as prost::Message>::decode(bytes.as_slice()).unwrap();
    let document = file.document.as_ref().unwrap();
    assert_eq!(document.parts.iter().map(|p| p.id).collect::<Vec<_>>(), (1..=10).collect::<Vec<u32>>());
    assert!(document.parts.iter().all(|p| !p.loose), "what is held is not part of the craft, nor of its file");
    // Saved again unchanged it is the same bytes; by the UI, under another name.
    assert_eq!(c.save_craft(name).unwrap().status, cp::Status::Ok as i32);
    assert_eq!(std::fs::read(&files[0]).unwrap(), bytes);
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: "Copy".into() }));
    assert_eq!(craft_names(&mut ui), vec!["Copy", name]);

    // A new craft: the document is empty, and the editor is told so.
    let told = c.editor_crafts.len();
    c.new_craft().unwrap();
    assert!(c.editor_crafts.len() > told && c.editor_crafts.last().unwrap().parts.is_empty());
    e.delete(spare);
    e.follow(&mut c).unwrap();
    let empty = craft(&mut ui);
    assert!(empty.parts.is_empty() && empty.stages.is_empty() && e.parts.is_empty());

    // Opened: the same craft, every part under a new id.
    let result = c.open_craft(name).unwrap();
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let opened = craft(&mut ui);
    check_frame(&opened);
    assert_eq!(opened.parts.len(), 10);
    let old_ids: BTreeSet<u32> = saved.parts.iter().map(|p| p.id).collect();
    assert!(opened.parts.iter().all(|p| !old_ids.contains(&p.id)), "a file holds no identity: opening it mints ids");
    // Equal, part for part, under the renaming of ids the order gives.
    let rename: std::collections::BTreeMap<u32, u32> = saved.parts.iter().zip(&opened.parts).map(|(a, b)| (a.id, b.id)).collect();
    let to = |id: &u32| if *id == 0 { 0 } else { rename[id] };
    let mut expected = craft_of(&saved);
    expected.loose_parts = 0;
    expected.root = to(&expected.root);
    for p in &mut expected.parts {
        p.id = to(&p.id);
        p.parent = to(&p.parent);
        p.symmetry = p.symmetry.iter().map(to).collect();
        p.tank_engines = p.tank_engines.iter().map(to).collect();
        p.tank_loaded_for = to(&p.tank_loaded_for);
    }
    for stage in &mut expected.stages {
        stage.parts = stage.parts.iter().map(to).collect();
        stage.loose_parts = 0;
    }
    assert_eq!(craft_of(&opened), expected);
    assert_eq!((opened.undo_steps, opened.redo_steps), (0, 0), "an opened craft starts its own history");
    // The editor is told to hold it, with the poses and the editor's own
    // state it reported; holding it, its report changes nothing.
    let told = c.editor_crafts.last().unwrap().clone();
    assert_eq!(told.parts.iter().map(|p| p.id).collect::<Vec<_>>(), opened.parts.iter().map(|p| p.id).collect::<Vec<_>>());
    assert_eq!(told.root_position, Some(pb::Vec3 { x: 0.0, y: 15.0, z: 0.0 }));
    assert!(told.parts.iter().any(|p| p.editor.as_ref().is_some_and(|x| x.att_pos == Some(pb::Vec3 { x: 0.5, y: 0.0, z: 0.0 }))), "the offset tool's state came back");
    e.follow(&mut c).unwrap();
    assert_eq!(craft(&mut ui), opened, "the report of what was opened is a restatement");

    // It launches and flies as the craft that was saved would.
    let v = c.launch_document().unwrap();
    c.run_for(0.1).unwrap();
    assert_eq!(c.vessels[&v].parts.len(), 10);
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(0.5).unwrap();
    let vessel = c.vessels[&v].clone();
    assert!(vessel.parts.iter().filter(|p| p.name == "solidBooster").all(|p| c.outputs[&p.id].thrust > 0.0));
    assert_eq!(c.vessels.len(), 2, "the decoupler was staged with the booster, as saved");
}

fn craft_names(ui: &mut TopicProbe) -> Vec<String> {
    ui.sync().unwrap();
    ui.craft_files.as_ref().expect("the craft files").crafts.iter().map(|c| c.name.clone()).collect()
}

#[test]
fn craft_files_refuse_what_cannot_be_a_name_and_a_file_that_is_not_a_craft() {
    let (server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Named");
    // Nothing to save yet.
    assert_eq!(c.save_craft("Empty").unwrap().status, cp::Status::Refused as i32);
    e.pick("probeCore");
    e.sync(&mut c).unwrap();
    let long = "x".repeat(121);
    for bad in ["", " lead", "trail ", "tab\there", long.as_str()] {
        let mut named = Editor::new(bad);
        named.pick("probeCore");
        // (An empty name falls back to the document's, which is empty here too.)
        if bad.is_empty() {
            named.sync(&mut c).unwrap();
        }
        assert_eq!(c.save_craft(bad).unwrap().status, cp::Status::InvalidArgument as i32, "{bad:?}");
    }
    e.sync(&mut c).unwrap();
    // Names a file system would choke on are fine, and distinct names are
    // distinct files.
    for good in ["a/b", "a_b", "..", ".hidden", "C:\\x", "Ünïcödé 🚀", "x.nvc"] {
        assert_eq!(c.save_craft(good).unwrap().status, cp::Status::Ok as i32, "{good:?}");
    }
    let mut names: Vec<String> = c.list_crafts().unwrap().into_iter().map(|x| x.name).collect();
    names.sort();
    assert_eq!(names, vec!["..", ".hidden", "C:\\x", "a/b", "a_b", "x.nvc", "Ünïcödé 🚀"]);
    let dir = server.data_dir.join("crafts");
    assert!(std::fs::read_dir(&dir).unwrap().all(|f| f.unwrap().path().parent() == Some(dir.as_path())), "every file is in the crafts directory");
    assert!(!server.data_dir.join("b.nvc").exists() && !server.data_dir.join("crafts").join("a").exists());

    // Nothing of that name; and a file that is not one of the server's.
    assert_eq!(c.open_craft("never saved").unwrap().status, cp::Status::Unavailable as i32);
    std::fs::write(dir.join("Broken.nvc"), b"not a craft").unwrap();
    std::fs::write(dir.join("Old.nvc"), <pb::CraftFile as prost::Message>::encode_to_vec(&pb::CraftFile::default())).unwrap();
    let before = craft(&mut ui);
    for name in ["Broken", "Old"] {
        let r = c.open_craft(name).unwrap();
        assert_eq!(r.status, cp::Status::Internal as i32, "{name}: {}", r.message);
    }
    assert_eq!(craft(&mut ui), before, "a file that cannot be opened leaves the document alone");
    assert_eq!(c.list_crafts().unwrap().len(), 7, "and is not listed");
    // Not in the editor there is nothing to open a craft into.
    c.request_scene(cp::Scene::SpaceCenter).unwrap();
    assert_eq!(c.open_craft("a_b").unwrap().status, cp::Status::Unavailable as i32);
}

#[test]
fn history_works_from_either_channel_and_survives_a_revert_to_the_editor() {
    let (_server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Both");
    let k = build_two_stage(&mut e, &mut c);
    let built = craft(&mut ui);
    assert_eq!((built.undo_steps, built.redo_steps), (8, 0));
    // The UI stages; KSP's side undoes it (Ctrl-Z in the editor).
    ok(&mut ui, set_stage(vec![e.id(k.upper)], tp::set_part_stage::To::Unstaged(true)));
    assert_eq!(c.undo().unwrap().status, cp::Status::Ok as i32);
    e.follow(&mut c).unwrap();
    let undone = craft(&mut ui);
    assert_eq!(craft_of(&undone), craft_of(&built));
    assert_eq!((undone.undo_steps, undone.redo_steps), (8, 1));
    // KSP's side removes a part; the UI undoes it: the frame showing the
    // craft comes before the result, and KSP's editor is told to rebuild.
    e.delete(k.booster);
    e.sync(&mut c).unwrap();
    assert_eq!(craft(&mut ui).parts.len(), 7);
    let told = c.editor_crafts.len();
    let index = ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    assert!(matches!(&ui.messages[index].events[..], [tp::ServerEvent { kind: Some(Ev::Data(d)) }, tp::ServerEvent { kind: Some(Ev::Result(_)) }] if !d.delta));
    c.catch_up().unwrap();
    assert_eq!(c.editor_crafts.len(), told + 1);
    e.follow(&mut c).unwrap();
    let back = craft(&mut ui);
    assert_eq!(craft_of(&back), craft_of(&built));
    assert_eq!(e.key_of(built.parts[7].id).map(|key| e.parts[&key].name.clone()), Some("boosterEngine".to_string()));
    ok(&mut ui, Op::RedoCraft(tp::RedoCraft {}));
    c.catch_up().unwrap();
    e.follow(&mut c).unwrap();
    assert_eq!(craft(&mut ui).parts.len(), 7);
    assert_eq!(status(&mut ui, Op::RedoCraft(tp::RedoCraft {})), tp::CommandStatus::Refused);
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    c.catch_up().unwrap();
    e.follow(&mut c).unwrap();

    // Launch and revert: the document comes back with its history, and
    // the editor is told to hold its craft.
    let before = craft(&mut ui);
    c.launch_document().unwrap();
    c.run_for(0.1).unwrap();
    let told = c.editor_crafts.len();
    let result = c.command(cp::command::Op::RevertToEditor(cp::RevertToEditor {})).unwrap();
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    assert_eq!(c.editor_crafts.len(), told + 1, "reverting, the editor is told what to hold");
    assert_eq!(c.editor_crafts.last().unwrap().parts.iter().map(|p| p.id).collect::<Vec<_>>(), before.parts.iter().map(|p| p.id).collect::<Vec<_>>());
    // A stand-in editor that lost everything in the flight rebuilds from it.
    let mut fresh = Editor::new("Both");
    fresh.hold(c.editor_crafts.last().unwrap());
    fresh.sync(&mut c).unwrap();
    let after = craft(&mut ui);
    assert_eq!(after, before, "document and history are as they were at launch");
    assert_eq!(c.undo().unwrap().status, cp::Status::Ok as i32);
}

// ---- Starting amounts, emptied tanks, craft files (protocol 9) ----------------

fn loadout_tank(resource: &str, capacity: f64, tier: i32, amount: f64) -> tp::LoadoutTank {
    tp::LoadoutTank { resource: resource.into(), capacity, tier, amount }
}

fn loadout(parts: Vec<u32>, tanks: Vec<tp::LoadoutTank>) -> Op {
    Op::SetTankLoadout(tp::SetTankLoadout { parts, tanks, automatic: false })
}

fn tanks_of(craft: &tp::EditorCraft, part: u32) -> Vec<tp::LoadoutTank> {
    craft.parts.iter().find(|p| p.id == part).expect("the part").tanks.clone()
}

/// Kilograms the frame's craft is launched at: dry mass and the starting
/// amounts, by the catalogue's densities.
fn loaded_mass(craft: &tp::EditorCraft, catalog: &tp::Catalog) -> f64 {
    let density = |name: &str| catalog.resources.iter().find(|r| r.name == name).expect("a catalogued resource").density;
    craft.parts.iter().map(|p| p.dry_mass + p.tanks.iter().map(|t| t.amount * density(&t.resource)).sum::<f64>()).sum()
}

#[test]
fn a_craft_is_launched_with_its_starting_amounts_and_its_engine_burns_exactly_those() {
    let mut s = Session::new("amounts", Catalog::builtin().clone());
    let ids = build(&mut s, "Part full", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    // Loaded for its engine, the tank is full.
    let auto = s.core.world().editor.clone().unwrap();
    let loaded = auto.part(ids[1]).unwrap().loadout().to_vec();
    assert!(!loaded.is_empty() && loaded.iter().all(|t| t.amount == t.capacity), "automatic loading fills the tank");
    // The player takes it down to two fifths, in the engine's proportions.
    let part_full: Vec<tp::LoadoutTank> = loaded.iter().map(|t| loadout_tank(&t.resource, t.capacity, t.tier, t.capacity * 0.4)).collect();
    s.ui(loadout(vec![ids[1]], part_full.clone()));
    let doc = s.core.world().editor.clone().unwrap();
    let catalog = s.core.catalog().clone();
    let density = |name: &str| catalog.resource(name).unwrap().density;
    let dry: f64 = doc.craft_parts().map(|p| p.def.as_ref().unwrap().dry_mass).sum();
    let propellant: f64 = part_full.iter().map(|t| t.amount * density(&t.resource)).sum();
    assert!(propellant > 0.0);
    assert!((doc.loaded_mass(&catalog) - (dry + propellant)).abs() < 1e-9, "the document's mass is its dry mass and its starting amounts");

    // Mass at launch is dry mass plus the starting amounts.
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    let ut0 = s.core.world().ut;
    let vessel = &s.core.world().vessels[&v];
    assert!((vessel.mass(ut0, s.core.world().kerbal_mass_kg) - (dry + propellant)).abs() < 1e-6, "launched at {} kg, not {} kg", vessel.mass(ut0, s.core.world().kerbal_mass_kg), dry + propellant);
    for (tank, want) in vessel.parts[1].tanks.iter().zip(&part_full) {
        assert_eq!((tank.resource.as_str(), tank.capacity, tank.level.at(ut0, tank.capacity)), (want.resource.as_str(), want.capacity, want.amount));
    }

    // The engine burns exactly that: it runs for propellant / flow and
    // stops with nothing left.
    let flow = vessel.parts[2].def.as_ref().unwrap().engine.as_ref().unwrap().max_mass_flow();
    let ignition = 0.02;
    frame_at(&mut s, ignition, 1.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    let burnout = ignition + propellant / flow;
    frame_at(&mut s, burnout - 0.1, 1.0);
    let vessel = &s.core.world().vessels[&v];
    assert!(vessel.parts[2].thrust() > 0.0, "still burning a tenth of a second before the predicted burn-out");
    assert!((vessel.mass(burnout - 0.1, s.core.world().kerbal_mass_kg) - (dry + 0.1 * flow)).abs() < 0.05, "a tenth of a second of propellant is left");
    frame_at(&mut s, burnout + 0.1, 1.0);
    let vessel = &s.core.world().vessels[&v];
    assert_eq!(vessel.parts[2].thrust(), 0.0, "burnt out a tenth of a second after it");
    assert!(vessel.parts[1].tanks.iter().all(|t| t.level.at(burnout + 0.1, t.capacity) < 1e-6), "nothing is left");
    assert!((vessel.mass(burnout + 0.1, s.core.world().kerbal_mass_kg) - dry).abs() < 1e-3, "what burned is what it started with");
}

#[test]
fn starting_amounts_and_an_emptied_tank_are_the_players_and_survive_undo_copy_balance_and_files() {
    let (_server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::Catalog, 0).unwrap();
    ui.subscribe(TopicKind::CraftFiles, 0).unwrap();
    let mut e = Editor::new("Amounts");
    let k = build_two_stage(&mut e, &mut c);
    let (upper_tank, booster_tank, booster) = (e.id(k.upper_tank), e.id(k.booster_tank), e.id(k.booster));
    let built = craft(&mut ui);
    // Whatever the server loaded or the definition fixed is full.
    assert!(built.parts.iter().flat_map(|p| &p.tanks).all(|t| t.amount == t.capacity));
    assert!(built.parts.iter().filter(|p| p.tank_volume > 0.0).all(|p| !p.tanks.is_empty()));

    // An amount is between nothing and the tank's capacity.
    for (bad, why) in [(1000.1, "more than the tank holds"), (-1.0, "less than nothing"), (f64::NAN, "not a number")] {
        let (r, _) = ui.command(loadout(vec![booster_tank], vec![loadout_tank("RP-1", 1000.0, 0, bad)])).unwrap();
        assert_eq!(r.status, tp::CommandStatus::InvalidArgument as i32, "{why}: {}", r.message);
    }
    let (r, _) = ui
        .command(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![booster_tank], tanks: vec![loadout_tank("RP-1", 1.0, 0, 1.0)], automatic: true }))
        .unwrap();
    assert_eq!(r.status, tp::CommandStatus::InvalidArgument as i32, "automatic loading takes no tanks");
    assert_eq!(craft(&mut ui), built, "a refused loadout changes nothing");

    // Part full, one tank empty: the frame says what was asked, and the
    // tank is the player's.
    let own = vec![loadout_tank("RP-1", 1000.0, 0, 250.0), loadout_tank("Liquid Oxygen", 1000.0, 1, 0.0)];
    ok(&mut ui, loadout(vec![booster_tank], own.clone()));
    let set = craft(&mut ui);
    assert_eq!(tanks_of(&set, booster_tank), own);
    assert_eq!(set.parts.iter().find(|p| p.id == booster_tank).unwrap().tank_loaded_for, 0);

    // Emptied by hand: no tanks, and not "uninitialised", though an
    // engine draws from it. Nothing loads it again.
    ok(&mut ui, loadout(vec![upper_tank], vec![]));
    let emptied = craft(&mut ui);
    let upper = emptied.parts.iter().find(|p| p.id == upper_tank).unwrap().clone();
    assert!(upper.tanks.is_empty() && !upper.tanks_uninitialised && !upper.tank_engines.is_empty());
    ok(&mut ui, Op::AddStage(tp::AddStage { at: 0, vessel: 0 }));
    e.sync(&mut c).unwrap();
    let still = craft(&mut ui);
    assert!(tanks_of(&still, upper_tank).is_empty() && !still.parts.iter().any(|p| p.tanks_uninitialised));

    // Undo and redo restore amounts and the emptied state exactly.
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    let undone = craft(&mut ui);
    assert_eq!(tanks_of(&undone, upper_tank), tanks_of(&built, upper_tank), "the emptying is undone");
    assert_eq!(tanks_of(&undone, booster_tank), own, "the amounts are as they were before it");
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    assert_eq!(tanks_of(&craft(&mut ui), booster_tank), tanks_of(&built, booster_tank), "and full before that");
    for _ in 0..3 {
        ok(&mut ui, Op::RedoCraft(tp::RedoCraft {}));
    }
    let redone = craft(&mut ui);
    assert_eq!(craft_of(&redone), craft_of(&still));

    // Balance keeps how full each resource was: a quarter of the RP-1,
    // none of the oxygen, in the engine's proportions and the tiers kept.
    ok(&mut ui, Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![booster_tank], engine: 0 }));
    let balanced = craft(&mut ui);
    let tanks = tanks_of(&balanced, booster_tank);
    assert_eq!(tanks.iter().map(|t| (t.resource.as_str(), t.tier)).collect::<Vec<_>>(), vec![("RP-1", 0), ("Liquid Oxygen", 1)]);
    assert!((tanks[0].amount / tanks[0].capacity - 0.25).abs() < 1e-12 && tanks[1].amount == 0.0);
    assert!((tanks[0].capacity / tanks[1].capacity - 45.0 / 55.0).abs() < 1e-9);
    assert_eq!(balanced.parts.iter().find(|p| p.id == booster_tank).unwrap().tank_loaded_for, booster);
    // Asked of the emptied tank, it is loaded for its engine, full.
    ok(&mut ui, Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![upper_tank], engine: 0 }));
    assert!(tanks_of(&craft(&mut ui), upper_tank).iter().all(|t| t.amount == t.capacity && t.capacity > 0.0));
    ok(&mut ui, loadout(vec![upper_tank], vec![]));

    // The editor holds what the undos and redos told it to, as the mod
    // does before its next report (a report based on an older directive
    // is stale).
    e.follow(&mut c).unwrap();
    // A copy starts as its source: the same amounts, and emptied if its
    // source was.
    let copies = e.copy(k.upper_tank);
    e.sync(&mut c).unwrap();
    let doc_parts = craft(&mut ui);
    assert_eq!(doc_parts.loose_parts as usize, copies.len());
    e.attach(copies[0], k.probe).unwrap();
    e.sync(&mut c).unwrap();
    let copied = craft(&mut ui);
    let copy = copied.parts.iter().find(|p| p.id == e.id(copies[0])).unwrap();
    assert!(copy.tanks.is_empty() && !copy.tanks_uninitialised, "a copy of an emptied tank is an emptied tank");
    e.delete(copies[0]);
    e.sync(&mut c).unwrap();

    // The craft file's mass is dry mass plus the starting amounts, and
    // what is opened is what was saved.
    let saved = craft(&mut ui);
    let catalog = ui.catalog.clone().expect("the catalogue");
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: String::new() }));
    ui.sync().unwrap();
    let file = ui.craft_files.as_ref().unwrap().crafts[0].clone();
    let dry: f64 = saved.parts.iter().map(|p| p.dry_mass).sum();
    assert!((file.dry_mass - dry).abs() < 1e-3 * dry.max(1.0));
    assert!((file.loaded_mass - loaded_mass(&saved, &catalog)).abs() < 1e-3, "{} kg listed, {} kg by the amounts", file.loaded_mass, loaded_mass(&saved, &catalog));
    assert!(file.loaded_mass > file.dry_mass);
    c.new_craft().unwrap();
    e = Editor::new("");
    e.follow(&mut c).unwrap();
    assert_eq!(c.open_craft("Amounts").unwrap().status, cp::Status::Ok as i32);
    e.follow(&mut c).unwrap();
    let opened = craft(&mut ui);
    assert_eq!(opened.parts.iter().map(|p| (p.tanks.clone(), p.tanks_uninitialised)).collect::<Vec<_>>(), saved.parts.iter().map(|p| (p.tanks.clone(), p.tanks_uninitialised)).collect::<Vec<_>>());

    // The vessel KSP is given weighs what the document said.
    let v = c.launch_document().unwrap();
    c.run_for(0.1).unwrap();
    let mass = c.mass(&c.vessels[&v]).expect("mass known");
    assert!((mass - loaded_mass(&opened, &catalog)).abs() < 0.01, "{mass} kg on the pad, {} kg in the editor", loaded_mass(&opened, &catalog));
    c.command_ok(cp::command::Op::RevertToEditor(cp::RevertToEditor {})).unwrap();
    e.follow(&mut c).unwrap();

    // Automatic again: uninitialised, so loaded at once for the engine
    // that draws from it, and full.
    let reverted = craft(&mut ui);
    let upper_tank = reverted.parts.iter().find(|p| p.name == "cryoTank").unwrap().id;
    assert!(tanks_of(&reverted, upper_tank).is_empty());
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![upper_tank], tanks: vec![], automatic: true }));
    let auto = craft(&mut ui);
    let part = auto.parts.iter().find(|p| p.id == upper_tank).unwrap();
    assert!(!part.tanks.is_empty() && part.tanks.iter().all(|t| t.amount == t.capacity) && part.tank_loaded_for != 0);
    // A fixed tank takes an amount too, and automatic gives its
    // definition's contents back, full.
    let mono = auto.parts.iter().find(|p| p.name == "monoTank").unwrap().clone();
    assert!(mono.tank_fixed);
    ok(&mut ui, loadout(vec![mono.id], vec![loadout_tank("Hydrazine", 250.0, 0, 100.0)]));
    assert_eq!(tanks_of(&craft(&mut ui), mono.id), vec![loadout_tank("Hydrazine", 250.0, 0, 100.0)]);
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![mono.id], tanks: vec![], automatic: true }));
    assert_eq!(tanks_of(&craft(&mut ui), mono.id), mono.tanks);
}

fn files(ui: &mut TopicProbe) -> Vec<tp::CraftFileSummary> {
    ui.sync().unwrap();
    ui.craft_files.as_ref().expect("the craft files").crafts.clone()
}

#[test]
fn unsaved_means_the_craft_differs_from_what_was_last_saved_or_opened() {
    let (_server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::CraftFiles, 0).unwrap();
    let unsaved = |ui: &mut TopicProbe| {
        let frame = craft(ui);
        (frame.unsaved, frame.saved_file)
    };
    // Nothing to lose in an empty editor.
    assert_eq!(unsaved(&mut ui), (false, String::new()));
    let mut e = Editor::new("First");
    let k = build_two_stage(&mut e, &mut c);
    assert_eq!(unsaved(&mut ui), (true, String::new()), "a craft that was never saved");

    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: String::new() }));
    assert_eq!(unsaved(&mut ui), (false, "First".to_string()));
    // A restatement, and what happens to detached parts, change nothing.
    e.sync(&mut c).unwrap();
    let spare = e.pick("rtg");
    e.sync(&mut c).unwrap();
    assert_eq!(unsaved(&mut ui), (false, "First".to_string()), "a detached part is not saved, so it is not unsaved");
    e.delete(spare);
    e.sync(&mut c).unwrap();

    // Any change to the craft; undone, it is the saved craft again; and
    // so it is when the same craft is reached by other steps.
    ok(&mut ui, Op::AddStage(tp::AddStage { at: 0, vessel: 0 }));
    let added = craft(&mut ui).stages[0].id;
    assert!(unsaved(&mut ui).0);
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    assert!(!unsaved(&mut ui).0, "undone back to what was saved");
    ok(&mut ui, Op::RedoCraft(tp::RedoCraft {}));
    assert!(unsaved(&mut ui).0);
    ok(&mut ui, Op::RemoveStage(tp::RemoveStage { stage: added, vessel: 0 }));
    assert!(!unsaved(&mut ui).0, "the same craft by another road");
    let tank = e.id(k.booster_tank);
    let full = tanks_of(&craft(&mut ui), tank);
    let mut less = full.clone();
    less[0].amount /= 2.0;
    ok(&mut ui, loadout(vec![tank], less));
    assert!(unsaved(&mut ui).0, "a starting amount is part of the craft");
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    assert!(!unsaved(&mut ui).0);

    // The name and the description are saved too, and are no steps.
    let steps = craft(&mut ui).undo_steps;
    ok(&mut ui, Op::RenameCraft(tp::RenameCraft { name: "Second".into() }));
    let renamed = craft(&mut ui);
    assert_eq!((renamed.name.as_str(), renamed.unsaved, renamed.undo_steps), ("Second", true, steps));
    // KSP's editor is told, shows it, and its report restates it.
    c.catch_up().unwrap();
    assert_eq!(c.craft_infos.last().map(|i| i.name.as_str()), Some("Second"));
    let told = c.editor_crafts.len();
    e.follow(&mut c).unwrap();
    assert_eq!((e.name.as_str(), c.editor_crafts.len()), ("Second", told), "a rename says nothing of the parts");
    assert_eq!(craft(&mut ui), renamed, "the editor's report restates the name");
    ok(&mut ui, Op::RenameCraft(tp::RenameCraft { name: "First".into() }));
    e.follow(&mut c).unwrap();
    assert!(!unsaved(&mut ui).0);
    ok(&mut ui, Op::SetCraftDescription(tp::SetCraftDescription { description: "Two stages.\nFlies.".into() }));
    e.follow(&mut c).unwrap();
    let described = craft(&mut ui);
    assert_eq!((described.description.as_str(), described.unsaved, described.undo_steps), ("Two stages.\nFlies.", true, steps));
    assert_eq!(e.description, "Two stages.\nFlies.");
    // Typed into stock's own field, it comes with the next report.
    e.description = "Typed in KSP.".into();
    e.sync(&mut c).unwrap();
    assert_eq!(craft(&mut ui).description, "Typed in KSP.");
    let long = "x".repeat(2001);
    for bad in [long.as_str(), "bell\u{7}"] {
        assert_eq!(status(&mut ui, Op::SetCraftDescription(tp::SetCraftDescription { description: bad.into() })), tp::CommandStatus::InvalidArgument);
    }
    let long = "x".repeat(121);
    for bad in ["", " lead", "trail ", "tab\there", long.as_str()] {
        assert_eq!(status(&mut ui, Op::RenameCraft(tp::RenameCraft { name: bad.into() })), tp::CommandStatus::InvalidArgument, "{bad:?}");
    }
    assert_eq!(craft(&mut ui).name, "First");

    // Saved under another name: that file holds this craft, which keeps
    // its own name.
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: "Copy".into() }));
    assert_eq!(unsaved(&mut ui), (false, "Copy".to_string()));
    let listed = files(&mut ui);
    assert_eq!(listed.iter().map(|f| (f.name.as_str(), f.description.as_str())).collect::<Vec<_>>(), vec![("Copy", "Typed in KSP."), ("First", "")]);
    assert!(listed.iter().all(|f| f.saved_at > 1_600_000_000 && f.loaded_mass >= f.dry_mass && f.dry_mass > 0.0));

    // Deleting another file is nothing to the document; deleting its own
    // leaves it with nothing saved.
    let before = craft(&mut ui);
    ok(&mut ui, Op::DeleteCraftFile(tp::DeleteCraftFile { name: "First".into() }));
    assert_eq!(craft(&mut ui), before);
    ok(&mut ui, Op::DeleteCraftFile(tp::DeleteCraftFile { name: "Copy".into() }));
    let after = craft(&mut ui);
    assert_eq!((after.unsaved, after.saved_file.as_str(), after.revision), (true, "", before.revision), "the document itself is untouched");
    assert!(files(&mut ui).is_empty());

    // Opened, it is saved; so it stays through the editor's own report,
    // a launch and a revert; a new craft has nothing to lose.
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: "Kept".into() }));
    c.new_craft().unwrap();
    e = Editor::new("");
    e.follow(&mut c).unwrap();
    assert_eq!(unsaved(&mut ui), (false, String::new()));
    assert_eq!(c.open_craft("Kept").unwrap().status, cp::Status::Ok as i32);
    e.follow(&mut c).unwrap();
    assert_eq!(unsaved(&mut ui), (false, "Kept".to_string()));
    assert_eq!(craft(&mut ui).description, "Typed in KSP.", "the description came back with the file");
    c.launch_document().unwrap();
    c.run_for(0.1).unwrap();
    c.command_ok(cp::command::Op::RevertToEditor(cp::RevertToEditor {})).unwrap();
    e.follow(&mut c).unwrap();
    assert_eq!(unsaved(&mut ui), (false, "Kept".to_string()), "a revert does not rewind the files");
    ok(&mut ui, Op::AddStage(tp::AddStage { at: 0, vessel: 0 }));
    assert!(unsaved(&mut ui).0);
    // A game loaded or started has saved nothing of its document yet.
    c.new_game().unwrap();
    c.request_scene(cp::Scene::Editor).unwrap();
    assert_eq!(unsaved(&mut ui), (false, String::new()));
}

#[test]
fn craft_files_are_deleted_and_renamed_and_what_cannot_be_done_is_refused_and_changes_nothing() {
    let (server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::CraftFiles, 0).unwrap();
    let mut e = Editor::new("One");
    build_two_stage(&mut e, &mut c);
    ok(&mut ui, Op::SetCraftDescription(tp::SetCraftDescription { description: "The first.".into() }));
    e.follow(&mut c).unwrap();
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: String::new() }));
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: "Two".into() }));
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: "One".into() }));
    let dir = server.data_dir.join("crafts");
    let on_disk = || {
        let mut all: Vec<(String, Vec<u8>)> =
            std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap())).collect();
        all.sort();
        all
    };
    let before = (on_disk(), files(&mut ui), craft(&mut ui));
    assert_eq!(before.1.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["One", "Two"]);

    // Refusals, each of which leaves the files, the list and the document alone.
    use tp::CommandStatus as S;
    let rename = |name: &str, to: &str| Op::RenameCraftFile(tp::RenameCraftFile { name: name.into(), to: to.into() });
    let delete = |name: &str| Op::DeleteCraftFile(tp::DeleteCraftFile { name: name.into() });
    let refused: Vec<(Op, S, &str)> = vec![
        (delete("Never saved"), S::UnknownTarget, "there is no craft named"),
        (delete(""), S::InvalidArgument, "needs a name"),
        (delete(" One"), S::InvalidArgument, "space"),
        (delete("../One"), S::UnknownTarget, "there is no craft named"),
        (rename("Never saved", "Three"), S::UnknownTarget, "there is no craft named"),
        (rename("One", "Two"), S::Refused, "there is already a craft named"),
        (rename("One", ""), S::InvalidArgument, "needs a name"),
        (rename("One", "trail "), S::InvalidArgument, "space"),
        (rename("", "Three"), S::InvalidArgument, "needs a name"),
    ];
    for (op, want, words) in refused {
        let (r, _) = ui.command(op.clone()).unwrap();
        assert_eq!(S::try_from(r.status).unwrap(), want, "{op:?}: {}", r.message);
        assert!(r.message.contains(words), "{op:?}: {:?}", r.message);
        no_ids(&r.message);
        assert_eq!((on_disk(), files(&mut ui), craft(&mut ui)), before, "{op:?} changed something");
    }
    // To its own name: nothing to do, and nothing done.
    ok(&mut ui, rename("One", "One"));
    assert_eq!((on_disk(), files(&mut ui), craft(&mut ui)), before);

    // Renamed: one file under the new name with the same craft, the same
    // description and the time it was saved; the open document keeps its
    // name and follows its file.
    assert_eq!(before.2.saved_file, "One");
    ok(&mut ui, rename("One", "Uno: a/b"));
    let listed = files(&mut ui);
    assert_eq!(listed.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["Two", "Uno: a/b"]);
    let (was, is) = (&before.1[0], &listed[1]);
    assert_eq!((is.parts, is.stages, is.dry_mass, is.loaded_mass, is.description.as_str(), is.saved_at), (was.parts, was.stages, was.dry_mass, was.loaded_mass, "The first.", was.saved_at));
    assert_eq!(on_disk().len(), 2, "the old file is gone");
    let now = craft(&mut ui);
    assert_eq!((now.name.as_str(), now.saved_file.as_str(), now.unsaved, now.revision), ("One", "Uno: a/b", false, before.2.revision));
    // Opened under its new name it is the same craft, named as its file.
    assert_eq!(c.open_craft("One").unwrap().status, cp::Status::Unavailable as i32);
    assert_eq!(c.open_craft("Uno: a/b").unwrap().status, cp::Status::Ok as i32);
    e.follow(&mut c).unwrap();
    let opened = craft(&mut ui);
    assert_eq!((opened.name.as_str(), opened.parts.len(), opened.description.as_str(), opened.unsaved), ("Uno: a/b", before.2.parts.len(), "The first.", false));
    assert_eq!(opened.parts.iter().map(|p| (&p.name, &p.tanks)).collect::<Vec<_>>(), before.2.parts.iter().map(|p| (&p.name, &p.tanks)).collect::<Vec<_>>());

    // Deleted: gone from the directory and the list, from either scene.
    c.request_scene(cp::Scene::SpaceCenter).unwrap();
    ok(&mut ui, delete("Two"));
    assert_eq!(files(&mut ui).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["Uno: a/b"]);
    assert_eq!(on_disk().len(), 1);
    assert_eq!(status(&mut ui, delete("Two")), S::UnknownTarget, "it is deleted once");
}

// ---- Feed marks (STAGE-20, STAGE-21) and the explosive node (STAGE-10) --------

fn feeds(parts: Vec<u32>, stages: Vec<i32>) -> Op {
    Op::SetTankFeeds(tp::SetTankFeeds { parts, stages })
}

/// STAGE-20: the player marks drop tanks as feeding the core, and the
/// craft then flies as the `drop-tanks` fixture does: the marked tanks
/// drain first, one way.
#[test]
fn a_tank_marked_as_feeding_a_stage_supplies_its_engines_and_the_mark_is_configuration() {
    let (_server, mut c, mut ui) = in_the_editor();
    let mut e = Editor::new("Hauler");
    let probe = e.pick("probeCore");
    e.sync(&mut c).unwrap();
    let mut add = |e: &mut Editor, name: &str, parent: Key| {
        let key = e.add(name, parent);
        e.sync(&mut c).unwrap();
        key
    };
    add(&mut e, "rtg", probe);
    let core = add(&mut e, "boosterTank", probe);
    let engine = add(&mut e, "boosterEngine", core);
    let left = add(&mut e, "decoupler", core);
    let drop_left = add(&mut e, "boosterTank", left);
    let right = add(&mut e, "decoupler", core);
    let drop_right = add(&mut e, "boosterTank", right);
    let (core, engine, drops) = (e.id(core), e.id(engine), vec![e.id(drop_left), e.id(drop_right)]);
    // The engine first, then the drop tanks go.
    ok(&mut ui, set_stage(vec![engine], tp::set_part_stage::To::NewStageAt(0)));
    let built = craft(&mut ui);
    let part = |frame: &tp::EditorCraft, id: u32| frame.parts.iter().find(|p| p.id == id).unwrap().clone();
    assert_eq!((part(&built, core).leaves_with, part(&built, engine).leaves_with), (-1, -1), "nothing drops the core");
    assert!(drops.iter().all(|d| part(&built, *d).leaves_with == 0), "the drop tanks leave with the last stage");
    // No engine shares their stage: nothing loaded them, nothing draws from them.
    assert!(drops.iter().all(|d| part(&built, *d).tanks_uninitialised && part(&built, *d).tank_engines.is_empty()));

    // What cannot be marked is refused and changes nothing.
    use tp::CommandStatus as S;
    for (op, want) in [
        (feeds(drops.clone(), vec![5]), S::Refused),
        (feeds(drops.clone(), vec![-2]), S::InvalidArgument),
        (feeds(drops.clone(), vec![-1, -1]), S::InvalidArgument),
        (feeds(vec![e.id(probe)], vec![-1]), S::Refused),
        (feeds(vec![], vec![-1]), S::InvalidArgument),
        (feeds(vec![drops[0], 999_999], vec![-1]), S::UnknownTarget),
    ] {
        let (r, _) = ui.command(op.clone()).unwrap();
        assert_eq!(S::try_from(r.status).unwrap(), want, "{op:?}: {}", r.message);
        no_ids(&r.message);
    }
    assert_eq!(craft(&mut ui), built);

    // Marked for the core: the core's engine draws from them, and they are
    // loaded for it at once, full. One step of history.
    ok(&mut ui, feeds(drops.clone(), vec![-1, 0]));
    let marked = craft(&mut ui);
    check_frame(&marked);
    assert_eq!(marked.undo_steps, built.undo_steps + 1);
    for d in &drops {
        let p = part(&marked, *d);
        assert_eq!(p.tank_feeds, vec![-1], "its own stage is not a mark");
        assert_eq!((p.tank_engines.clone(), p.tank_loaded_for, p.tanks_uninitialised), (vec![engine], engine, false));
        assert!(p.tanks.iter().all(|t| t.amount == t.capacity) && !p.tanks.is_empty());
    }
    assert!(part(&marked, core).tank_feeds.is_empty(), "a mark is one-way and the core has none");
    // Undone and redone exactly.
    ok(&mut ui, Op::UndoCraft(tp::UndoCraft {}));
    assert_eq!(craft_of(&craft(&mut ui)), craft_of(&built));
    ok(&mut ui, Op::RedoCraft(tp::RedoCraft {}));
    assert_eq!(craft_of(&craft(&mut ui)), craft_of(&marked));
    // A copy takes its source's marks; the editor first holds what the
    // undo and redo told it to.
    e.follow(&mut c).unwrap();
    let copies = e.copy(drop_left);
    e.attach(copies[0], left).unwrap();
    e.sync(&mut c).unwrap();
    assert_eq!(part(&craft(&mut ui), e.id(copies[0])).tank_feeds, vec![-1]);
    e.delete(copies[0]);
    e.sync(&mut c).unwrap();
    // Saved and opened, the marks are there.
    ok(&mut ui, Op::SaveCraft(tp::SaveCraft { name: String::new() }));
    c.new_craft().unwrap();
    let mut e = Editor::new("");
    e.follow(&mut c).unwrap();
    assert_eq!(c.open_craft("Hauler").unwrap().status, cp::Status::Ok as i32);
    e.follow(&mut c).unwrap();
    let opened = craft(&mut ui);
    assert_eq!(opened.parts.iter().map(|p| p.tank_feeds.clone()).collect::<Vec<_>>(), marked.parts.iter().map(|p| p.tank_feeds.clone()).collect::<Vec<_>>());

    // In flight: the drop tanks drain, the core tank waits.
    let v = c.launch_document().unwrap();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    let tanks: Vec<u32> = c.vessels[&v].parts.iter().filter(|p| p.name == "boosterTank").map(|p| p.id).collect();
    let rate = |ui: &TopicProbe, part: u32| ui.tank(v, part, 0).unwrap().amount.unwrap().rate;
    let flow = nova_server::catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows()[0].1;
    assert_eq!(rate(&ui, tanks[0]), 0.0, "the core tank waits");
    for d in &tanks[1..] {
        assert!((rate(&ui, *d) + flow / 2.0).abs() < 1e-9, "each drop tank gives half");
    }
}

/// STAGE-10: a decoupler cuts the joint on its explosive node. The stock
/// TD-12's is its top node.
#[test]
fn a_decoupler_cuts_the_joint_at_its_explosive_node_and_stays_if_that_faces_away_from_the_root() {
    let node = |parent: i32, child: i32| Some(pb::Attachment { parent_node_index: parent, child_node_index: child, ..Default::default() });
    let surface = Some(pb::Attachment {
        parent_node_index: -1,
        child_node_index: -1,
        srf_attach_pos: Some(pb::Vec3 { x: 0.6, y: 0.0, z: 0.0 }),
        srf_attach_normal: Some(pb::Vec3 { x: 1.0, y: 0.0, z: 0.0 }),
    });
    let catalog = stock_catalog();
    let nodes = &catalog.part("Decoupler.1").expect("the TD-12").attach_nodes;
    let (top, bottom) = (nodes.iter().position(|n| n.id == "top").unwrap() as i32, nodes.iter().position(|n| n.id == "bottom").unwrap() as i32);
    // (how the decoupler hangs from the probe, how the tank hangs from the
    // decoupler, which part the staging cuts loose: 1 the decoupler, 2 the tank)
    let cases = [
        ("its top to the root", node(1, top), node(bottom, 0), Some(1)),
        ("upside down", node(1, bottom), node(top, 0), Some(2)),
        ("nothing on its top", node(1, bottom), surface.clone(), None),
    ];
    for (i, (what, decoupler_joint, tank_joint, cut)) in cases.into_iter().enumerate() {
        let mut s = Session::new(&format!("explosive-{i}"), catalog.clone());
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
        s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
        let mut e = Editor::new("Cut");
        let probe = e.pick("probeCoreOcto.v2");
        let decoupler = e.add("Decoupler.1", probe);
        e.place(decoupler, [0.0, -0.3, 0.0], decoupler_joint);
        let tank = e.add("fuelTank", decoupler);
        e.place(tank, [0.0, -1.3, 0.0], tank_joint);
        let engine = e.add("liquidEngine3.v2", tank);
        e.place(engine, [0.0, -2.5, 0.0], node(1, 0));
        let answer = s.command(cp::command::Op::StructureChanged(e.report())).editor.expect("ids");
        e.take_ids(&answer.part_ids).unwrap();
        let ids = answer.part_ids;

        // The editor and the flight have one rule: what leaves with the
        // decoupler's stage is what the staging will cut loose.
        let doc = s.core.world().editor.clone().unwrap();
        let leaves = doc.leaves_with();
        let dropped: Vec<u32> = ids.iter().copied().filter(|id| leaves[id] != -1).collect();
        let expected: Vec<u32> = match cut {
            Some(at) => ids[at..].to_vec(),
            None => vec![],
        };
        assert_eq!(dropped, expected, "{what}: what the document says leaves");

        let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
        frame_at(&mut s, 0.02, 0.0);
        // The decoupler's stage, whichever comes first.
        let before = s.outs.len();
        while !s.core.world().vessels[&v].stages.is_empty() {
            s.command(cp::command::Op::Stage(cp::Stage {}));
        }
        let directives: Vec<cp::Separate> = s.outs[before..]
            .iter()
            .flat_map(|o| &o.control)
            .filter_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Separate(d)) => Some(d.clone()),
                _ => None,
            })
            .collect();
        let world = s.core.world();
        let launched: Vec<u32> = world.vessels[&v].parts.iter().map(|p| p.id).collect();
        let names = |vessel: &Vessel| vessel.parts.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        match cut {
            None => {
                assert_eq!(world.vessels.len(), 1, "{what}: nothing separates");
                assert!(directives.is_empty() && launched.len() == 4);
            }
            Some(at) => {
                assert_eq!(world.vessels.len(), 2, "{what}");
                let piece = world.vessels.values().find(|x| x.id != v).unwrap();
                let all = ["probeCoreOcto.v2", "Decoupler.1", "fuelTank", "liquidEngine3.v2"];
                assert_eq!(names(&world.vessels[&v]), all[..at].to_vec(), "{what}: what stays");
                assert_eq!(names(piece), all[at..].to_vec(), "{what}: what goes");
                // The client is told the joint that was cut, and the push.
                assert_eq!(directives.len(), 1);
                assert_eq!((directives[0].part, directives[0].impulse), (piece.parts[0].id, 1000.0), "{what}");
            }
        }
    }
}

// ---- Previews: delta-v, thrust-to-weight and the power budget ------------

/// The latest EDITOR_CRAFT frame the UI was sent.
#[test]
fn stage29_one_stage_gives_the_rocket_equation_and_its_thrust_to_weight_at_ignition() {
    let mut s = Session::new("dv-one", Catalog::builtin().clone());
    subscribe_craft(&mut s);
    let ids = build(&mut s, "One", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    let doc = s.core.world().editor.clone().unwrap();
    let catalog = s.core.catalog().clone();
    let m0 = doc.loaded_mass(&catalog);
    let dry: f64 = doc.craft_parts().map(|p| p.def.as_ref().unwrap().dry_mass).sum();
    let engine = doc.part(ids[2]).unwrap().engine().unwrap().clone();
    let craft = last_craft(&s);
    let stage = craft.stages.iter().find(|st| st.parts.contains(&ids[2])).expect("the engine's stage");
    let p = stage.preview.clone().expect("a preview");
    let g0 = nova_server::preview::G0;
    let rocket = engine.isp * g0 * (m0 / dry).ln();
    // The rocket equation, to what the cryogens boil off in the burn.
    assert!((p.delta_v - rocket).abs() < 1e-4 * rocket, "{} m/s against {rocket} m/s", p.delta_v);
    assert!((p.twr - engine.max_thrust / (m0 * g0)).abs() < 1e-12, "{}", p.twr);
    assert!((p.start_mass - m0).abs() < 1e-9 && (p.end_mass - dry).abs() < 1e-3, "{p:?}");
    assert!((p.burn_time - (m0 - dry) / engine.max_mass_flow()).abs() < 1e-3 * p.burn_time);
    assert!(craft.preview_problem.is_empty());
}

#[test]
fn stage29_a_staged_craft_gives_per_stage_what_a_burn_of_it_in_flight_gives() {
    // The two-stage fixture: the booster burns its tank, the decoupler
    // drops it, the upper stage burns. The preview's delta-v per stage
    // against the same craft launched and flown through the control
    // channel at full throttle, its delta-v integrated from the server's
    // masses and thrust frame by frame.
    let mut s = Session::new("dv-two", Catalog::builtin().clone());
    subscribe_craft(&mut s);
    let ids = build(
        &mut s,
        "Two",
        &[("probeCore", None), ("cryoTank", Some(0)), ("vacEngine", Some(1)), ("decoupler", Some(2)), ("boosterTank", Some(3)), ("boosterEngine", Some(4))],
    );
    let craft = last_craft(&s);
    let previews: Vec<(Vec<u32>, tp::StagePreview)> =
        craft.stages.iter().filter(|st| !st.parts.is_empty()).map(|st| (st.parts.clone(), st.preview.clone().unwrap_or_default())).collect();
    assert!(previews.len() >= 2, "{previews:?}");
    let burning: Vec<&(Vec<u32>, tp::StagePreview)> = previews.iter().filter(|p| p.1.delta_v > 0.0).collect();
    assert_eq!(burning.len(), 2, "the booster's stage and the upper stage burn: {previews:?}");
    for (parts, p) in &previews {
        if p.delta_v == 0.0 {
            assert_eq!((p.twr, p.burn_time), (0.0, 0.0), "a stage that burns nothing shows zero: {parts:?}");
        }
    }

    // Fly it.
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    let mut ut = 0.02;
    frame_at(&mut s, ut, 1.0);
    let dt = 0.25;
    for (_, p) in &previews {
        s.command(cp::command::Op::Stage(cp::Stage {}));
        let start = ut;
        let mut dv = 0.0;
        while ut < start + p.burn_time + 1.0 {
            let w = s.core.world();
            let vessel = &w.vessels[&v];
            let (f, m0, rate) = (vessel.parts.iter().map(|q| q.thrust()).sum::<f64>(), vessel.mass(ut, w.kerbal_mass_kg), -vessel.parts.iter().map(|q| q.mass(ut, w.kerbal_mass_kg).rate).sum::<f64>());
            let next = (ut + dt).min(start + p.burn_time);
            let step = if next > ut { next - ut } else { dt };
            let next = ut + step;
            frame_at(&mut s, next, 1.0);
            let m1 = s.core.world().vessels[&v].mass(next, s.core.world().kerbal_mass_kg);
            if f > 0.0 {
                dv += if rate > 0.0 && m0 > m1 { f / rate * (m0 / m1).ln() } else { f / m0 * step };
            }
            ut = next;
            if ut >= start + p.burn_time {
                break;
            }
        }
        // Within the frame's resolution: an event inside a frame is taken
        // at the frame's start.
        assert!((dv - p.delta_v).abs() <= 2e-3 * p.delta_v.max(1.0), "flown {dv} m/s against the preview's {} m/s", p.delta_v);
    }
    let _ = ids;
}

#[test]
fn pow28_the_editor_budget_is_every_parts_rated_figures_and_it_is_on_the_frame() {
    // Shipped parts: an OKTO (5 W of avionics, 360 kJ; its 1000 W test load
    // is not counted), a fixed panel (90 W), an RTG at its 125 W when new,
    // a spotlight (50 W), a Z-100 (900 kJ).
    let mut s = Session::new("budget", common::shipped_catalog());
    subscribe_craft(&mut s);
    let ids = build(
        &mut s,
        "Budget",
        &[("probeCoreOcto.v2", None), ("solarPanels5", Some(0)), ("rtg", Some(0)), ("spotLight1.v2", Some(0)), ("batteryPack", Some(0))],
    );
    let craft = last_craft(&s);
    let budget = craft.power_budget.expect("a budget");
    // The OKTO's wheel draws 15 W to recharge (rated, not simulated yet).
    assert_eq!((budget.generation, budget.consumption, budget.storage), (90.0 + 125.0, 5.0 + 15.0 + 50.0, 360_000.0 + 900_000.0));
    let part = |id: u32| craft.parts.iter().find(|p| p.id == id).unwrap();
    let kinds = |id: u32| part(id).rated_power.iter().map(|r| (r.kind, r.watts)).collect::<Vec<_>>();
    use tp::PowerDeviceKind as K;
    assert_eq!(kinds(ids[0]), vec![(K::Load as i32, -5.0), (K::ReactionWheel as i32, -15.0)]);
    assert_eq!(kinds(ids[2]), vec![(K::Rtg as i32, 125.0)]);
    assert_eq!(part(ids[4]).battery_capacity, 900_000.0);
}

#[test]
fn therm9_the_editor_budget_is_the_rated_heat_against_what_can_take_it() {
    let mut s = Session::new("thermal-budget", common::shipped_catalog());
    subscribe_craft(&mut s);
    let ids = build(&mut s, "Kettle", &[("probeCoreOcto.v2", None), ("FuelCell", Some(0)), ("radPanelLg", Some(0)), ("fuelTank", Some(0))]);
    // The tank is empty until something loads it: no coolant.
    let budget = last_craft(&s).thermal_budget.expect("a budget");
    assert_eq!(budget, tp::ThermalBudget { made: 1667.0, rejected_vacuum: 1000.0, rejected_sunlit: 1000.0, coolant_j: 0.0, evaporators: 0.0 });
    s.ui(loadout(vec![ids[3]], vec![loadout_tank("Ammonia", 100.0, 0, 100.0)]));
    let budget = last_craft(&s).thermal_budget.expect("a budget");
    assert!((budget.coolant_j - 11_280_000.0).abs() < 1e-3, "{budget:?}");
    assert_eq!((budget.made, budget.rejected_vacuum), (1667.0, 1000.0));
    // Only what it is launched with counts.
    s.ui(loadout(vec![ids[3]], vec![loadout_tank("Ammonia", 100.0, 0, 25.0)]));
    assert!((last_craft(&s).thermal_budget.unwrap().coolant_j - 11_280_000.0 / 4.0).abs() < 1e-3);
}

#[test]
fn therm9_the_budgets_radiators_are_those_of_a_flight() {
    use nova_server::thermal;
    // A panel and a flat radiator on one face, a folding radiator and an
    // evaporator, with KSP's word on which way the first two look.
    let mut c = common::shipped_catalog();
    assert!(c.set_solar_geometry("solarPanels5", [1.0, 0.0, 0.0], 0.0));
    let mut flat = nova_server::catalog::PartDef::clone(c.part("radPanelLg").unwrap());
    flat.radiator.as_mut().unwrap().normal = Some([1.0, 0.0, 0.0]);
    c.insert_part_for_test(std::sync::Arc::new(flat));
    let mut s = Session::new("thermal-budget-sun", c.clone());
    subscribe_craft(&mut s);
    build(&mut s, "Radiant", &[("probeCoreOcto.v2", None), ("solarPanels5", Some(0)), ("radPanelLg", Some(0)), ("foldingRadSmall", Some(0)), ("NovaEvaporator", Some(0)), ("rtg", Some(0))]);
    let budget = last_craft(&s).thermal_budget.expect("a budget");

    // The same craft in flight, everything out, in Kerbin's sunlight.
    let mut w = nova_server::world::World::new("budget");
    let kinematics = nova_server::world::Kinematics {
        body: 1,
        position: [700_000.0, 0.0, 0.0],
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: nova_server::world::Situation::Orbiting,
    };
    let craft = s.doc().to_craft(&c).unwrap();
    let v = w.launch_craft(&c, &craft, kinematics).unwrap();
    let vessel = w.vessels.get_mut(&v).unwrap();
    for p in vessel.parts.iter_mut().filter(|p| p.deploy.is_some()) {
        p.deploy = Some(nova_server::world::Deploy::extended(0.0));
    }
    let shares = thermal::layout(vessel, 1.0);
    let (mut lit, mut dark, mut boiled) = (0.0, 0.0, 0.0);
    for p in &vessel.parts {
        let d = p.def().unwrap();
        if let Some(r) = &d.radiator {
            let x = thermal::radiator_ratings(r, shares.radiator(p.id), 0.0);
            (lit, dark) = (lit + x.0, dark + x.1);
        }
        boiled += d.evaporator.map_or(0.0, |e| e.cooling_w);
    }
    assert!(lit < dark - 100.0, "the sun costs the flat one something: {lit} of {dark}");
    assert_eq!((budget.rejected_sunlit, budget.rejected_vacuum, budget.evaporators), (lit, dark, boiled));
    // An RTG puts on the bus what it cannot shed by itself.
    let rtg = c.part("rtg").unwrap();
    let h = rtg.rtg_heat.as_ref().unwrap();
    assert!((budget.made - (h.waste_w(rtg.generator_watts) - h.vacuum_rejection_w)).abs() < 1e-9 && budget.made > 0.0, "{budget:?}");
}

#[test]
fn stage29_what_a_preview_of_a_large_craft_costs() {
    // Thirty stages of decoupler, tank and engine under a probe core: 91
    // parts and 60 stages, recomputed once per change of the document.
    let mut s = Session::new("dv-large", Catalog::builtin().clone());
    let mut parts: Vec<(&str, Option<usize>)> = vec![("probeCore", None)];
    for k in 0..30 {
        let parent = if k == 0 { 0 } else { parts.len() - 1 };
        parts.push(("decoupler", Some(parent)));
        parts.push(("boosterTank", Some(parts.len() - 1)));
        parts.push(("boosterEngine", Some(parts.len() - 1)));
    }
    build(&mut s, "Large", &parts);
    let doc = s.core.world().editor.clone().unwrap();
    let catalog = s.core.catalog().clone();
    let wall = std::time::Instant::now();
    let p = nova_server::preview::Preview::of(&doc, &catalog);
    let took = wall.elapsed();
    let burning = p.stages.iter().filter(|x| x.delta_v > 0.0).count();
    eprintln!("preview of {} parts, {} stages ({burning} burning): {took:?}", doc.craft_parts().count(), p.stages.len());
    assert!(p.problem.is_none() && burning >= 1, "{:?}", p.problem);
    assert_eq!(nova_server::preview::Preview::of(&doc, &catalog), p, "deterministic");
}

#[test]
fn eng22_the_catalogue_says_what_an_engine_is_before_it_is_placed() {
    let mut s = Session::new("catalog-parts", common::shipped_catalog());
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 9, topic: Some(tp::TopicRef { kind: TopicKind::Catalog as i32, id: 0 }) }));
    let catalog = s
        .outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter())
        .flat_map(|(_, m)| &m.events)
        .find_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::Catalog(c)) => Some(c.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("the catalogue");
    let lvt45 = catalog.parts.iter().find(|p| p.name == "liquidEngine2.v2").expect("the LV-T45");
    let e = lvt45.engine.clone().expect("an engine");
    assert_eq!((e.class.as_str(), e.max_thrust, e.isp, e.gimbal_range, e.solid_motor), ("booster", 215_000.0, 315.0, 3.0, false));
    let shares: Vec<(String, f64)> = e.propellants.iter().map(|p| (p.resource.clone(), p.fraction)).collect();
    assert_eq!(shares, vec![("RP-1".to_string(), 0.4), ("Liquid Oxygen".to_string(), 0.6)]);
    assert_eq!(lvt45.dry_mass, 1500.0);
    // Every part the server simulates is there, and only those.
    assert_eq!(catalog.parts.len(), s.core.catalog().parts().count());
}

// ---- The editor's toolbar (protocol 13) ------------------------------------

fn action(kind: tp::EditorActionKind, arg: u32) -> Op {
    Op::EditorAction(tp::EditorAction { kind: kind as i32, arg, part: String::new() })
}

fn pick(part: &str) -> Op {
    Op::EditorAction(tp::EditorAction { kind: tp::EditorActionKind::PickPart as i32, arg: 0, part: part.into() })
}

/// What KSP was told to do since `from`, as (kind, arg, part).
fn told_parts(c: &mut ScriptedClient, from: usize) -> Vec<(i32, u32, String)> {
    c.catch_up().unwrap();
    c.editor_actions[from..].iter().map(|a| (a.kind, a.arg, a.part.clone())).collect()
}

/// What KSP was told to do since `from`, as (kind, arg).
fn told(c: &mut ScriptedClient, from: usize) -> Vec<(i32, u32)> {
    c.catch_up().unwrap();
    c.editor_actions[from..].iter().map(|a| (a.kind, a.arg)).collect()
}

#[test]
fn an_editor_action_in_the_editor_is_passed_on_to_ksp_once_as_it_was_sent() {
    use tp::EditorActionKind as K;
    let (_server, mut c, mut ui) = in_the_editor();
    let sent = [
        (K::Tool, tp::EditorTool::Offset as u32),
        (K::Tool, tp::EditorTool::Rotate as u32),
        (K::Tool, tp::EditorTool::Root as u32),
        (K::Tool, tp::EditorTool::Place as u32),
        (K::Symmetry, 0),
        (K::Symmetry, 1),
        (K::SymmetryMethod, 0),
        (K::AngleSnap, 0),
        (K::CoordinateSpace, 0),
        (K::Exit, 0),
    ];
    for (kind, arg) in sent {
        ok(&mut ui, action(kind, arg));
    }
    // The same kinds and arguments, in the same order, each once: the
    // control channel's kinds are the topic channel's numbers.
    let expected: Vec<(i32, u32)> = sent.iter().map(|(k, a)| (*k as i32, *a)).collect();
    assert_eq!(told(&mut c, 0), expected);
    assert_eq!(cp::EditorActionKind::Exit as i32, K::Exit as i32);
    assert_eq!(cp::EditorActionKind::Launch as i32, K::Launch as i32);
    // Nothing of the document changed: a tool is not a step of history.
    let doc = craft(&mut ui);
    assert_eq!((doc.undo_steps, doc.redo_steps, doc.parts.len()), (0, 0, 0));
}

#[test]
fn a_pick_names_a_catalogue_part_and_reaches_ksp() {
    use tp::EditorActionKind as K;
    let (_server, mut c, mut ui) = in_the_editor();
    ok(&mut ui, pick("vacEngine"));
    // Passed on as it was sent: the part's KSP name, and no argument.
    assert_eq!(told_parts(&mut c, 0), vec![(K::PickPart as i32, 0, "vacEngine".to_string())]);
    assert_eq!(cp::EditorActionKind::PickPart as i32, K::PickPart as i32);
    // A pick does not touch the document: a part enters it when stock's
    // editor attaches it and the structure report says so.
    let doc = craft(&mut ui);
    assert_eq!((doc.undo_steps, doc.redo_steps, doc.parts.len()), (0, 0, 0));
}

#[test]
fn a_pick_of_a_part_not_in_the_catalogue_is_refused() {
    let (_server, mut c, mut ui) = in_the_editor();
    let (result, _) = ui.command(pick("noSuchPart")).unwrap();
    assert_eq!(result.status, tp::CommandStatus::InvalidArgument as i32, "{}", result.message);
    assert!(result.message.contains("noSuchPart"), "{}", result.message);
    // A pick that names nothing.
    let (result, _) = ui.command(pick("")).unwrap();
    assert_eq!(result.status, tp::CommandStatus::InvalidArgument as i32, "{}", result.message);
    assert!(!result.message.is_empty());
    assert_eq!(told_parts(&mut c, 0), vec![]);
}

#[test]
fn a_pick_of_a_part_ksp_has_but_nova_does_not_simulate_names_it_by_title() {
    // The slice's seven stock parts' configs, and the definitions of all
    // but the LV-T45: KSP has a title for it, Nova has no design.
    let name = "liquidEngine2.v2";
    let definitions = common::copy_dir(&common::slice_definitions(), "pick-title");
    std::fs::remove_file(definitions.join(format!("Parts/Stock/{name}.toml"))).unwrap();
    let catalog = Catalog::from_dirs(Some(&common::stock_shaped_gamedata()), &[definitions, common::extracted_definitions()]);
    assert!(catalog.part(name).is_none());
    let title = catalog.title_of(name);
    assert_ne!(title, name);
    let mut s = Session::new("pick-title", catalog);
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    let result = s.ui_result(pick(name));
    assert_eq!(result.status, tp::CommandStatus::InvalidArgument as i32, "{}", result.message);
    assert!(result.message.contains(&title), "{}", result.message);
    assert!(!result.message.contains(name), "{}", result.message);
}

#[test]
fn pick_and_discard_are_refused_outside_the_editor_and_without_ksp() {
    use tp::EditorActionKind as K;
    let (_server, mut c, mut ui) = in_the_editor();
    c.request_scene(cp::Scene::SpaceCenter).unwrap();
    assert_eq!(c.scene, cp::Scene::SpaceCenter);
    for op in [pick("vacEngine"), action(K::DiscardHeld, 0)] {
        let (result, _) = ui.command(op).unwrap();
        assert_eq!(result.status, tp::CommandStatus::Unavailable as i32);
        assert_eq!(result.message, "the game is not in the editor");
    }
    assert_eq!(told_parts(&mut c, 0), vec![]);

    // In the editor, with KSP gone.
    let mut s = Session::new("pick-no-ksp", stock_catalog());
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.feed(Input::ControlClosed(KSP));
    for op in [pick("liquidEngine2.v2"), action(K::DiscardHeld, 0)] {
        let sent = s.outs.len();
        let result = s.ui_result(op);
        assert_eq!(result.status, tp::CommandStatus::Unavailable as i32);
        assert_eq!(result.message, "KSP is not connected");
        assert!(s.outs[sent..].iter().all(|o| o.control.is_empty()), "nothing is sent to a client that is not there");
    }
}

#[test]
fn discard_reaches_ksp_with_no_part() {
    use tp::EditorActionKind as K;
    let (_server, mut c, mut ui) = in_the_editor();
    // A stray part name on a throw-away is not passed on.
    ok(&mut ui, Op::EditorAction(tp::EditorAction { kind: K::DiscardHeld as i32, arg: 7, part: "vacEngine".into() }));
    assert_eq!(told_parts(&mut c, 0), vec![(K::DiscardHeld as i32, 0, String::new())]);
    assert_eq!(cp::EditorActionKind::DiscardHeld as i32, K::DiscardHeld as i32);
}

#[test]
fn launch_from_the_toolbar_is_refused_with_the_reason_while_the_craft_cannot_be_launched() {
    use tp::EditorActionKind as K;
    let (_server, mut c, mut ui) = in_the_editor();
    // An empty editor has nothing to launch: refused, said, not passed on.
    let (result, _) = ui.command(action(K::Launch, 0)).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Refused as i32);
    assert!(result.message.starts_with("the craft cannot be launched"), "{}", result.message);
    no_ids(&result.message);
    assert_eq!(told(&mut c, 0), vec![]);
    // A craft that can be: passed on, and KSP's launch is what launches it.
    let mut e = Editor::new("Toolbar");
    build_two_stage(&mut e, &mut c);
    assert!(craft(&mut ui).launchable);
    ok(&mut ui, action(K::Launch, 0));
    assert_eq!(told(&mut c, 0), vec![(K::Launch as i32, 0)]);
    assert_eq!(c.scene, cp::Scene::Editor, "the server does not launch by itself");
}

#[test]
fn an_editor_action_that_is_not_one_or_comes_outside_the_editor_is_refused_and_nothing_is_sent() {
    use tp::EditorActionKind as K;
    let (_server, mut c, mut ui) = in_the_editor();
    for op in [
        Op::EditorAction(tp::EditorAction { kind: K::Unspecified as i32, arg: 0, part: String::new() }),
        Op::EditorAction(tp::EditorAction { kind: 99, arg: 0, part: String::new() }),
        Op::EditorAction(tp::EditorAction { kind: -1, arg: 0, part: String::new() }),
        action(K::Tool, 4),
        action(K::Tool, u32::MAX),
        action(K::Symmetry, 2),
    ] {
        let (result, _) = ui.command(op).unwrap();
        assert_eq!(result.status, tp::CommandStatus::InvalidArgument as i32, "{}", result.message);
        assert!(!result.message.is_empty());
    }
    assert_eq!(told(&mut c, 0), vec![]);

    // At the space centre there is no editor to act on.
    c.request_scene(cp::Scene::SpaceCenter).unwrap();
    assert_eq!(c.scene, cp::Scene::SpaceCenter);
    for kind in [K::Tool, K::Symmetry, K::Launch, K::Exit] {
        let (result, _) = ui.command(action(kind, 0)).unwrap();
        assert_eq!(result.status, tp::CommandStatus::Unavailable as i32);
        assert_eq!(result.message, "the game is not in the editor");
    }
    assert_eq!(told(&mut c, 0), vec![]);
}

// ---- The editor's aerodynamics: EDITOR_AERO (AERO-19) -----------------------

fn subscribe_aero(s: &mut Session) {
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 88, topic: Some(tp::TopicRef { kind: TopicKind::EditorAero as i32, id: 0 }) }));
}

/// The EDITOR_AERO frames in `outs`, in the order they were sent.
fn aero_frames(outs: &[nova_server::core::Output]) -> Vec<tp::EditorAero> {
    outs.iter()
        .flat_map(|o| &o.topics)
        .flat_map(|(_, m)| &m.events)
        .filter_map(|e| match &e.kind {
            Some(Ev::Data(tp::TopicData { payload: Some(tp::topic_data::Payload::EditorAero(a)), .. })) => Some(a.clone()),
            _ => None,
        })
        .collect()
}

fn last_aero(s: &Session) -> tp::EditorAero {
    aero_frames(&s.outs).pop().expect("an EDITOR_AERO frame")
}

fn condition(mach: f64, altitude_m: f64, alpha_deg: f64) -> Op {
    Op::SetAeroCondition(tp::SetAeroCondition { condition: Some(tp::AeroCondition { mach, altitude_m, alpha_deg }) })
}

/// AERO-19, plan Decision 13: the analysis is of the document's revision
/// and is sent when that changes; never twice for the same revision and
/// condition (not for a save, which changes only `unsaved`, nor for a
/// report that restates the document).
#[test]
fn editor_aero_follows_the_document_revision() {
    let (mut s, mut e) = editing("aero-revision");
    subscribe_craft(&mut s);
    subscribe_aero(&mut s);
    let empty = last_aero(&s);
    assert_eq!(empty.revision, s.doc().revision);
    assert_eq!(empty.problem, "the craft has no parts");
    assert_eq!(empty.condition, Some(tp::AeroCondition { mach: 0.5, altitude_m: 1000.0, alpha_deg: 5.0 }), "the default condition");

    let probe = e.pick("probeCore");
    s.report(&mut e);
    let one = last_aero(&s);
    assert_eq!(one.revision, s.doc().revision);
    assert!(one.revision > empty.revision);
    assert_eq!(one.problem, "");
    assert!(one.drag_n > 0.0, "a probe core alone has drag: {one:?}");
    e.add("boosterTank", probe);
    s.report(&mut e);
    let two = last_aero(&s);
    assert_eq!(two.revision, s.doc().revision);
    assert!(two.revision > one.revision);
    assert!(two.drag_n != one.drag_n);

    let sent = aero_frames(&s.outs).len();
    s.report(&mut e);
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "Aero".into() }));
    assert!(last_craft(&s).saved_file == "Aero", "the save was shown on EDITOR_CRAFT");
    assert_eq!(aero_frames(&s.outs).len(), sent, "nothing about the analysis changed");

    let frames = aero_frames(&s.outs);
    let keys: BTreeSet<(u64, String)> = frames.iter().map(|a| (a.revision, format!("{:?}", a.condition))).collect();
    assert_eq!(keys.len(), frames.len(), "never two frames for one revision and condition");
}

/// AERO-19: `SetAeroCondition` works the analysis out again at the new
/// condition, its frame before its result; a condition outside the
/// analysis's range is refused with a message for the player, and
/// changes nothing.
#[test]
fn set_aero_condition_recomputes_and_refuses_nonsense() {
    let (mut s, mut e) = editing("aero-condition");
    let probe = e.pick("probeCore");
    e.add("boosterTank", probe);
    s.report(&mut e);
    subscribe_aero(&mut s);
    let before = last_aero(&s);
    let sent = aero_frames(&s.outs).len();
    let invalid = tp::CommandStatus::InvalidArgument as i32;
    for (op, message) in [
        (condition(30.0, 1000.0, 5.0), "Mach 30 is outside 0 to 25"),
        (condition(-0.1, 1000.0, 5.0), "Mach -0.1 is outside 0 to 25"),
        (condition(f64::NAN, 1000.0, 5.0), "Mach NaN is outside 0 to 25"),
        (condition(0.9, -1.0, 5.0), "-1 m is outside the atmosphere of Kerbin, 0 to 70000 m"),
        (condition(0.9, 80_000.0, 5.0), "80000 m is outside the atmosphere of Kerbin, 0 to 70000 m"),
        (condition(0.9, 1000.0, 95.0), "an angle of attack of 95° is outside −90° to 90°"),
        (condition(0.9, 1000.0, f64::INFINITY), "an angle of attack of inf° is outside −90° to 90°"),
        (Op::SetAeroCondition(tp::SetAeroCondition { condition: None }), "the command gives no condition"),
    ] {
        let r = s.ui_result(op);
        assert_eq!((r.status, r.message.as_str()), (invalid, message));
    }
    assert_eq!(aero_frames(&s.outs).len(), sent, "a refusal changes nothing");

    let id = s.next;
    s.ui(condition(0.9, 1000.0, 5.0));
    let events: Vec<&tp::ServerEvent> = s.outs.last().unwrap().topics.iter().flat_map(|(_, m)| &m.events).collect();
    let frame = events.iter().position(|e| matches!(&e.kind, Some(Ev::Data(tp::TopicData { payload: Some(tp::topic_data::Payload::EditorAero(_)), .. }))));
    let result = events.iter().position(|e| matches!(&e.kind, Some(Ev::Result(r)) if r.id == id));
    assert!(frame.is_some() && frame < result, "the frame precedes the result");
    let at = last_aero(&s);
    assert_eq!(at.condition.unwrap().mach, 0.9);
    assert_eq!(at.revision, before.revision);
    assert!(at.drag_n > before.drag_n, "faster, more drag: {} against {}", at.drag_n, before.drag_n);

    let sent = aero_frames(&s.outs).len();
    s.ui(condition(0.9, 1000.0, 5.0));
    assert_eq!(aero_frames(&s.outs).len(), sent, "the same condition again sends nothing");

    // Mach 0: still air, finite figures (no force, no NaN).
    s.ui(condition(0.0, 1000.0, 5.0));
    let still = last_aero(&s);
    assert_eq!(still.condition.unwrap().mach, 0.0);
    assert_eq!(still.problem, "");
    let d = still.derivatives.unwrap();
    let mut numbers = vec![still.lift_n, still.drag_n, still.lift_over_drag, still.stall_angle_deg, still.trim_alpha_deg];
    numbers.extend(still.drag_area.iter().flat_map(|p| [p.mach, p.drag_area_m2]));
    numbers.extend(still.margins.iter().flat_map(|m| [m.com_start_m, m.com_end_m, m.cop_m, m.margin_start, m.margin_end]));
    numbers.extend(still.modes.iter().flat_map(|m| [m.real, m.imag]));
    numbers.extend([d.cl_alpha, d.cd_alpha, d.cm_alpha, d.cy_beta, d.croll_beta, d.cn_beta, d.cm_q, d.croll_p, d.cn_r, d.cz_q, d.cy_p, d.cn_p, d.cy_r, d.croll_r, d.cl_mach, d.cd_mach, d.cm_mach]);
    assert!(numbers.iter().all(|x| x.is_finite()), "{still:?}");
    assert_eq!((still.lift_n, still.drag_n), (0.0, 0.0), "no speed, no force");
}

/// Review Focus 1, AERO-3: a part with no shape is left out of the body
/// and named; the rest has its figures. A craft with no part with a shape
/// has none, and says so.
#[test]
fn editor_aero_names_parts_without_a_shape() {
    let mut catalog = Catalog::builtin().clone();
    let mut rtg = nova_server::catalog::PartDef::clone(catalog.part("rtg").unwrap());
    rtg.shapes.clear();
    catalog.insert_part_for_test(std::sync::Arc::new(rtg));
    let (mut s, mut e) = common::session::editing_with("aero-unshaped", catalog.clone());
    let probe = e.pick("probeCore");
    let tank = e.add("boosterTank", probe);
    let rtg = e.add("rtg", tank);
    s.report(&mut e);
    subscribe_aero(&mut s);
    let a = last_aero(&s);
    assert_eq!(a.problem, "");
    assert_eq!(a.unshaped_parts, vec![e.id(rtg)]);
    assert!(a.drag_n > 0.0 && !a.area.is_empty() && !a.margins.is_empty(), "{a:?}");

    let (mut s, mut e) = common::session::editing_with("aero-no-shape", catalog);
    e.pick("rtg");
    s.report(&mut e);
    subscribe_aero(&mut s);
    let a = last_aero(&s);
    assert_eq!(a.problem, "no part of the craft has a shape");
    assert_eq!((a.drag_n, a.margins.len()), (0.0, 0));
}

/// AERO-14, AERO-19: a rocket with a nose cone, ballast forward and four
/// fins round its tail is statically stable in pitch and in yaw: its
/// centre of pressure is well behind its centre of mass (a margin of at
/// least 5 % of its length) at every stage, as it fires and as it burns
/// out, and a turn away from the airflow in pitch or yaw makes a moment
/// turning it back.
#[test]
fn a_finned_rocket_is_stable_in_the_editor() {
    let mut s = Session::new("aero-dart", common::session::dart_catalog());
    common::session::build_dart(&mut s);
    subscribe_aero(&mut s);
    let a = last_aero(&s);
    assert_eq!(a.problem, "");
    assert!(!a.margins.is_empty());
    for m in &a.margins {
        assert!(m.margin_start > 0.05 && m.margin_end > 0.05, "stage {}: {m:?}", m.stage);
        assert!(m.cop_m > m.com_start_m && m.cop_m > m.com_end_m, "stage {}: {m:?}", m.stage);
    }
    let d = a.derivatives.unwrap();
    assert!(d.cm_alpha < 0.0 && d.cn_beta > 0.0, "stable in pitch and yaw: {d:?}");
    let stages: Vec<u32> = s.doc().stages.iter().map(|x| x.id).collect();
    assert_eq!(a.margins.iter().map(|m| m.stage).collect::<Vec<_>>(), stages, "a margin per stage, in firing order");
}

/// AERO-15: the lift and drag the editor shows are what the launched
/// vessel's own model gives in flight at the same condition, air and
/// centre of mass.
#[test]
fn the_editor_and_flight_see_the_same_aerodynamics() {
    let mut s = Session::new("aero-same", common::session::dart_catalog());
    common::session::build_dart(&mut s);
    subscribe_aero(&mut s);
    let a = last_aero(&s);
    assert_eq!(a.problem, "");
    let c = a.condition.unwrap();
    let stages = nova_server::preview::stage_masses(&s.doc(), s.core.catalog()).unwrap();
    let (mut sum, mut mass) = ([0.0; 3], 0.0);
    for p in &stages[0].start {
        for (s, x) in sum.iter_mut().zip(p.position) {
            *s += x * p.mass_kg;
        }
        mass += p.mass_kg;
    }
    let com = sum.map(|x| x / mass);

    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    let ut = s.core.world().ut;
    frame_at(&mut s, ut, 0.0);
    let (model, _) = s.core.aero_models().get(v).expect("the launched vessel's model");
    let site = s.core.catalog().site("LaunchPad").unwrap().body;
    let body = s.core.bodies().bodies().iter().find(|b| b.id.0 == site).unwrap();
    let air = nova_server::aero::air(body.atmosphere.as_ref(), c.altitude_m);

    // The analysis's axes (nova_aero::stability): x the main axis, z down
    // (the root's +Z made square to x), the flow at α in the x–z plane.
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |a: [f64; 3]| a.map(|x| x / dot(a, a).sqrt());
    let x = unit(model.axis);
    let z = unit([-x[0] * x[2], -x[1] * x[2], 1.0 - x[2] * x[2]]);
    let alpha = c.alpha_deg.to_radians();
    let along = [0, 1, 2].map(|i| x[i] * alpha.cos() + z[i] * alpha.sin());
    let lift_dir = [0, 1, 2].map(|i| x[i] * alpha.sin() - z[i] * alpha.cos());
    let speed = c.mach * air.speed_of_sound_m_s;
    let (f, _) = nova_aero::eval::evaluate(
        model,
        &air,
        along.map(|a| a * speed),
        [0.0; 3],
        com,
        &Default::default(),
        &Default::default(),
        &mut Default::default(),
        true,
    );
    let (lift, drag) = (dot(f, lift_dir), -dot(f, along));
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs());
    assert!(drag > 0.0 && lift != 0.0, "lift {lift}, drag {drag}");
    assert!(close(a.lift_n, lift), "lift: editor {} flight {lift}", a.lift_n);
    assert!(close(a.drag_n, drag), "drag: editor {} flight {drag}", a.drag_n);
}

/// STAGE-29: the previews are of the document open now. Two craft files
/// opened one after the other both start at revision 1; the second's
/// delta-v is its own, not the first's.
#[test]
fn an_opened_craft_has_its_own_preview_whatever_its_revision() {
    let mut s = Session::new("preview-open", Catalog::builtin().clone());
    subscribe_craft(&mut s);
    build(&mut s, "A", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "A".into() }));
    build(&mut s, "B", &[("probeCore", None), ("cryoTank", Some(0)), ("vacEngine", Some(1))]);
    s.ui(Op::SaveCraft(tp::SaveCraft { name: "B".into() }));
    let delta_v = |s: &Session| -> Vec<f64> { last_craft(s).stages.iter().map(|st| st.preview.unwrap_or_default().delta_v).collect() };
    let own = |s: &Session| -> Vec<f64> { nova_server::preview::Preview::of(&s.doc(), s.core.catalog()).stages.iter().map(|st| st.delta_v).collect() };

    s.ui(Op::OpenCraft(tp::OpenCraft { name: "A".into() }));
    assert_eq!(s.doc().revision, 1);
    let a = delta_v(&s);
    assert_eq!(a, own(&s));
    s.ui(Op::OpenCraft(tp::OpenCraft { name: "B".into() }));
    assert_eq!(s.doc().revision, 1);
    let b = delta_v(&s);
    assert_eq!(b, own(&s), "B's preview, not A's");
    assert!(a != b && b.iter().all(|dv| *dv > 0.0), "A {a:?}, B {b:?}");
}

// ---- Seat titles (CREW-13) ----------------------------------

/// A Mk1-3 command pod on its own in the editor, on the shipped
/// definitions: seats at Flight Controls, an Engineering Console and a
/// plain seat.
fn a_pod_in_the_editor(name: &str) -> (Session, u32) {
    let mut s = Session::new(name, common::shipped_catalog());
    let ids = build(&mut s, "Pod", &[("mk1-3pod", None)]);
    subscribe_craft(&mut s);
    (s, ids[0])
}

fn seat_titles(s: &Session, part: u32) -> Vec<String> {
    last_craft(s).parts.iter().find(|p| p.id == part).expect("the pod").seat_titles.clone()
}

fn title(part: u32, seat: u32, title: &str) -> Op {
    Op::SetSeatTitle(tp::SetSeatTitle { part, seat, title: title.into() })
}

#[test]
fn a_new_pods_seats_are_titled_from_their_consoles() {
    let (s, pod) = a_pod_in_the_editor("seat-defaults");
    assert_eq!(seat_titles(&s, pod), vec!["Pilot", "Engineer", ""], "CREW-13: Flight Controls Pilot, Engineering Console Engineer, a plain seat untitled");
    assert_eq!(s.doc().part(pod).unwrap().config.seat_titles, vec!["Pilot", "Engineer", ""]);
}

#[test]
fn set_seat_title_is_undoable_and_saved() {
    let (mut s, pod) = a_pod_in_the_editor("seat-history");
    s.ui(title(pod, 2, "  Commander "));
    assert_eq!(seat_titles(&s, pod), vec!["Pilot", "Engineer", "Commander"], "trimmed");
    assert_eq!(last_craft(&s).undo_steps, 2, "one step of history");
    assert_eq!(s.status(cp::command::Op::Undo(cp::Undo {})), cp::Status::Ok);
    assert_eq!(s.doc().part(pod).unwrap().config.seat_titles, vec!["Pilot", "Engineer", ""]);
    assert_eq!(s.status(cp::command::Op::Redo(cp::Redo {})), cp::Status::Ok);
    assert_eq!(s.doc().part(pod).unwrap().config.seat_titles, vec!["Pilot", "Engineer", "Commander"]);
    // Saved, a new craft, opened again: the title is the file's.
    assert_eq!(s.status(cp::command::Op::SaveCraft(cp::SaveCraft { name: "Titled".into() })), cp::Status::Ok);
    assert_eq!(s.status(cp::command::Op::NewCraft(cp::NewCraft {})), cp::Status::Ok);
    assert!(s.doc().parts.is_empty());
    assert_eq!(s.status(cp::command::Op::OpenCraft(cp::OpenCraft { name: "Titled".into() })), cp::Status::Ok);
    let doc = s.doc();
    assert_eq!(doc.parts.len(), 1);
    assert_eq!(doc.parts[0].config.seat_titles, vec!["Pilot", "Engineer", "Commander"]);
    assert_eq!(last_craft(&s).parts[0].seat_titles, vec!["Pilot", "Engineer", "Commander"]);
}

#[test]
fn passenger_clears_the_title() {
    let (mut s, pod) = a_pod_in_the_editor("seat-passenger");
    s.ui(title(pod, 0, "pAsSeNgEr"));
    assert_eq!(seat_titles(&s, pod), vec!["", "Engineer", ""], "Passenger, in any case, is untitled");
    s.ui(title(pod, 1, "   "));
    assert_eq!(seat_titles(&s, pod), vec!["", "", ""], "so is a blank title");
    // At most 64 characters.
    s.ui(title(pod, 2, &"x".repeat(64)));
    let long = s.ui_result(title(pod, 2, &"x".repeat(65)));
    assert_eq!(long.status, tp::CommandStatus::InvalidArgument as i32);
    assert_eq!(seat_titles(&s, pod)[2], "x".repeat(64), "a refused title changes nothing");
}

#[test]
fn seat_title_out_of_range_is_invalid_argument() {
    let (mut s, pod) = a_pod_in_the_editor("seat-range");
    let before = s.doc();
    let out = s.ui_result(title(pod, 3, "Pilot"));
    assert_eq!(out.status, tp::CommandStatus::InvalidArgument as i32, "{}", out.message);
    let unknown = s.ui_result(title(pod + 100, 0, "Pilot"));
    assert_eq!(unknown.status, tp::CommandStatus::UnknownTarget as i32);
    assert_eq!(s.doc(), before, "nothing changed");
    // A part with no seats is refused, named by its title.
    let mut s = Session::new("seat-none", Catalog::builtin().clone());
    let ids = build(&mut s, "Probe", &[("probeCore", None)]);
    let refused = s.ui_result(title(ids[0], 0, "Pilot"));
    assert_eq!(refused.status, tp::CommandStatus::Refused as i32);
    no_ids(&refused.message);
}

#[test]
fn titles_go_to_flight() {
    let (mut s, pod) = a_pod_in_the_editor("seat-flight");
    s.ui(title(pod, 2, "Scientist"));
    let titles = s.doc().part(pod).unwrap().config.seat_titles.clone();
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    assert_eq!(s.core.world().vessels[&v].parts[0].seat_titles, titles, "the launched part keeps its titles");
    // And in the saved world, read back.
    let catalog = s.core.catalog().clone();
    let saved = nova_server::save::to_proto(s.core.world());
    let loaded = nova_server::save::from_proto_with(&catalog, &saved).unwrap();
    assert_eq!(loaded.vessels[&v].parts[0].seat_titles, titles, "saved and loaded");
}

/// CREW-13: a craft file that titles fewer seats than its part has keeps
/// the titles it has, the rest untitled, and a title no player could have
/// set is untitled; the editor's document, what EDITOR_CRAFT shows and the
/// launched vessel agree.
#[test]
fn a_craft_file_with_fewer_titles_than_seats_keeps_its_titles() {
    use prost::Message;
    let name = "seat-short";
    let (mut s, pod) = a_pod_in_the_editor(name);
    s.ui(title(pod, 1, "Commander"));
    assert_eq!(s.status(cp::command::Op::SaveCraft(cp::SaveCraft { name: "Short".into() })), cp::Status::Ok);
    // The file, rewritten with one title for three seats, the first not a
    // title anyone could set.
    let dir = std::env::temp_dir().join(format!("nova-editor-test-{}-{name}", std::process::id())).join("crafts");
    let path = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).find(|p| p.extension().is_some_and(|x| x == "nvc")).expect("the craft file");
    let mut file = nova_proto::save::CraftFile::decode(std::fs::read(&path).unwrap().as_slice()).unwrap();
    let doc = file.document.as_mut().unwrap();
    doc.parts[0].configuration.as_mut().unwrap().seat_titles = vec!["Cap\u{7}tain".into(), "Commander".into()];
    std::fs::write(&path, file.encode_to_vec()).unwrap();
    assert_eq!(s.status(cp::command::Op::NewCraft(cp::NewCraft {})), cp::Status::Ok);
    assert_eq!(s.status(cp::command::Op::OpenCraft(cp::OpenCraft { name: "Short".into() })), cp::Status::Ok);

    let expected = vec!["".to_string(), "Commander".to_string(), "".to_string()];
    let doc = s.doc();
    assert_eq!(doc.parts[0].config.seat_titles, expected, "one per seat, the titles that fit kept");
    assert_eq!(last_craft(&s).parts[0].seat_titles, expected, "EDITOR_CRAFT shows the document's");
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    assert_eq!(s.core.world().vessels[&v].parts[0].seat_titles, expected, "and the launch agrees");
}

/// CREW-13: seat titles are the part's configuration: a crewed part
/// detached and attached again keeps them.
#[test]
fn detach_and_reattach_keeps_seat_titles() {
    let (mut s, mut e) = common::session::editing_with("seat-detach", common::shipped_catalog());
    subscribe_craft(&mut s);
    let tank = e.pick("fuelTank");
    s.report(&mut e);
    let pod = e.add("mk1-3pod", tank);
    s.report(&mut e);
    let id = e.id(pod);
    s.ui(title(id, 2, "Scientist"));
    let titled = s.doc().part(id).unwrap().config.seat_titles.clone();
    assert_eq!(titled, vec!["Pilot", "Engineer", "Scientist"]);
    e.detach(pod).unwrap();
    s.report(&mut e);
    assert!(s.doc().part(id).unwrap().loose);
    assert_eq!(s.doc().part(id).unwrap().config.seat_titles, titled, "held, it keeps them");
    e.attach(pod, tank).unwrap();
    s.report(&mut e);
    assert_eq!(e.id(pod), id, "the same part");
    assert_eq!(s.doc().part(id).unwrap().config.seat_titles, titled, "attached again, it keeps them");
    assert_eq!(seat_titles(&s, id), titled);
}
