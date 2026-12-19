//! The black box (docs/superpowers/specs/2026-12-19-black-box-design.md):
//! a journal starts at every load with the state the core carries across
//! it, and replaying it through a restored core gives every output the run
//! that recorded it gave, on any number of workers.

mod common;

use nova_proto::control as cp;
use nova_server::catalog::Catalog;
use nova_server::journal::{pj, recorded_config, Replay};

use common::session::{self, data_dir, shown, Session};

/// The kinds of load that began each journal.
fn kinds(journals: &[Vec<pj::Record>]) -> Vec<pj::LoadKind> {
    journals
        .iter()
        .map(|j| match &j[0].kind {
            Some(pj::record::Kind::Header(h)) => h.kind(),
            _ => panic!("a journal that does not start with its header"),
        })
        .collect()
}

/// Run `script` on a journaled session ([`Session::new_journaled`]), then
/// replay every journal it recorded, from its header, in a scratch data
/// directory: each replayed output must be the recorded one for the same
/// input. Done with the resource simulations on one worker and on four,
/// each replayed on the other count. The journals of the last run.
fn record_and_replay(name: &str, catalog: impl Fn() -> Catalog, script: impl Fn(&mut Session)) -> Vec<Vec<pj::Record>> {
    let mut last = Vec::new();
    for (workers, replay_workers) in [(1, 4), (4, 1)] {
        let mut s = Session::new_journaled(&format!("{name}-{workers}"), catalog(), workers);
        script(&mut s);
        let journals = std::mem::take(&mut s.recorder.as_mut().unwrap().sink.journals);
        assert_eq!(journals.len(), s.recorded.len());
        for (j, (records, recorded)) in journals.iter().zip(&s.recorded).enumerate() {
            let Some(pj::record::Kind::Header(header)) = &records[0].kind else { panic!("journal {j} has no header") };
            let cfg = recorded_config(header.config.as_ref().expect("the header's config"), data_dir(&format!("{name}-{workers}-replay-{j}")));
            let mut replay = Replay::open(records.clone(), cfg).unwrap_or_else(|e| panic!("journal {j} ({:?}) does not open: {e}", header.kind()));
            replay.core_mut().set_sim_workers(replay_workers);
            assert_eq!(replay.remaining(), recorded.len(), "journal {j}: an input for each output");
            for (i, expected) in recorded.iter().enumerate() {
                let input = match &records[i + 1].kind {
                    Some(pj::record::Kind::Input(input)) => input.clone(),
                    _ => unreachable!(),
                };
                let mut out = replay.step().expect("an input left");
                let got = shown(&mut out);
                if got != *expected {
                    let at = got.bytes().zip(expected.bytes()).position(|(a, b)| a != b).unwrap_or(got.len().min(expected.len()));
                    let from = at.saturating_sub(300);
                    panic!(
                        "{name}, {workers} worker(s): journal {j} ({:?}), input {i} ({input:?}) replays differently at byte {at}:\nrecorded …{}\nreplayed …{}",
                        header.kind(),
                        &expected[from..(at + 300).min(expected.len())],
                        &got[from..(at + 300).min(got.len())],
                    );
                }
            }
            assert_eq!(replay.remaining(), 0);
        }
        last = journals;
    }
    last
}

fn new_game(s: &mut Session) {
    s.command(cp::command::Op::NewGame(cp::NewGame::default()));
}

/// What KSP reports of the dart's booster: its thrust transform at its
/// base, exhausting down its stack (a catalogue change the journals carry).
fn report_geometry(s: &mut Session) {
    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    s.command(cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry {
        parts: vec![cp::PartGeometry { name: "boosterEngine".into(), thrusts: vec![cp::Nozzle { position: v(0.0, 0.0, -0.5), direction: v(0.0, 0.0, -1.0) }], ..Default::default() }],
        meshes: vec![],
    }));
}

/// The fixture's dart launched from its pad: its id.
fn launch_dart(s: &mut Session) -> u32 {
    s.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() })).vessel
}

/// The player's throttle and a little pitch, from the next tick.
fn throttle(s: &mut Session, throttle: f64) {
    let sample = common::controls(&s.core, [0.05, 0.0, 0.0, 0.0, 0.0, 0.0], throttle);
    s.feed(sample);
}

fn tick_for(s: &mut Session, seconds: f64) {
    let ut = s.core.ut() + seconds;
    s.tick_to(ut);
}

fn stage(s: &mut Session) {
    s.command(cp::command::Op::Stage(cp::Stage {}));
}

/// The active vessel is in the server's physics, off the ground.
fn assert_flying(s: &Session) {
    let v = s.core.world().active_vessel;
    assert!(s.core.physics().holds(v), "the vessel is in the physics");
    assert!(!s.core.world().vessels[&v].landed(), "the vessel flies");
}

/// A new game, KSP's geometry of the booster, the dart launched, staged at
/// full throttle and flown `seconds`.
fn ascent(s: &mut Session, seconds: f64) {
    new_game(s);
    report_geometry(s);
    launch_dart(s);
    tick_for(s, 1.0);
    stage(s);
    throttle(s, 1.0);
    tick_for(s, seconds);
}

fn builtin() -> Catalog {
    Catalog::builtin().clone()
}

#[test]
fn new_game_replays() {
    let journals = record_and_replay("journal-new-game", builtin, |s| {
        ascent(s, 5.0);
        assert_flying(s);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame]);
}

/// Review focus: a quickload during a powered flight in physics, the
/// bodies built again after the load.
#[test]
fn quickload_in_flight_replays() {
    let journals = record_and_replay("journal-quickload", builtin, |s| {
        ascent(s, 3.0);
        assert_flying(s);
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        throttle(s, 0.6);
        tick_for(s, 3.0);
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        throttle(s, 1.0);
        tick_for(s, 10.0);
        assert_flying(s);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload]);
}

#[test]
fn load_replays() {
    let journals = record_and_replay("journal-load", builtin, |s| {
        new_game(s);
        report_geometry(s);
        launch_dart(s);
        tick_for(s, 2.0);
        s.command(cp::command::Op::SaveAs(cp::SaveAs { name: "named".into() }));
        stage(s);
        throttle(s, 1.0);
        tick_for(s, 2.0);
        s.command(cp::command::Op::LoadGame(cp::LoadGame { name: "named".into() }));
        stage(s);
        throttle(s, 0.8);
        tick_for(s, 3.0);
        assert_flying(s);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Load]);
}

#[test]
fn resume_replays() {
    // A game left in flight: its persistent save.
    let mut earlier = Session::new("journal-resume-earlier", builtin());
    launch_dart(&mut earlier);
    earlier.tick_to(2.0);
    earlier.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
    let persistent = std::fs::read(earlier.core.data_dir().join("saves/persistent.nvs")).expect("the persistent save");
    let journals = record_and_replay("journal-resume", builtin, |s| {
        report_geometry(s);
        let saves = s.core.data_dir().join("saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("persistent.nvs"), &persistent).unwrap();
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        tick_for(s, 0.5);
        stage(s);
        throttle(s, 1.0);
        tick_for(s, 3.0);
        assert_flying(s);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::Resume]);
}

#[test]
fn revert_launch_replays() {
    let journals = record_and_replay("journal-revert-launch", builtin, |s| {
        ascent(s, 3.0);
        s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
        tick_for(s, 1.0);
        stage(s);
        throttle(s, 1.0);
        tick_for(s, 3.0);
        assert_flying(s);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::RevertLaunch]);
}

#[test]
fn revert_editor_replays() {
    let journals = record_and_replay("journal-revert-editor", builtin, |s| {
        new_game(s);
        report_geometry(s);
        session::build(s, "Doc", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
        s.command(cp::command::Op::Launch(cp::Launch::default()));
        tick_for(s, 1.0);
        throttle(s, 1.0);
        s.command(cp::command::Op::Stage(cp::Stage {}));
        tick_for(s, 2.0);
        let v = s.core.world().active_vessel;
        assert!(s.core.physics().holds(v), "the document's vessel is in the physics");
        s.command(cp::command::Op::RevertToEditor(cp::RevertToEditor {}));
        s.command(cp::command::Op::Undo(cp::Undo {}));
        s.command(cp::command::Op::Undo(cp::Undo {}));
        assert_eq!(s.core.world().editor.as_ref().map(|d| d.parts.len()), Some(1), "two steps undone");
        s.command(cp::command::Op::Launch(cp::Launch::default()));
        tick_for(s, 2.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::RevertEditor]);
}

#[test]
fn refused_load_starts_no_journal() {
    let journals = record_and_replay("journal-refused", builtin, |s| {
        ascent(s, 1.0);
        assert_eq!(s.status(cp::command::Op::LoadGame(cp::LoadGame { name: "nothing".into() })), cp::Status::Unavailable);
        tick_for(s, 1.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame], "the refused load began none");
    // The inputs after it went on in the journal of the new game: its last
    // is a tick after the refused load.
    let inputs: Vec<&pj::Input> = journals[0]
        .iter()
        .filter_map(|r| match &r.kind {
            Some(pj::record::Kind::Input(i)) => Some(i),
            _ => None,
        })
        .collect();
    let refused = inputs
        .iter()
        .position(|i| matches!(&i.kind, Some(pj::input::Kind::Control(c)) if matches!(&c.kind, Some(cp::client_to_server::Kind::Command(cmd)) if matches!(cmd.op, Some(cp::command::Op::LoadGame(_))))))
        .expect("the refused load is in the journal");
    assert!(inputs[refused + 1..].iter().any(|i| matches!(i.kind, Some(pj::input::Kind::Tick(_)))), "ticks after it");
}

#[test]
fn journal_off_builds_no_header() {
    let mut s = Session::new("journal-off", builtin());
    launch_dart(&mut s);
    s.tick_to(1.0);
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    s.command(cp::command::Op::NewGame(cp::NewGame::default()));
    assert!(s.outs.iter().all(|o| o.journal.is_none()), "no load built a header");
}

/// The clock runs at the main menu (a control client is connected): ticks
/// before any game, so that the world entered is not the one a fresh core
/// holds.
fn idle_at_menu(s: &mut Session) {
    report_geometry(s);
    for _ in 0..25 {
        s.now += common::session::STEP;
        s.feed(nova_server::core::Input::Tick);
    }
}

/// A game entered with no persistent save to resume starts fresh, as a new
/// game: a journal begins (NEW_GAME, nothing read). A file left in the
/// replay's own directory changes nothing.
#[test]
fn fresh_entry_replays() {
    let journals = record_and_replay("journal-fresh-entry", builtin, |s| {
        idle_at_menu(s);
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
        launch_dart(s);
        tick_for(s, 1.0);
        stage(s);
        throttle(s, 1.0);
        tick_for(s, 2.0);
        assert_flying(s);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame]);
    assert!(matches!(&journals[0][0].kind, Some(pj::record::Kind::Header(h)) if h.save.is_empty()), "nothing was read");
    // Replayed where a persistent save is waiting, the entry is still fresh.
    let Some(pj::record::Kind::Header(header)) = &journals[0][0].kind else { unreachable!() };
    let dir = data_dir("journal-fresh-entry-planted");
    std::fs::create_dir_all(dir.join("saves")).unwrap();
    let mut other = Session::new("journal-fresh-entry-other", builtin());
    launch_dart(&mut other);
    other.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    std::fs::copy(other.core.data_dir().join("saves/quicksave.nvs"), dir.join("saves/persistent.nvs")).unwrap();
    let mut replay = Replay::open(journals[0].clone(), recorded_config(header.config.as_ref().unwrap(), dir)).unwrap();
    replay.step();
    assert!(replay.core().world().vessels.is_empty(), "the entry did not resume the file in the replay's directory");
}

/// A corrupt persistent save: the game starts fresh with a notice, and the
/// journal (RESUME) carries the bytes that could not be read, so that the
/// replay gives the notice too.
#[test]
fn corrupt_persistent_replays() {
    let journals = record_and_replay("journal-corrupt-persistent", builtin, |s| {
        idle_at_menu(s);
        let saves = s.core.data_dir().join("saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("persistent.nvs"), b"\xff\xffnot a save").unwrap();
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
        let noticed = s.outs.last().unwrap().control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Notice(_))));
        assert!(noticed, "the player is told the save could not be loaded");
        launch_dart(s);
        tick_for(s, 1.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::Resume]);
    assert!(matches!(&journals[0][0].kind, Some(pj::record::Kind::Header(h)) if h.save == b"\xff\xffnot a save"), "the bytes read");
}

// ---- The replay's tracer ------------------------------------------------

use nova_server::trace::{to_json_line, Subsystem, TraceRecord, Tracer};

/// Run `script` on a journaled session on one worker: its journals.
fn record(name: &str, script: impl Fn(&mut Session)) -> Vec<Vec<pj::Record>> {
    let mut s = Session::new_journaled(name, builtin(), 1);
    script(&mut s);
    std::mem::take(&mut s.recorder.as_mut().unwrap().sink.journals)
}

/// A journal replayed on `workers` with `tracer`: each output as
/// [`shown`] gives it with its trace taken out, the trace records, and
/// for each output the core's tick after it.
fn replay_traced(name: &str, records: &[pj::Record], workers: usize, tracer: Option<Tracer>) -> (Vec<String>, Vec<TraceRecord>, Vec<u64>) {
    let Some(pj::record::Kind::Header(header)) = &records[0].kind else { panic!("no header") };
    let cfg = recorded_config(header.config.as_ref().unwrap(), data_dir(name));
    let mut replay = Replay::open(records.to_vec(), cfg).unwrap();
    replay.core_mut().set_sim_workers(workers);
    replay.core_mut().set_tracer(tracer);
    let (mut shown_outs, mut trace, mut ticks) = (Vec::new(), Vec::new(), Vec::new());
    while let Some(mut out) = replay.step() {
        trace.extend(std::mem::take(&mut out.trace));
        shown_outs.push(shown(&mut out));
        ticks.push(replay.core().tick());
    }
    (shown_outs, trace, ticks)
}

fn every_subsystem() -> Tracer {
    Tracer::new(Subsystem::ALL.into_iter().collect(), None)
}

/// The quickload in flight of [`quickload_in_flight_replays`], recorded.
fn quickload_in_flight(s: &mut Session) {
    ascent(s, 3.0);
    s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    throttle(s, 0.6);
    tick_for(s, 3.0);
    s.command(cp::command::Op::Quickload(cp::Quickload {}));
    throttle(s, 1.0);
    tick_for(s, 10.0);
}

/// Black box design, Tests: a replay with every subsystem traced gives the
/// outputs one with none gives.
#[test]
fn tracing_changes_nothing() {
    let journals = record("trace-unchanged", quickload_in_flight);
    for (j, records) in journals.iter().enumerate() {
        let (plain, none, _) = replay_traced(&format!("trace-unchanged-plain-{j}"), records, 1, None);
        let (traced, trace, _) = replay_traced(&format!("trace-unchanged-traced-{j}"), records, 1, Some(every_subsystem()));
        assert!(none.is_empty(), "no tracer, no records");
        assert!(!trace.is_empty(), "journal {j}: the traced replay made records");
        assert_eq!(plain.len(), traced.len());
        for (i, (a, b)) in plain.iter().zip(&traced).enumerate() {
            assert!(a == b, "journal {j}, output {i} differs when traced");
        }
    }
}

/// The two-stage fixture launched, its booster fired, then its decoupler.
fn staged_decoupler(s: &mut Session) {
    new_game(s);
    report_geometry(s);
    s.command(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), ..Default::default() }));
    tick_for(s, 1.0);
    stage(s);
    throttle(s, 1.0);
    tick_for(s, 2.0);
    stage(s);
    tick_for(s, 1.0);
}

#[test]
fn structure_trace_names_the_separation() {
    let journals = record("trace-separation", staged_decoupler);
    assert_eq!(journals.len(), 1);
    let records = &journals[0];
    let structure = Tracer::new([Subsystem::Structure].into(), None);
    let (outs, trace, ticks) = replay_traced("trace-separation-replay", records, 1, Some(structure));
    assert!(trace.iter().all(|r| r.subsystem == Subsystem::Structure), "only what was asked for");
    let separations: Vec<&TraceRecord> = trace.iter().filter(|r| r.kind == "separate").collect();
    assert_eq!(separations.len(), 1, "one separation: {separations:?}");
    let r = separations[0];
    // The decoupler: the part the new piece is rooted at (its joint to its
    // parent is the one cut, the fixture saying nothing of its nodes).
    let directive = outs.iter().position(|o| o.contains("Separate(Separate {")).expect("a Separate directive");
    assert_eq!(r.tick, ticks[directive], "stamped with the tick of the output carrying the directive");
    let Some(pj::record::Kind::Header(header)) = &records[0].kind else { unreachable!() };
    let mut replay = Replay::open(records.clone(), recorded_config(header.config.as_ref().unwrap(), data_dir("trace-separation-world"))).unwrap();
    while replay.step().is_some() {}
    let decoupler = replay
        .core()
        .world()
        .vessels
        .values()
        .flat_map(|v| v.parts.iter())
        .find(|p| p.name == "decoupler")
        .expect("the decoupler")
        .id;
    assert_eq!(r.data["part"], decoupler, "{}", to_json_line(r));
    assert_eq!(r.data["reason"], "staged");
    let pieces = r.data["pieces"].as_array().expect("the pieces");
    assert_eq!(pieces.len(), 2);
    assert!(pieces[1]["parts"].as_array().unwrap().iter().any(|p| *p == decoupler), "the new piece holds the decoupler");
    // And the directive is summarised.
    assert!(trace.iter().any(|d| d.kind == "directive" && d.data["directive"] == "separate" && d.tick == r.tick));
}

/// Black box design: trace files are the same bytes on any number of
/// workers.
#[test]
fn trace_is_the_same_on_any_workers() {
    let journals = record("trace-workers", |s| {
        staged_decoupler(s);
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        tick_for(s, 1.0);
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        tick_for(s, 2.0);
    });
    for (j, records) in journals.iter().enumerate() {
        let lines = |workers: usize| -> Vec<String> {
            let (_, trace, _) = replay_traced(&format!("trace-workers-{j}-{workers}"), records, workers, Some(every_subsystem()));
            trace.iter().map(to_json_line).collect()
        };
        let one = lines(1);
        assert!(!one.is_empty(), "journal {j} traced something");
        assert_eq!(one, lines(4), "journal {j}");
    }
}
