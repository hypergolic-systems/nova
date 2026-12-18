//! A vessel's staging in flight, through both channels with the core
//! in-process (specs/design/staging.md STAGE-40, STAGE-41, STAGE-21;
//! specs/topic-protocol.md §5.7): the stages still to fire and which is
//! next on `VESSEL_STAGING`, with the editor's figures, and the editor's
//! four staging commands addressed to the vessel.

use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use tp::command::Op;
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::TopicKind;

const KSP: u64 = 1;
const UI: u64 = 2;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-staging-live-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The core on the fixture parts, KSP and a UI connected, `two-stage`
/// launched: probe core, RTG, upper tank, monopropellant tank, upper
/// engine, decoupler, booster tank, booster engine (in that order, ids
/// ascending). Firing order: booster engine; decoupler; upper engine.
struct Rig {
    core: Core,
    data_dir: PathBuf,
    now: f64,
    seq: u64,
    ut: f64,
    next: u32,
    next_sub: u32,
    vessel: u32,
    parts: Vec<u32>,
    /// Every frame of VESSEL_STAGING received, by vessel, last last.
    staging: Vec<tp::VesselStaging>,
}

impl Rig {
    /// The server's clock moves only on its ticks (architecture §6): tick
    /// it to `ut`, or the first tick past it. Everything they sent.
    fn tick_to(&mut self, ut: f64) -> Output {
        let mut all = Output::default();
        // A long way at real time is crossed at rails warp, as KSP warping
        // there would have.
        let gap = ut - self.core.ut();
        let warped = gap > 60.0 && self.core.warp_rate() <= 4.0;
        if warped {
            let rate = (gap / 0.02).min(nova_server::core::MAX_WARP);
            self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        while self.core.ut() < ut - 1e-9 {
            let tick = self.core.tick();
            let out = self.feed(Input::Tick);
            all.control.extend(out.control);
            all.close_control.extend(out.close_control);
            all.topics.extend(out.topics);
            all.close_topics.extend(out.close_topics);
            if self.core.tick() == tick {
                break;
            }
        }
        if warped {
            let rate = 1.0;
            self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        all
    }

    fn new(name: &str) -> Rig {
        let data_dir = data_dir(name);
        let core = Core::with_catalog(
            Config {
                data_dir: data_dir.clone(),
                dev: false,
                dev_commands: false,
                token: "t".into(),
                build: "b".into(),
                instance: "i".into(),
                topics_url: "ws://x/topics".into(),
                log_path: String::new(),
            },
            Catalog::builtin().clone(),
        );
        let mut rig = Rig { core, data_dir, now: 0.0, seq: 0, ut: 0.0, next: 1, next_sub: 1, vessel: 0, parts: vec![], staging: vec![] };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), ..Default::default() }));
        rig.vessel = out.vessel;
        rig.parts = rig.core.world().vessels[&rig.vessel].part_ids();
        rig.frame(vec![]);
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.topics {
            for e in &m.events {
                if let Some(Ev::Data(d)) = &e.kind {
                    if let Some(Payload::Staging(s)) = &d.payload {
                        assert!(!d.delta, "VESSEL_STAGING is never a delta");
                        self.staging.push(s.clone());
                    }
                }
            }
        }
        out
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn topic(&mut self, kind: tp::client_message::Kind) -> Output {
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

    fn frame(&mut self, events: Vec<cp::event::Kind>) -> Output {
        self.seq += 1;
        self.ut += 0.02;
        self.tick_to(self.ut);
        let input = cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            events: events.into_iter().map(|k| cp::Event { kind: Some(k) }).collect(),
            separations_applied: u32::MAX,
            ..Default::default()
        };
        self.control(cp::client_to_server::Kind::Frame(input))
    }

    fn stage(&mut self) {
        self.command(cp::command::Op::Stage(cp::Stage {}));
        self.frame(vec![]);
    }

    /// Subscribe to a vessel's staging; the frame it answers with.
    fn subscribe(&mut self, vessel: u32) -> tp::VesselStaging {
        let sub = self.next_sub;
        self.next_sub += 1;
        let out = self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
            sub,
            topic: Some(tp::TopicRef { kind: TopicKind::VesselStaging as i32, id: vessel }),
        }));
        let event = out.topics.iter().flat_map(|(_, m)| &m.events).next().expect("an answer").clone();
        match event.kind {
            Some(Ev::Data(tp::TopicData { payload: Some(Payload::Staging(s)), delta: false, .. })) => s,
            other => panic!("not a VESSEL_STAGING frame: {other:?}"),
        }
    }

    /// The last frame received for `vessel`.
    fn last(&self, vessel: u32) -> tp::VesselStaging {
        self.staging.iter().rev().find(|s| s.vessel == vessel).cloned().expect("a frame for the vessel")
    }

    /// A command from the UI: its result, and the events of the message
    /// that carried it.
    fn ui(&mut self, op: Op) -> (tp::CommandResult, Vec<tp::ServerEvent>) {
        let id = self.next;
        self.next += 1;
        let out = self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        let events: Vec<tp::ServerEvent> = out.topics.iter().flat_map(|(_, m)| m.events.clone()).collect();
        let result = events
            .iter()
            .find_map(|e| match &e.kind {
                Some(Ev::Result(r)) if r.id == id => Some(r.clone()),
                _ => None,
            })
            .expect("a command result");
        (result, events)
    }

    fn ok(&mut self, op: Op) {
        let (r, events) = self.ui(op);
        assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
        // §8: the frame showing the effect comes before the result.
        let frame = events.iter().position(|e| matches!(&e.kind, Some(Ev::Data(d)) if matches!(d.payload, Some(Payload::Staging(_)))));
        let result = events.iter().position(|e| matches!(e.kind, Some(Ev::Result(_))));
        assert!(frame.is_some() && frame < result, "a VESSEL_STAGING frame precedes the result: {events:?}");
    }

    fn order(&self, vessel: u32) -> Vec<Vec<u32>> {
        self.core.world().vessels[&vessel].stages.iter().map(|s| s.parts.clone()).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

fn parts_of(s: &tp::VesselStaging) -> Vec<Vec<u32>> {
    s.stages.iter().map(|x| x.parts.clone()).collect()
}

fn ids_of(s: &tp::VesselStaging) -> Vec<u32> {
    s.stages.iter().map(|x| x.id).collect()
}

fn preview(s: &tp::CraftStage) -> tp::StagePreview {
    s.preview.clone().expect("a stage's figures")
}

fn same_figures(a: &tp::StagePreview, b: &tp::StagePreview) {
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0);
    assert!(
        close(a.delta_v, b.delta_v)
            && close(a.twr, b.twr)
            && close(a.thrust, b.thrust)
            && close(a.burn_time, b.burn_time)
            && close(a.start_mass, b.start_mass)
            && close(a.end_mass, b.end_mass),
        "{a:?} != {b:?}"
    );
}

/// What every frame promises: distinct non-zero ids, each part in one
/// stage, `next` the first stage, no detached parts on a vessel.
fn check(s: &tp::VesselStaging) {
    let mut ids = std::collections::BTreeSet::new();
    let mut parts = std::collections::BTreeSet::new();
    for stage in &s.stages {
        assert!(stage.id != 0 && ids.insert(stage.id), "stage ids are distinct and never zero");
        assert_eq!(stage.loose_parts, 0);
        for p in &stage.parts {
            assert!(parts.insert(*p), "a part is in one stage");
        }
    }
    assert_eq!(s.next, s.stages.first().map_or(0, |x| x.id), "the first stage fires next");
}

/// A message for the player names things by title, never by id: with the
/// titles and names taken out, no number is left.
fn no_ids(rig: &Rig, message: &str) {
    assert!(!message.is_empty());
    let mut rest = message.to_string();
    for v in rig.core.world().vessels.values() {
        rest = rest.replace(&v.name, "");
        for p in &v.parts {
            rest = rest.replace(p.title(), "");
        }
    }
    assert!(!rest.chars().any(|c| c.is_ascii_digit()), "a message for the player carries no id: {message:?}");
}

#[test]
fn stage_40_a_vessel_serves_the_stages_still_to_fire_and_which_fires_next() {
    let mut rig = Rig::new("stage-40");
    let (v, p) = (rig.vessel, rig.parts.clone());
    let (upper, decoupler, booster) = (p[4], p[5], p[7]);

    let at_launch = rig.subscribe(v);
    check(&at_launch);
    assert_eq!(at_launch.vessel, v);
    assert_eq!(parts_of(&at_launch), vec![vec![booster], vec![decoupler], vec![upper]]);
    assert_eq!(at_launch.preview_problem, "");
    // STAGE-29: the booster and the upper engine burn; the decoupler's
    // stage lights nothing.
    let figures: Vec<tp::StagePreview> = at_launch.stages.iter().map(preview).collect();
    assert!(figures[0].delta_v > 0.0 && figures[0].twr > 0.0 && figures[0].burn_time > 0.0);
    assert_eq!((figures[1].delta_v, figures[1].twr), (0.0, 0.0));
    assert!(figures[2].delta_v > 0.0 && figures[2].twr > 0.0);
    for f in &figures {
        assert!(f.start_mass >= f.end_mass && f.end_mass > 0.0, "{f:?}");
    }
    // Each stage starts no heavier than the one before ended.
    for w in figures.windows(2) {
        assert!(w[1].start_mass <= w[0].end_mass + 1e-9, "{w:?}");
    }

    // The booster lights: two stages are left, the decoupler's next, and
    // their figures are what they were (nothing has burnt or dropped).
    let frames = rig.staging.len();
    rig.stage();
    assert!(rig.staging.len() > frames, "firing a stage resends the vessel's staging");
    let after = rig.last(v);
    check(&after);
    assert_eq!(ids_of(&after), ids_of(&at_launch)[1..].to_vec(), "a stage keeps its id until it fires");
    assert_eq!(after.next, at_launch.stages[1].id);
    for (a, b) in after.stages.iter().zip(&at_launch.stages[1..]) {
        same_figures(&preview(a), &preview(b));
    }

    // The decoupler: the booster goes with what it drops, full (the
    // forecast had it burnt out first, as a player would stage). The upper
    // stage is left, its figures changed only by the time the forecast
    // gave the booster's burn: the upper tank's hydrogen has not boiled
    // off over it.
    rig.stage();
    let after = rig.last(v);
    check(&after);
    assert_eq!(parts_of(&after), vec![vec![upper]]);
    let now = preview(&after.stages[0]);
    let was = &figures[2];
    assert!(now.start_mass >= was.start_mass && now.start_mass - was.start_mass < 1e-3 * was.start_mass, "{now:?} {was:?}");
    assert!((now.delta_v - was.delta_v).abs() < 1e-3 * was.delta_v, "{now:?} {was:?}");
    assert_eq!(now.thrust, was.thrust, "the same engine");
    assert!((now.end_mass - was.end_mass).abs() < 1e-3 * was.end_mass, "burning the same tanks dry: {now:?} {was:?}");

    // The last stage: nothing left to fire.
    rig.stage();
    let after = rig.last(v);
    check(&after);
    assert!(after.stages.is_empty());
    assert_eq!(after.next, 0);
}

#[test]
fn stage_40_a_vessel_that_breaks_up_serves_each_pieces_own_stages() {
    let mut rig = Rig::new("break-up");
    let (v, p) = (rig.vessel, rig.parts.clone());
    let (upper, decoupler, booster) = (p[4], p[5], p[7]);
    let before = rig.subscribe(v);

    // Physics breaks the stack at the decoupler: KSP says what went where.
    let out = rig.frame(vec![cp::event::Kind::VesselSplit(cp::VesselSplit {
        vessel: v,
        new_vessels: vec![cp::PartSet { parts: p[5..].to_vec(), kinematics: None }],
    })]);
    let result = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Frame(f)) => f.event_results.first().cloned(),
            _ => None,
        })
        .expect("the split's result");
    assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
    let piece = *rig.core.world().vessels.keys().find(|id| **id != v).expect("the piece");

    let core = rig.last(v);
    check(&core);
    assert_eq!(parts_of(&core), vec![vec![upper]]);
    assert_eq!(ids_of(&core), vec![before.stages[2].id], "a stage keeps its id through a break-up");

    let lower = rig.subscribe(piece);
    check(&lower);
    assert_eq!(lower.vessel, piece);
    assert_eq!(parts_of(&lower), vec![vec![booster], vec![decoupler]]);
    assert_eq!(ids_of(&lower), ids_of(&before)[..2].to_vec());
}

#[test]
fn stage_41_the_firing_order_is_changed_in_flight_and_the_next_stage_is_the_new_first() {
    let mut rig = Rig::new("stage-41");
    let (v, p) = (rig.vessel, rig.parts.clone());
    let (upper, decoupler, booster) = (p[4], p[5], p[7]);
    let start = rig.subscribe(v);
    let (s_booster, s_decoupler, s_upper) = (start.stages[0].id, start.stages[1].id, start.stages[2].id);

    // The upper engine first.
    rig.ok(Op::MoveStage(tp::MoveStage { stage: s_upper, to: 0, vessel: v }));
    let now = rig.last(v);
    check(&now);
    assert_eq!(ids_of(&now), vec![s_upper, s_booster, s_decoupler]);
    assert_eq!(now.next, s_upper);
    assert_eq!(rig.order(v), vec![vec![upper], vec![booster], vec![decoupler]]);
    // The figures are worked out again for the new order: the upper
    // engine burns first now, carrying the booster.
    assert!(preview(&now.stages[0]).start_mass > preview(&start.stages[2]).start_mass);

    // An empty stage added, a part moved into it, the emptied stage gone.
    rig.ok(Op::AddStage(tp::AddStage { at: 3, vessel: v }));
    let added = *ids_of(&rig.last(v)).last().unwrap();
    assert_eq!(rig.last(v).stages[3].parts, Vec::<u32>::new());
    rig.ok(Op::SetPartStage(tp::SetPartStage { parts: vec![decoupler], to: Some(tp::set_part_stage::To::Stage(added)), vessel: v }));
    let now = rig.last(v);
    check(&now);
    assert_eq!(ids_of(&now), vec![s_upper, s_booster, added], "the stage the decoupler left, emptied, is gone");
    rig.ok(Op::SetPartStage(tp::SetPartStage { parts: vec![booster], to: Some(tp::set_part_stage::To::NewStageAt(0)), vessel: v }));
    let now = rig.last(v);
    check(&now);
    assert_eq!(parts_of(&now), vec![vec![booster], vec![upper], vec![decoupler]]);
    rig.ok(Op::AddStage(tp::AddStage { at: 1, vessel: v }));
    let empty = rig.last(v).stages[1].id;
    rig.ok(Op::RemoveStage(tp::RemoveStage { stage: empty, vessel: v }));
    assert_eq!(parts_of(&rig.last(v)), vec![vec![booster], vec![upper], vec![decoupler]]);
    rig.ok(Op::MoveStage(tp::MoveStage { stage: now.stages[0].id, to: 1, vessel: v }));
    assert_eq!(parts_of(&rig.last(v)), vec![vec![upper], vec![booster], vec![decoupler]]);

    // The editor's craft is not the vessel: nothing is open in it.
    let (r, _) = rig.ui(Op::MoveStage(tp::MoveStage { stage: s_upper, to: 1, vessel: 0 }));
    assert_eq!(r.status, tp::CommandStatus::Unavailable as i32);

    // Staging fires the new first stage: the upper engine lights, the
    // booster does not.
    rig.stage();
    let w = rig.core.world();
    let lit = |id: u32| w.vessels[&v].part(id).unwrap().ignited;
    assert!(lit(upper) && !lit(booster));
    let now = rig.last(v);
    check(&now);
    assert_eq!(parts_of(&now), vec![vec![booster], vec![decoupler]]);
}

#[test]
fn stage_41_a_reorder_the_player_cannot_make_is_refused_with_a_message_and_changes_nothing() {
    let mut rig = Rig::new("refused");
    let (v, p) = (rig.vessel, rig.parts.clone());
    let start = rig.subscribe(v);
    let ids = ids_of(&start);
    // The booster lit and the decoupler fired: the booster is debris.
    rig.stage();
    rig.stage();
    let debris = *rig.core.world().vessels.keys().find(|id| **id != v).expect("the dropped booster");
    let order = rig.order(v);
    let debris_order = rig.order(debris);
    let frames = rig.staging.len();

    use tp::CommandStatus as S;
    let cases = [
        // No such vessel.
        (Op::MoveStage(tp::MoveStage { stage: ids[2], to: 0, vessel: 9999 }), S::UnknownTarget),
        (Op::AddStage(tp::AddStage { at: 0, vessel: 9999 }), S::UnknownTarget),
        // One the player cannot command: no command part.
        (Op::AddStage(tp::AddStage { at: 0, vessel: debris }), S::Refused),
        (Op::SetPartStage(tp::SetPartStage { parts: vec![p[7]], to: Some(tp::set_part_stage::To::NewStageAt(0)), vessel: debris }), S::Refused),
        // A stage that has fired, a part not on the vessel, a part that
        // does nothing when staged, positions beyond the order.
        (Op::MoveStage(tp::MoveStage { stage: ids[0], to: 0, vessel: v }), S::UnknownTarget),
        (Op::RemoveStage(tp::RemoveStage { stage: ids[1], vessel: v }), S::UnknownTarget),
        (Op::SetPartStage(tp::SetPartStage { parts: vec![p[7]], to: Some(tp::set_part_stage::To::Unstaged(true)), vessel: v }), S::UnknownTarget),
        (Op::SetPartStage(tp::SetPartStage { parts: vec![p[2]], to: Some(tp::set_part_stage::To::Unstaged(true)), vessel: v }), S::Refused),
        (Op::SetPartStage(tp::SetPartStage { parts: vec![p[4]], to: None, vessel: v }), S::InvalidArgument),
        (Op::MoveStage(tp::MoveStage { stage: ids[2], to: 1, vessel: v }), S::InvalidArgument),
        (Op::AddStage(tp::AddStage { at: 2, vessel: v }), S::InvalidArgument),
        // A stage that holds parts.
        (Op::RemoveStage(tp::RemoveStage { stage: ids[2], vessel: v }), S::Refused),
    ];
    for (op, expected) in cases {
        let (r, _) = rig.ui(op.clone());
        assert_eq!(r.status, expected as i32, "{op:?}: {}", r.message);
        // An invalid argument's message may say a position, a refusal to
        // remove a stage how many parts it holds.
        if expected != S::InvalidArgument {
            no_ids(&rig, &r.message.replace("holds 1 part;", "holds a part;"));
        }
    }
    assert_eq!(rig.order(v), order);
    assert_eq!(rig.order(debris), debris_order);
    assert_eq!(rig.staging.len(), frames, "a refusal sends no frame");
    // The debris is named by its name.
    let (r, _) = rig.ui(Op::AddStage(tp::AddStage { at: 0, vessel: debris }));
    let name = rig.core.world().vessels[&debris].name.clone();
    assert!(r.message.contains(&name), "{}", r.message);
}

#[test]
fn stage_40_41_a_part_whose_stage_has_fired_goes_in_no_stage_still_to_fire() {
    let mut rig = Rig::new("fired");
    let (v, p) = (rig.vessel, rig.parts.clone());
    let (upper, booster) = (p[4], p[7]);
    rig.subscribe(v);
    // The booster lights: its stage has fired, the engine burns on.
    rig.stage();
    assert!(rig.core.world().vessels[&v].part(booster).unwrap().fired);
    let order = rig.order(v);
    let frames = rig.staging.len();
    use tp::set_part_stage::To;
    for to in [To::NewStageAt(0), To::Stage(rig.last(v).stages[1].id), To::Unstaged(true)] {
        let (r, _) = rig.ui(Op::SetPartStage(tp::SetPartStage { parts: vec![upper, booster], to: Some(to), vessel: v }));
        assert_eq!(r.status, tp::CommandStatus::Refused as i32, "{}", r.message);
        assert_eq!(r.message, "LV-T45 Engine has already fired");
    }
    assert_eq!(rig.order(v), order, "nothing moved, not even the part that could have");
    assert_eq!(rig.staging.len(), frames);

    // The decoupler fires: it has fired too, wherever it went.
    rig.stage();
    let debris = *rig.core.world().vessels.keys().find(|id| **id != v).unwrap();
    assert!(rig.core.world().vessels[&debris].part(p[5]).unwrap().fired);
}

#[test]
fn stage_41_an_empty_stage_added_in_flight_stays_through_a_separation_and_a_break_up() {
    let mut rig = Rig::new("empty-stays");
    let (v, p) = (rig.vessel, rig.parts.clone());
    rig.subscribe(v);
    rig.ok(Op::AddStage(tp::AddStage { at: 3, vessel: v }));
    let added = rig.last(v).stages[3].id;

    // The booster lights and the decoupler drops it: the empty stage stays
    // on the vessel, and the piece has none of it.
    rig.stage();
    rig.stage();
    let now = rig.last(v);
    check(&now);
    assert_eq!(parts_of(&now), vec![vec![p[4]], vec![]]);
    assert_eq!(now.stages[1].id, added);
    let debris = *rig.core.world().vessels.keys().find(|id| **id != v).unwrap();
    assert!(rig.order(debris).is_empty(), "{:?}", rig.order(debris));

    // Physics breaks off the RTG: the empty stage stays still.
    rig.frame(vec![cp::event::Kind::VesselSplit(cp::VesselSplit { vessel: v, new_vessels: vec![cp::PartSet { parts: vec![p[1]], kinematics: None }] })]);
    let now = rig.last(v);
    assert_eq!(ids_of(&now), vec![now.stages[0].id, added]);
    let piece = *rig.core.world().vessels.keys().find(|id| **id != v && **id != debris).unwrap();
    assert!(rig.order(piece).is_empty());

    // Emptied by a command, a stage goes; added empty, it stays until removed.
    rig.ok(Op::RemoveStage(tp::RemoveStage { stage: added, vessel: v }));
    assert_eq!(parts_of(&rig.last(v)), vec![vec![p[4]]]);
}

#[test]
fn stage_40_41_a_quickload_after_a_reorder_puts_back_the_saved_order_ids_next_and_fired_parts() {
    let mut rig = Rig::new("quickload");
    let (v, p) = (rig.vessel, rig.parts.clone());
    let (upper, decoupler, booster) = (p[4], p[5], p[7]);
    rig.subscribe(v);
    // The booster lights (its stage has fired); the player puts the upper
    // engine first and adds an empty stage at the end.
    rig.stage();
    let s = rig.last(v);
    rig.ok(Op::MoveStage(tp::MoveStage { stage: s.stages[1].id, to: 0, vessel: v }));
    rig.ok(Op::AddStage(tp::AddStage { at: 2, vessel: v }));
    let saved = rig.last(v);
    check(&saved);
    assert_eq!(parts_of(&saved), vec![vec![upper], vec![decoupler], vec![]]);
    let saved_vessel = rig.core.world().vessels[&v].clone();

    // Quicksave: it completes when KSP's snapshot comes.
    let id = rig.next;
    rig.next += 1;
    let out = rig.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(cp::command::Op::Quicksave(cp::Quicksave {})) }));
    let snapshot = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SnapshotRequest(s)) => Some(s.id),
            _ => None,
        })
        .expect("the save waits for KSP's snapshot");
    rig.seq += 1;
    rig.ut += 0.02;
    rig.tick_to(rig.ut);
    let input = cp::FrameInput {
        seq: rig.seq,
        epoch: rig.core.epoch(),
        separations_applied: u32::MAX,
        snapshots: vec![cp::Snapshot { id: snapshot, vessels: vec![] }],
        ..Default::default()
    };
    rig.control(cp::client_to_server::Kind::Frame(input));

    // Changed again after the save: the order turned back, the empty stage gone.
    let added = saved.stages[2].id;
    rig.ok(Op::RemoveStage(tp::RemoveStage { stage: added, vessel: v }));
    rig.ok(Op::MoveStage(tp::MoveStage { stage: saved.stages[0].id, to: 1, vessel: v }));
    assert_eq!(parts_of(&rig.last(v)), vec![vec![decoupler], vec![upper]]);

    // Quickload: the saved order, with the same ids and the same stage
    // next, the empty stage back, and the booster still fired.
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    let loaded = rig.last(v);
    check(&loaded);
    assert_eq!(ids_of(&loaded), ids_of(&saved));
    assert_eq!(parts_of(&loaded), parts_of(&saved));
    assert_eq!(loaded.next, saved.next);
    let vessel = &rig.core.world().vessels[&v];
    assert!(vessel.part(booster).unwrap().fired);
    assert_eq!(vessel.stages, saved_vessel.stages);
    assert_eq!(vessel.next_stage_id, saved_vessel.next_stage_id, "no id is handed out twice after a load");
    let marks = |v: &nova_server::world::Vessel| v.parts.iter().map(|p| (p.id, p.feeds.clone())).collect::<Vec<_>>();
    assert_eq!(marks(vessel), marks(&saved_vessel));

    // And it carries on from there: staging fires the saved first stage.
    rig.stage();
    assert!(rig.core.world().vessels[&v].part(upper).unwrap().ignited);
}
