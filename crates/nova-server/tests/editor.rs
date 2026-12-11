//! The editor through the protocol (docs/architecture.md §9;
//! docs/topic-protocol.md §5.4): a craft built in the stand-in for KSP's
//! editor is a document on the server, with the server's ids and the
//! server's staging, and launches as the vessel it describes.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{stock_catalog, TestServer};
use nova_proto::control as cp;
use nova_proto::save as pb;
use nova_proto::topics as tp;
use nova_scripted_client::editor::{Editor, Key};
use nova_scripted_client::topics::TopicState;
use nova_scripted_client::{ScriptedClient, TopicProbe};
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::crafts;
use nova_server::world::Vessel;
use tp::command::Op;
use tp::server_event::Kind as Ev;
use tp::TopicKind;

const OK: i32 = tp::CommandStatus::Ok as i32;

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

/// What the topic promises of every frame (docs/topic-protocol.md §5.4).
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
    Op::SetPartStage(tp::SetPartStage { parts, to: Some(to) })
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
    ok(&mut ui, Op::MoveStage(tp::MoveStage { stage: stage_of(&doc, upper), to: 1 }));
    assert_eq!(firing_order(&craft(&mut ui)), vec![vec![booster, decoupler], vec![upper]]);
    ok(&mut ui, Op::AddStage(tp::AddStage { at: 2 }));
    let doc = craft(&mut ui);
    check_frame(&doc);
    let added = doc.stages[2].id;
    assert!(doc.stages[2].parts.is_empty());
    assert!(!before.stages.iter().any(|s| s.id == added), "a stage id is not reused");
    ok(&mut ui, Op::MoveStage(tp::MoveStage { stage: added, to: 0 }));
    assert_eq!(craft(&mut ui).stages[0].id, added);
    ok(&mut ui, Op::RemoveStage(tp::RemoveStage { stage: added }));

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
        (Op::SetPartStage(tp::SetPartStage { parts: vec![upper], to: None }), S::InvalidArgument),
        (Op::MoveStage(tp::MoveStage { stage: only, to: 1 }), S::InvalidArgument),
        (Op::MoveStage(tp::MoveStage { stage: 9999, to: 0 }), S::UnknownTarget),
        (Op::RemoveStage(tp::RemoveStage { stage: only }), S::Refused),
        (Op::AddStage(tp::AddStage { at: 5 }), S::InvalidArgument),
        (Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![probe], tanks: vec![] }), S::Refused),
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
    let loadout = vec![tp::LoadoutSlice { resource: "RP-1".into(), capacity: 12.5, tier: 0 }];
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![booster_tank], tanks: loadout.clone() }));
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
    let (refused, _) = ui.command(Op::RemoveStage(tp::RemoveStage { stage: held.stages[0].id })).unwrap();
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
    assert_eq!(status(&mut ui, Op::AddStage(tp::AddStage { at: 0 })), tp::CommandStatus::Unavailable);
    for op in [C::Undo(cp::Undo {}), C::Redo(cp::Redo {}), C::ListCrafts(cp::ListCrafts {})] {
        assert_eq!(c.command(op).unwrap().status, cp::Status::Unimplemented as i32);
    }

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
    let (r, _) = ui.command(Op::RemoveStage(tp::RemoveStage { stage })).unwrap();
    assert_eq!(r.message, "the stage still holds 1 part; move it to another stage first");
    for op in [
        set_stage(vec![4242], tp::set_part_stage::To::Stage(stage)),
        set_stage(vec![e.id(k.upper)], tp::set_part_stage::To::Stage(4242)),
        Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(k.probe)], tanks: vec![] }),
        Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(k.booster_tank)], tanks: vec![tp::LoadoutSlice { resource: "RP-1".into(), capacity: 1.0e9, tier: 0 }] }),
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
    let slice = |capacity: f64, tier: i32| vec![tp::LoadoutSlice { resource: "Liquid Oxygen".into(), capacity, tier }];
    let both = vec![e.id(left), e.id(right)];
    let full = tank.tank_volume;
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: both.clone(), tanks: slice(full, 3) })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
    assert_eq!(craft(&mut ui), doc);
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: both.clone(), tanks: slice(full / 1.10, 3) }));
    let zbo = craft(&mut ui);
    assert_eq!(part(&zbo, left).tanks, slice(full / 1.10, 3));
    assert_eq!(part(&zbo, right).tanks, part(&zbo, left).tanks, "both sides of the group in one command");
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: both.clone(), tanks: slice(full, 0) }));

    // All or nothing: one part that cannot take it, and neither changes.
    let before = craft(&mut ui);
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(left), e.id(probe)], tanks: slice(1.0, 0) })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Refused as i32);
    assert_eq!(craft(&mut ui), before);
    // What is loaded fits by the rule the topic states.
    let footprint: f64 = part(&before, left).tanks.iter().map(|t| t.capacity * (1.0 + penalty(t.tier))).sum();
    assert!(footprint <= tank.tank_volume + 1e-6);
    // No slices: back to automatic loading, for both. With no engine that
    // is uninitialised again.
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: both, tanks: vec![] }));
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
            let r = catalog.resources.iter().find(|r| r.name == t.resource).expect("a slice names a resource of the catalogue");
            assert!(r.fluid, "{} is in a tank", r.name);
            assert!(p.tank_holds.is_empty() || p.tank_holds.contains(&t.resource));
        }
        assert_eq!(p.engine, !p.propellants.is_empty(), "exactly an engine says what it burns");
        if p.engine {
            assert!((p.propellants.iter().map(|x| x.fraction).sum::<f64>() - 1.0).abs() < 1e-12);
        }
        assert!(!p.solid_motor || p.engine);
    }
    let empty = craft.parts.iter().filter(|p| p.tanks_uninitialised).count();
    assert_eq!(empty == 0, craft.notices.is_empty(), "a notice exactly while a tank would launch empty: {:?}", craft.notices);
    // A notice names parts by title (which may hold digits) and count.
    for notice in &craft.notices {
        let mut rest = notice.clone();
        for p in &craft.parts {
            rest = rest.replace(&p.title, "");
        }
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        assert!(!rest.chars().any(|c| c.is_ascii_digit()), "{notice:?} names an id");
    }
}

#[test]
fn a_tank_is_empty_until_an_engine_is_connected_and_then_holds_what_that_engine_burns() {
    let (_server, mut c, mut ui) = in_the_editor();
    ui.subscribe(TopicKind::Catalog, 0).unwrap();
    let catalog = ui.catalog.clone().expect("the catalogue");
    // What a UI needs of the catalogue to offer a resource and label a tier.
    assert_eq!(catalog.resources.iter().filter(|r| !r.fluid).map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["Electric Charge"]);
    assert_eq!(
        catalog.insulation.iter().map(|i| (i.name.as_str(), i.abbreviation.as_str(), i.boiloff_fraction.clone())).collect::<Vec<_>>(),
        vec![
            ("Multi-layer insulation", "MLI", vec![1.0]),
            ("Heavy multi-layer insulation", "Heavy MLI", vec![1.0]),
            ("Broad-area cooling", "BAC", vec![1.0, 0.0]),
            ("Zero boil-off", "ZBO", vec![1.0, 0.25, 0.0]),
        ]
    );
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
    // It may be launched as it is, and the player is told what that means.
    assert!(doc.launchable);
    assert_eq!(doc.notices.len(), 2, "{:?}", doc.notices);
    assert!(doc.notices[0].contains("CT-2 Cryogenic Tank") && doc.notices[0].contains("launch empty"));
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
        for (slice, p) in t.tanks.iter().zip(&burns) {
            assert_eq!(slice.resource, p.resource);
            assert!((slice.capacity - t.tank_volume * p.fraction).abs() < 1e-9 * t.tank_volume, "{} L of {} in {} L", slice.capacity, slice.resource, t.tank_volume);
        }
    }
    assert!(doc.notices.is_empty());

    // The player's choice stands when the engine is changed for another...
    let own = vec![tp::LoadoutSlice { resource: "Liquid Oxygen".into(), capacity: 12.0, tier: 1 }];
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(service)], tanks: own.clone() }));
    let loaded = part(&craft(&mut ui), e.id(tank)).tanks;
    e.delete(engine);
    let kerosene = e.add("boosterEngine", service);
    e.sync(&mut c).unwrap();
    let doc = craft(&mut ui);
    assert_eq!((part(&doc, e.id(tank)).tanks, part(&doc, e.id(service)).tanks), (loaded, own));
    // ...until the player asks for the engine's loadout, by name or not.
    ok(&mut ui, Op::LoadTanksForEngine(tp::LoadTanksForEngine { parts: vec![e.id(tank), e.id(service)], engine: e.id(kerosene) }));
    let doc = craft(&mut ui);
    check_loadouts(&doc, &catalog);
    assert_eq!(part(&doc, e.id(tank)).tanks.iter().map(|t| t.resource.as_str()).collect::<Vec<_>>(), vec!["RP-1", "Liquid Oxygen"]);
    let by_name = doc.clone();
    ok(&mut ui, Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank), e.id(service)], tanks: vec![] }));
    assert_eq!(craft(&mut ui).parts, by_name.parts, "automatic loading is the same loading");

    // Charge does not go in a tank.
    let charge = vec![tp::LoadoutSlice { resource: "Electric Charge".into(), capacity: 1.0, tier: 0 }];
    let (r, _) = ui.command(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![e.id(tank)], tanks: charge })).unwrap();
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

const KSP: u64 = 1;
const UI: u64 = 2;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-editor-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

struct Session {
    core: Core,
    now: f64,
    next: u32,
    outs: Vec<Output>,
}

impl Session {
    fn new(name: &str, catalog: Catalog) -> Session {
        let core = Core::with_catalog(
            Config {
                data_dir: data_dir(name),
                dev: false,
                dev_commands: false,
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

    fn feed(&mut self, input: Input) -> &Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        self.outs.push(out);
        self.outs.last().unwrap()
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> &Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn topic(&mut self, kind: tp::client_message::Kind) -> &Output {
        self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }))
    }

    fn command(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next;
        self.next += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        let result = out
            .control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a command result");
        assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
        result
    }

    fn ui(&mut self, op: Op) {
        let id = self.next;
        self.next += 1;
        let out = self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        let result = out
            .topics
            .iter()
            .flat_map(|(_, m)| &m.events)
            .find_map(|e| match &e.kind {
                Some(Ev::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a command result");
        assert_eq!(result.status, OK, "{}", result.message);
    }

    fn transcript(&self) -> String {
        self.outs.iter().map(|o| format!("{:?}\n{:?}\n", o.control, o.topics)).collect()
    }
}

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
        for id in stage {
            *id -= base;
        }
    }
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
        .map(|t| tp::LoadoutSlice { resource: t.resource.clone(), capacity: t.capacity, tier: t.tier })
        .collect();
    s.ui(Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![ids[2]], tanks }));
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
    let frame = |s: &mut Session, seq: u64, ut: f64| {
        let epoch = s.core.epoch();
        let vessel = s.core.world().active_vessel;
        s.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq,
            epoch,
            ut,
            warp_rate: 1.0,
            controls: Some(cp::Controls { vessel, throttle: 1.0, ..Default::default() }),
            ..Default::default()
        }));
    };
    for s in [&mut fixture, &mut built] {
        frame(s, 1, 0.02);
        s.command(cp::command::Op::Stage(cp::Stage {}));
        frame(s, 2, 5.0);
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
        s.ui(Op::AddStage(tp::AddStage { at: 1 }));
        s.command(cp::command::Op::Launch(cp::Launch { site: "LaunchPad".into(), ..Default::default() }));
        (s.transcript(), nova_server::save::encode(s.core.world()))
    };
    let (a, b) = (run("same-a"), run("same-b"));
    assert!(a.0.contains("EditorCraft"));
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
}

// ---- What the editor loads is what the flight burns ---------------------------

fn frame_at(s: &mut Session, seq: u64, ut: f64, throttle: f64) {
    let epoch = s.core.epoch();
    let vessel = s.core.world().active_vessel;
    s.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
        seq,
        epoch,
        ut,
        warp_rate: 1.0,
        controls: Some(cp::Controls { vessel, throttle, ..Default::default() }),
        ..Default::default()
    }));
}

/// Builds a craft in the editor from `(part, parent)` with a report after
/// every part, and returns the document's part ids.
fn build(s: &mut Session, name: &str, parts: &[(&str, Option<usize>)]) -> Vec<u32> {
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
    let mut e = Editor::new(name);
    let mut keys: Vec<Key> = Vec::new();
    let mut ids = Vec::new();
    for (part, parent) in parts {
        keys.push(match parent {
            None => e.pick(part),
            Some(parent) => e.add(part, keys[*parent]),
        });
        let answer = s.command(cp::command::Op::StructureChanged(e.report())).editor.expect("ids");
        e.take_ids(&answer.part_ids).unwrap();
        ids = answer.part_ids;
    }
    ids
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
    frame_at(&mut s, 1, 0.02, 1.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    frame_at(&mut s, 2, 1.0, 1.0);
    let vessel = &s.core.world().vessels[&v];
    assert!(vessel.parts[7].thrust() > 0.0, "the booster burns");
    // Long after it has burnt out.
    frame_at(&mut s, 3, 2_000.0, 1.0);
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
    let sent_thrust = |s: &Session, id: u32| {
        s.outs
            .iter()
            .flat_map(|o| &o.control)
            .filter_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Frame(f)) => Some(f),
                _ => None,
            })
            .flat_map(|f| f.vessels.iter().flat_map(|v| &v.parts))
            .filter(|p| p.part == id)
            .last()
            .map(|p| p.thrust)
            .expect("an output for the part")
    };

    // Not staged: nothing burns, at any throttle.
    frame_at(&mut s, 1, 0.02, 1.0);
    assert!(solids.iter().all(|id| find(&s, *id).1.thrust() == 0.0));
    // Staged with the throttle shut: the liquid engine idles, the solids
    // burn at full.
    frame_at(&mut s, 2, 0.04, 0.0);
    s.command(cp::command::Op::Stage(cp::Stage {}));
    frame_at(&mut s, 3, 1.0, 0.0);
    assert_eq!(find(&s, liquid).1.thrust(), 0.0);
    let full = find(&s, solids[0]).1.def().unwrap().engine.as_ref().unwrap().clone();
    for id in &solids {
        let (_, part) = find(&s, *id);
        assert_eq!((part.thrust_fraction, part.thrust()), (1.0, full.max_thrust));
        assert_eq!(sent_thrust(&s, *id), full.max_thrust);
    }
    // Half throttle changes the liquid engine and not the solids.
    frame_at(&mut s, 4, 2.0, 0.5);
    assert_eq!(find(&s, liquid).1.thrust_fraction, 0.5);
    assert!(solids.iter().all(|id| find(&s, *id).1.thrust_fraction == 1.0));

    // Dropped with most of the grain left: each is a vessel of its own
    // now, nobody's throttle reaches it, and it goes on burning.
    s.command(cp::command::Op::Stage(cp::Stage {}));
    frame_at(&mut s, 5, 3.0, 0.0);
    assert_eq!(s.core.world().vessels.len(), 3);
    for id in &solids {
        let (vessel, part) = find(&s, *id);
        assert_ne!(vessel, v, "the booster was dropped");
        assert_eq!(part.thrust_fraction, 1.0, "a dropped solid motor still burns");
        assert_eq!(sent_thrust(&s, *id), full.max_thrust, "and the client is told to apply its thrust");
        assert!(part.tanks[0].level.rate < 0.0 && part.tanks[0].level.at(3.0, part.tanks[0].capacity) > 0.8 * part.tanks[0].capacity);
    }
    assert_eq!(find(&s, liquid).1.thrust(), 0.0, "the core's engine follows the throttle");

    // It burns for exactly as long as its grain lasts at full flow, from
    // the moment it was staged, and then stops.
    let flow = full.max_volume_flows()[0].1;
    let capacity = find(&s, solids[0]).1.tanks[0].capacity;
    let burn = capacity / flow;
    frame_at(&mut s, 6, 0.04 + burn - 0.5, 0.0);
    for id in &solids {
        let (_, part) = find(&s, *id);
        assert_eq!(part.thrust_fraction, 1.0);
        let left = part.tanks[0].level.at(0.04 + burn - 0.5, capacity);
        assert!((left - 0.5 * flow).abs() < 1e-6 * capacity, "{left} L left half a second before burn-out; {} expected", 0.5 * flow);
    }
    frame_at(&mut s, 7, 0.04 + burn + 0.5, 0.0);
    for id in &solids {
        let (_, part) = find(&s, *id);
        assert_eq!((part.thrust(), part.tanks[0].level.at(0.04 + burn + 0.5, capacity)), (0.0, 0.0));
        assert_eq!(sent_thrust(&s, *id), 0.0);
    }
}
