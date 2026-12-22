//! The core driven in-process through both channels, as KSP's editor and
//! a UI would: a session, the stand-in editor, and what was sent.

use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::editor::{Editor, Key};
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::journal::{MemorySink, Recorder};
use nova_server::rules::Rules;
use tp::command::Op;
use tp::server_event::Kind as Ev;
use tp::TopicKind;

pub const OK: i32 = tp::CommandStatus::Ok as i32;

pub const KSP: u64 = 1;
pub const UI: u64 = 2;

pub fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-editor-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// One step of physics: what a tick moves UT by below rails warp (D30).
pub const STEP: f64 = 0.02;

/// Put what `out` sent after what `into` holds.
pub fn merge(into: &mut Output, out: Output) {
    into.control.extend(out.control);
    into.close_control.extend(out.close_control);
    into.topics.extend(out.topics);
    into.close_topics.extend(out.close_topics);
    into.debug.extend(out.debug);
    into.close_debug.extend(out.close_debug);
    into.goodbye |= out.goodbye;
    into.realtime.extend(out.realtime);
}

/// The clock moves only on the server's ticks (architecture §6): tick
/// until it is at `ut` or the first tick past it, each fed a step of real
/// time after the last (`now`). Nothing if the clock holds. Everything the
/// ticks sent, merged.
pub fn tick_to(core: &mut Core, now: &mut f64, ut: f64) -> Output {
    let mut all = Output::default();
    while core.ut() < ut - 1e-9 {
        let tick = core.tick();
        *now += STEP;
        let out = core.handle(*now, Input::Tick);
        super::answer_terrain(core, *now, &out);
        merge(&mut all, out);
        if core.tick() == tick {
            break;
        }
    }
    all
}

pub struct Session {
    pub core: Core,
    /// The core's data directory.
    pub dir: PathBuf,
    pub now: f64,
    pub next: u32,
    pub outs: Vec<Output>,
    /// The black box, for a journaled session ([`Session::new_journaled`]):
    /// the journals recorded, and with them each journal's outputs as
    /// [`shown`] gives them, one for each of its inputs.
    pub recorder: Option<Recorder<MemorySink>>,
    pub recorded: Vec<Vec<String>>,
}

/// An output as replay is to give it again: everything but the journal's
/// header.
pub fn shown(out: &mut Output) -> String {
    let journal = out.journal.take();
    let text = format!("{out:?}");
    out.journal = journal;
    text
}

fn config(name: &str, journal: bool) -> Config {
    Config {
        data_dir: data_dir(name),
        dev: false,
        // A running server journals only with development commands on.
        dev_commands: journal,
        token: "t".into(),
        build: "b".into(),
        instance: "i".into(),
        topics_url: "ws://x/topics".into(),
        log_path: String::new(),
        journal,
        nova_terrain: false,
        rules: Default::default(),
    }
}

impl Session {
    pub fn new(name: &str, catalog: Catalog) -> Session {
        Session::new_by(name, catalog, Rules::default())
    }

    /// [`Session::new`] with the game's rules relaxed as `rules` says.
    pub fn new_by(name: &str, catalog: Catalog, rules: Rules) -> Session {
        let cfg = Config { rules, ..config(name, false) };
        let dir = cfg.data_dir.clone();
        let core = Core::with_catalog(cfg, catalog);
        let mut s = Session { core, dir, now: 0.0, next: 1, outs: Vec::new(), recorder: None, recorded: Vec::new() };
        s.hello();
        s.command(cp::command::Op::NewGame(cp::NewGame::default()));
        s
    }

    /// A session whose core records (`Config.journal`), its resource
    /// simulations on `workers` threads, every input it is fed recorded
    /// with what it answered. The UI subscribes to `VESSEL_TANKS` of the
    /// first vessel and to `CLOCK`; nothing is loaded yet.
    pub fn new_journaled(name: &str, catalog: Catalog, workers: usize) -> Session {
        Session::new_journaled_by(name, catalog, workers, Rules::default())
    }

    /// [`Session::new_journaled`] with the game's rules relaxed as `rules`
    /// says.
    pub fn new_journaled_by(name: &str, catalog: Catalog, workers: usize, rules: Rules) -> Session {
        Session::new_journaled_on(name, catalog, workers, rules, false)
    }

    /// [`Session::new_journaled_by`], on Nova's own planets if
    /// `nova_terrain` (the server makes the ground).
    pub fn new_journaled_on(name: &str, catalog: Catalog, workers: usize, rules: Rules, nova_terrain: bool) -> Session {
        let cfg = Config { rules, nova_terrain, ..config(name, true) };
        let dir = cfg.data_dir.clone();
        let mut core = Core::with_catalog(cfg, catalog);
        core.set_sim_workers(workers);
        let recorder = Some(Recorder::new(MemorySink::default(), Vec::new(), String::new()));
        let mut s = Session { core, dir, now: 0.0, next: 1, outs: Vec::new(), recorder, recorded: Vec::new() };
        s.hello();
        for (sub, kind, id) in [(901, TopicKind::VesselTanks, 1), (902, TopicKind::Clock, 0)] {
            s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) }));
        }
        s
    }

    fn hello(&mut self) {
        self.feed(Input::ControlOpened(KSP));
        self.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
        self.feed(Input::TopicOpened(UI));
        self.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
    }

    /// `input` to the core at `self.now`, recorded in a journaled session.
    fn handle(&mut self, input: Input) -> Output {
        let kept = self.recorder.as_ref().map(|_| input.clone());
        let mut out = self.core.handle(self.now, input);
        if let (Some(r), Some(input)) = (self.recorder.as_mut(), kept) {
            let header = out.journal.clone();
            if r.after(self.now, &input, &mut out) {
                self.recorded.push(Vec::new());
            }
            // Kept in the output for the tests that read it.
            out.journal = header;
            if let Some(j) = self.recorded.last_mut() {
                j.push(shown(&mut out));
            }
        }
        out
    }

    pub fn feed(&mut self, input: Input) -> &Output {
        self.now += 0.001;
        let out = self.handle(input);
        self.outs.push(out);
        self.outs.last().unwrap()
    }

    /// Tick the clock to `ut` ([`tick_to`]), keeping what it sent. A
    /// journaled session records each tick and each answer to the ground
    /// asked for.
    pub fn tick_to(&mut self, ut: f64) -> &Output {
        if self.recorder.is_none() {
            let out = tick_to(&mut self.core, &mut self.now, ut);
            self.outs.push(out);
            return self.outs.last().unwrap();
        }
        let mut all = Output::default();
        while self.core.ut() < ut - 1e-9 {
            let tick = self.core.tick();
            self.now += STEP;
            let out = self.handle(Input::Tick);
            self.answer_terrain(&out);
            merge(&mut all, out);
            if self.core.tick() == tick {
                break;
            }
        }
        self.outs.push(all);
        self.outs.last().unwrap()
    }

    /// KSP's answer to every `TerrainWanted` in `out`, as
    /// [`super::answer_terrain`] gives it, recorded.
    fn answer_terrain(&mut self, out: &Output) {
        for (_, m) in &out.control {
            let Some(cp::server_to_client::Kind::TerrainWanted(w)) = &m.kind else { continue };
            let id = u32::MAX - w.request_id;
            let quads = super::flat_quads(w, self.core.bodies(), 0.0);
            let command = cp::Command { id, op: Some(cp::command::Op::TerrainQuads(quads)) };
            let answer = self.handle(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(command)) }));
            let ok = answer.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.id == id && r.status == cp::Status::Ok as i32));
            assert!(ok, "the server took the ground it asked for");
        }
    }

    pub fn control(&mut self, kind: cp::client_to_server::Kind) -> &Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    pub fn topic(&mut self, kind: tp::client_message::Kind) -> &Output {
        self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }))
    }

    /// A report that does not say is based on the last directive the
    /// server sent: the mod holds every one it is sent.
    pub fn based(&self, mut op: cp::command::Op) -> cp::command::Op {
        if let cp::command::Op::StructureChanged(r) = &mut op {
            if r.based_on == 0 {
                r.based_on = self
                    .outs
                    .iter()
                    .flat_map(|o| &o.control)
                    .filter_map(|(_, m)| match &m.kind {
                        Some(cp::server_to_client::Kind::SetEditorCraft(c)) => Some(c.directive),
                        _ => None,
                    })
                    .last()
                    .unwrap_or(0);
            }
        }
        op
    }

    pub fn command(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let op = self.based(op);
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

    pub fn ui(&mut self, op: Op) {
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

    /// A topic command's result, whatever it is.
    pub fn ui_result(&mut self, op: Op) -> tp::CommandResult {
        let id = self.next;
        self.next += 1;
        let out = self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        out.topics
            .iter()
            .flat_map(|(_, m)| &m.events)
            .find_map(|e| match &e.kind {
                Some(Ev::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a command result")
    }

    pub fn transcript(&self) -> String {
        self.outs.iter().map(|o| format!("{:?}\n{:?}\n", o.control, o.topics)).collect()
    }
}


/// Builds a craft in the editor from `(part, parent)` with a report after
/// every part, and returns the document's part ids.
pub fn build(s: &mut Session, name: &str, parts: &[(&str, Option<usize>)]) -> Vec<u32> {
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


impl Session {
    pub fn doc(&self) -> nova_server::craft::CraftDoc {
        self.core.world().editor.clone().expect("an open document")
    }

    /// The last thing the editor was told to hold.
    pub fn told(&self) -> cp::SetEditorCraft {
        self.outs
            .iter()
            .flat_map(|o| &o.control)
            .filter_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::SetEditorCraft(c)) => Some(c.clone()),
                _ => None,
            })
            .last()
            .expect("a SetEditorCraft directive")
    }

    /// Report what the stand-in editor holds, as the mod does after any
    /// change.
    pub fn report(&mut self, e: &mut Editor) {
        let answer = self.command(cp::command::Op::StructureChanged(e.report())).editor.expect("ids");
        e.take_ids(&answer.part_ids).unwrap();
    }

    /// What the mod does when told what to hold: hold it, and report.
    pub fn follow(&mut self, e: &mut Editor) {
        let told = self.told();
        e.hold(&told);
        self.report(e);
    }

    pub fn status(&mut self, op: cp::command::Op) -> cp::Status {
        let op = self.based(op);
        let id = self.next;
        self.next += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        let status = out
            .control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.status),
                _ => None,
            })
            .expect("a command result");
        cp::Status::try_from(status).unwrap()
    }
}

/// A session in the editor with an empty document and the stand-in editor.
pub fn editing(name: &str) -> (Session, Editor) {
    editing_with(name, Catalog::builtin().clone())
}

/// [`editing`] on another catalogue.
pub fn editing_with(name: &str, catalog: Catalog) -> (Session, Editor) {
    let mut s = Session::new(name, catalog);
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    assert!(s.told().parts.is_empty(), "entering the editor, it is told to hold the new, empty craft");
    (s, Editor::new(name))
}


pub fn last_craft(s: &Session) -> tp::EditorCraft {
    s.outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter().rev())
        .flat_map(|(_, m)| m.events.iter().rev())
        .find_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::EditorCraft(c)) => Some(c.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("an EDITOR_CRAFT frame")
}

pub fn subscribe_craft(s: &mut Session) {
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 77, topic: Some(tp::TopicRef { kind: TopicKind::EditorCraft as i32, id: 0 }) }));
}


/// Builds a craft in the editor from `(part, joint)`, each part placed so
/// that its node meets its parent's, unturned: `joint` is `(parent, the
/// parent's node, the part's own node)`, by node id, and `None` for the
/// root. A report after every part; returns the document's part ids.
pub fn build_on_nodes(s: &mut Session, name: &str, parts: &[(&str, Option<(usize, &str, &str)>)]) -> Vec<u32> {
    use nova_proto::save as pb;
    let catalog = s.core.catalog().clone();
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
    let mut e = Editor::new(name);
    let mut keys: Vec<Key> = Vec::new();
    let mut at: Vec<[f64; 3]> = Vec::new();
    let mut ids = Vec::new();
    for (part, joint) in parts {
        let (key, position, attachment) = match joint {
            None => (e.pick(part), [0.0; 3], None),
            Some((parent, parent_node, own_node)) => {
                let pdef = catalog.part(&parts[*parent].0).expect("the parent's definition");
                let cdef = catalog.part(part).expect("the part's definition");
                let (pi, pn) = pdef.node(parent_node).expect("the parent's node");
                let (ci, cn) = cdef.node(own_node).expect("the part's node");
                let p = at[*parent];
                let position = [0, 1, 2].map(|k| p[k] + pn.position[k] - cn.position[k]);
                let attachment = pb::Attachment { parent_node_index: pi as i32, child_node_index: ci as i32, ..Default::default() };
                (e.add(part, keys[*parent]), position, Some(attachment))
            }
        };
        e.place(key, position.map(|v| v as f32), attachment);
        keys.push(key);
        at.push(position);
        let answer = s.command(cp::command::Op::StructureChanged(e.report())).editor.expect("ids");
        e.take_ids(&answer.part_ids).unwrap();
        ids = answer.part_ids;
    }
    ids
}

/// The fixture catalogue with its solar panel made one that unfolds in
/// half a second, folded a shape of its own: the panel at half its size
/// (a part that changes shape, aero Decision 12, AERO-4).
pub fn dart_catalog() -> Catalog {
    use nova_server::catalog::{DeployDef, PartDef};
    use nova_server::meshes::ShapeKey;
    use std::sync::Arc;
    let mut catalog = Catalog::builtin().clone();
    let mut panel = PartDef::clone(catalog.part("solarPanel").unwrap());
    panel.solar.as_mut().unwrap().deploy = Some(DeployDef { animation: "deploy".into(), retractable: true, seconds: Some(0.5) });
    let mut folded = PartDef::clone(&panel).shape(ShapeKey::Fixed).expect("the panel has a shape").as_ref().clone();
    for v in &mut folded.vertices {
        *v = v.map(|c| c * 0.5);
    }
    panel.shapes.insert(ShapeKey::Folded, Arc::new(folded));
    catalog.insert_part_for_test(Arc::new(panel));
    catalog
}

/// Builds the dart in the editor: a nose cone on a monopropellant tank
/// (full, never drawn on: ballast forward) on a probe core, on a tank and
/// an engine, with four fins at 90° round the engine (cruciform: stable in
/// pitch and in yaw) and a solar panel low on the tank between two fins,
/// aft of the centre of mass, as KSP's editor places them
/// (fixtures/make_models.py: each part's origin at its middle). On
/// [`dart_catalog`] the panel unfolds.
pub fn build_dart(s: &mut Session) {
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    s.command(cp::command::Op::NewCraft(cp::NewCraft {}));
    let mut e = Editor::new("Dart");
    let probe = e.pick("probeCore");
    // Ballast forward: a monopropellant tank, full and never drawn on.
    let ballast = e.add("monoTank", probe);
    e.place(ballast, [0.0, 0.6, 0.0], None);
    let nose = e.add("fixtureNoseCone", ballast);
    e.place(nose, [0.0, 1.2, 0.0], None);
    let tank = e.add("boosterTank", probe);
    e.place(tank, [0.0, -1.7, 0.0], None);
    let engine = e.add("boosterEngine", tank);
    e.place(engine, [0.0, -3.8, 0.0], None);
    // A fin's span is along its −X: one as it is on the −X side, the
    // others turned about Y so that the span points out of the engine.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    for (at, turn) in [
        ([-0.625, -4.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        ([0.625, -4.0, 0.0], [0.0, 1.0, 0.0, 0.0]),
        ([0.0, -4.0, 0.625], [0.0, half, 0.0, half]),
        ([0.0, -4.0, -0.625], [0.0, -half, 0.0, half]),
    ] {
        let fin = e.add("fixtureFin", engine);
        e.place(fin, at, None);
        e.rotate(fin, turn);
    }
    let panel = e.add("solarPanel", tank);
    e.place(panel, [0.442, -2.4, 0.442], None);
    s.report(&mut e);
}

/// Where the session's core keeps its saves.
pub fn saves_dir(s: &Session) -> PathBuf {
    s.dir.join("saves")
}
