//! The black box (docs/superpowers/specs/2026-12-19-black-box-design.md):
//! a journal starts at every load with the state the core carries across
//! it, and replaying it through a restored core gives every output the run
//! that recorded it gave, on any number of workers.

mod common;

use nova_proto::control as cp;
use nova_server::catalog::Catalog;
use nova_server::journal::{pj, recorded_config, Replay};
use nova_server::rules::Rules;

use common::session::{self, data_dir, shown, Session};

/// A flight on ground the server makes (`made_ground`) replays to the same
/// bytes, on another number of workers too: from a new game, from a
/// quickload in flight low over the ground, and from a load standing on it.
/// The journal holds none of the ground.
#[test]
fn a_flight_on_made_ground_replays() {
    let journals = record_and_replay_on("journal-made-ground", Rules::default(), true, builtin, |s| {
        new_game(s);
        report_geometry(s);
        let place = cp::SurfacePlace { site: String::new(), body: 1, latitude: 0.1, longitude: -1.2, altitude: 0.0 };
        s.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        tick_for(s, 1.0);
        stage(s);
        throttle(s, 1.0);
        tick_for(s, 2.0);
        s.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
        tick_for(s, 1.0);
        s.command(cp::command::Op::Quickload(cp::Quickload::default()));
        throttle(s, 0.0);
        tick_for(s, 12.0);
        assert!(s.core.physics().terrain_quads_held() > 0, "ground was made");
        s.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
        s.command(cp::command::Op::Quickload(cp::Quickload::default()));
        tick_for(s, 1.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload, pj::LoadKind::Quickload]);
    for j in &journals {
        let Some(pj::record::Kind::Header(h)) = &j[0].kind else { panic!("no header") };
        assert!(h.config.as_ref().unwrap().nova_terrain);
        let c = h.carried.as_ref().unwrap();
        assert!(c.terrain.is_empty() && c.physics.as_ref().unwrap().quads.is_empty(), "no made ground in the journal");
    }
}

/// So does a flight that begins on the floor of the Mun's cave and leaves
/// it by the skylight, loaded in it standing and in flight.
#[test]
fn a_flight_out_of_the_cave_replays() {
    let journals = record_and_replay_on("journal-cave", Rules::default(), true, builtin, |s| {
        new_game(s);
        report_geometry(s);
        // Under the skylight the ground is the cave's floor.
        let (latitude, longitude) = (nova_terrain::MUN_CAVE_LATITUDE.to_radians(), nova_terrain::MUN_CAVE_LONGITUDE.to_radians());
        let place = cp::SurfacePlace { site: String::new(), body: 2, latitude, longitude, altitude: 0.0 };
        let v = s.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true })).vessel;
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        tick_for(s, 1.0);
        let deep = |s: &Session| {
            let terrain = s.core.physics().terrain(2).unwrap().clone();
            let plain = terrain.height([(latitude + 5e-4).cos() * longitude.cos(), (latitude + 5e-4).cos() * longitude.sin(), (latitude + 5e-4).sin()]);
            let p = s.core.world().vessels[&v].kinematics.position;
            200_000.0 + plain - p.iter().map(|x| x * x).sum::<f64>().sqrt()
        };
        assert!(deep(s) > 30.0, "it stands in the cave, {} m down", deep(s));
        s.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
        s.command(cp::command::Op::Quickload(cp::Quickload::default()));
        tick_for(s, 0.5);
        stage(s);
        throttle(s, 1.0);
        tick_for(s, 0.5);
        s.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
        s.command(cp::command::Op::Quickload(cp::Quickload::default()));
        assert!(deep(s) > 20.0, "it is still in the cave, {} m down", deep(s));
        tick_for(s, 6.0);
        assert!(deep(s) < 0.0, "it flew out, {} m down", deep(s));
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload, pj::LoadKind::Quickload]);
}

/// So does a flight on ground that is changed under it: with a change in the
/// save it goes back to, one after it, and one on its way as it goes back.
#[test]
fn a_flight_on_changed_ground_replays() {
    let journals = record_and_replay_on("journal-edits", Rules::default(), true, builtin, |s| {
        new_game(s);
        report_geometry(s);
        let (latitude, longitude) = (0.3, 0.7);
        let place = cp::SurfacePlace { site: String::new(), body: 2, latitude, longitude, altitude: 0.0 };
        s.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        tick_for(s, 1.0);
        let raise = |s: &mut Session, height_m: f64| {
            let shape = Some(cp::dev_terrain_edit::Shape::Mound(cp::TerrainMound { radius_m: 60.0, height_m }));
            let r = s.command(cp::command::Op::DevTerrainEdit(cp::DevTerrainEdit { body: 2, latitude, longitude, shape }));
            assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        };
        let edits = |s: &Session| s.core.world().terrain_edits.get(&2).map_or(0, Vec::len);
        raise(s, 12.0);
        tick_for(s, 2.0);
        assert_eq!(edits(s), 1);
        s.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
        raise(s, 5.0);
        tick_for(s, 2.0);
        assert_eq!(edits(s), 2);
        raise(s, 6.0);
        s.command(cp::command::Op::Quickload(cp::Quickload::default()));
        assert_eq!(edits(s), 1);
        tick_for(s, 1.0);
        raise(s, 7.0);
        tick_for(s, 2.0);
        assert_eq!(edits(s), 2);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload]);
}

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
    record_and_replay_by(name, Rules::default(), catalog, script)
}

/// [`record_and_replay`] of a run with the game's rules relaxed as `rules`
/// says; the replay is told nothing of them but what the header holds.
fn record_and_replay_by(name: &str, rules: Rules, catalog: impl Fn() -> Catalog, script: impl Fn(&mut Session)) -> Vec<Vec<pj::Record>> {
    record_and_replay_on(name, rules, false, catalog, script)
}

/// [`record_and_replay_by`], on Nova's own planets if `nova_terrain`: the
/// replay is told that by the header alone, too.
fn record_and_replay_on(name: &str, rules: Rules, nova_terrain: bool, catalog: impl Fn() -> Catalog, script: impl Fn(&mut Session)) -> Vec<Vec<pj::Record>> {
    let mut last = Vec::new();
    for (workers, replay_workers) in [(1, 4), (4, 1)] {
        let mut s = Session::new_journaled_on(&format!("{name}-{workers}"), catalog(), workers, rules, nova_terrain);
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

/// A launch site's scenery (architecture §5.10): offered, asked for and sent
/// in one journal, and what the server has of it carried into the next,
/// where the same offer is asked nothing for.
#[test]
fn scenery_replays() {
    let journals = record_and_replay("journal-scenery", builtin, |s| {
        let wanted = |s: &Session| {
            s.outs.iter().flat_map(|o| &o.control).filter(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::SceneryWanted(_)))).count()
        };
        ascent(s, 1.0);
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        let site = s.core.catalog().site("LaunchPad").expect("the pad").clone();
        let body = s.core.bodies().bodies().iter().find(|b| b.id.0 == site.body).expect("the site's body").clone();
        let scenery = nova_scripted_client::ground::site_scenery(&body, &site);
        let offer = cp::command::Op::OfferScenery(cp::OfferScenery { site: scenery.site.clone(), name: scenery.name.clone() });
        s.command(offer.clone());
        assert_eq!(wanted(s), 1);
        s.command(cp::command::Op::Scenery(scenery));
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        s.command(offer);
        assert_eq!(wanted(s), 1, "it has it");
        tick_for(s, 1.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload]);
}

/// A journal of a server whose client steps the clock: the replay tells the
/// UI the same clock.
#[test]
fn a_stepped_clock_replays() {
    let journals = record_and_replay("journal-stepped", builtin, |s| {
        s.core.set_lockstep(true);
        ascent(s, 2.0);
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        tick_for(s, 1.0);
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

/// A craft file saved before the load is opened after it: the journal
/// carries the craft files, and the replay, in a data directory that
/// started empty, opens the same craft.
#[test]
fn craft_file_from_before_the_load_replays() {
    let mut earlier = Session::new("journal-craft-file-earlier", builtin());
    report_geometry(&mut earlier);
    session::build(&mut earlier, "Doc", &[("probeCore", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    assert_eq!(earlier.status(cp::command::Op::SaveCraft(cp::SaveCraft { name: "Doc".into() })), cp::Status::Ok);
    launch_dart(&mut earlier);
    earlier.tick_to(1.0);
    earlier.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
    let persistent = std::fs::read(earlier.core.data_dir().join("saves/persistent.nvs")).expect("the persistent save");
    let craft = std::fs::read(earlier.core.data_dir().join("crafts/Doc.nvc")).expect("the craft file");
    let journals = record_and_replay("journal-craft-file", builtin, |s| {
        report_geometry(s);
        let dir = s.core.data_dir().to_path_buf();
        std::fs::create_dir_all(dir.join("saves")).unwrap();
        std::fs::create_dir_all(dir.join("crafts")).unwrap();
        std::fs::write(dir.join("saves/persistent.nvs"), &persistent).unwrap();
        std::fs::write(dir.join("crafts/Doc.nvc"), &craft).unwrap();
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
        assert_eq!(s.status(cp::command::Op::OpenCraft(cp::OpenCraft { name: "Doc".into() })), cp::Status::Ok);
        s.command(cp::command::Op::Launch(cp::Launch::default()));
        tick_for(s, 1.0);
        throttle(s, 1.0);
        stage(s);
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

/// A crew's loss, its revert and the loading of a save with the dead in it
/// replay by the rules the run was played by (`--debug`), which the roster
/// each desired world carries shows.
#[test]
fn the_rules_of_the_run_replay() {
    use nova_server::world::Fate;
    for immortal_crew in [false, true] {
        let name = format!("journal-rules-{immortal_crew}");
        let journals = record_and_replay_by(&name, Rules { immortal_crew }, builtin, |s| {
            new_game(s);
            session::build(s, "Crewed", &[("crewPod", None)]);
            let lost = s.command(cp::command::Op::Launch(cp::Launch::default())).vessel;
            tick_for(s, 1.0);
            assert_eq!(s.core.world().available_crew().len(), 2, "two aboard");
            // A save from another server, by the real rules, with one dead.
            let mut world = s.core.world().clone();
            world.roster.iter_mut().find(|k| k.name == "Bob Kerman").unwrap().fate = Fate::Dead;
            std::fs::write(session::saves_dir(s).join("old.nvs"), nova_server::save::encode(&world)).unwrap();
            s.command(cp::command::Op::BelowTerrain(cp::BelowTerrain { vessel: lost }));
            tick_for(s, 0.5);
            let dead = |s: &Session| s.core.world().roster.iter().filter(|k| k.fate == Fate::Dead).count();
            assert_eq!(dead(s) == 0, immortal_crew, "those aboard");
            s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
            tick_for(s, 0.5);
            s.command(cp::command::Op::LoadGame(cp::LoadGame { name: "old".into() }));
            tick_for(s, 0.5);
            assert_eq!(dead(s) == 0, immortal_crew, "those of the save");
        });
        assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::RevertLaunch, pj::LoadKind::Load]);
    }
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

/// The game just entered has a new game's kerbals (CREW-1) and KSP was told
/// of each, so a replay that lost them would not give the same outputs.
fn assert_new_games_kerbals(s: &Session) {
    let roster = &s.core.world().roster;
    assert!(!roster.is_empty());
    assert_eq!(*roster, nova_server::world::World::new_game("Nova").roster);
    let told = s.outs.last().unwrap().control.iter().find_map(|(_, m)| match &m.kind {
        Some(cp::server_to_client::Kind::Reconcile(r)) => Some(r.crew.iter().map(|k| k.name.clone()).collect::<Vec<_>>()),
        _ => None,
    });
    assert_eq!(told.expect("a desired world"), roster.iter().map(|k| k.name.clone()).collect::<Vec<_>>());
}

/// A game entered with no persistent save to resume starts fresh, as a new
/// game: a journal begins (NEW_GAME, nothing read). A file left in the
/// replay's own directory changes nothing: a replay empties its saves, and a
/// core restored over one does not read it.
#[test]
fn fresh_entry_replays() {
    let journals = record_and_replay("journal-fresh-entry", builtin, |s| {
        idle_at_menu(s);
        s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
        assert_new_games_kerbals(s);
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
    let cfg = recorded_config(header.config.as_ref().unwrap(), dir.clone());
    let mut core = nova_server::core::Core::restore(cfg.clone(), header).unwrap();
    let Some(pj::record::Kind::Input(first)) = &journals[0][1].kind else { unreachable!() };
    let (now, input) = nova_server::journal::input_from_proto(first).unwrap();
    core.handle(now, input);
    assert!(core.world().vessels.is_empty(), "the entry did not resume the file in the core's directory");
    assert_eq!(core.world().roster, nova_server::world::World::new_game("Nova").roster, "its kerbals are the journal's (CREW-1)");
    let replay = Replay::open(journals[0].clone(), cfg).unwrap();
    assert!(!dir.join("saves/persistent.nvs").exists(), "the replay emptied its saves");
    drop(replay);
}

/// What a command's answer told the player.
fn told(s: &Session) -> Vec<String> {
    let notice = |m: &cp::ServerToClient| match &m.kind {
        Some(cp::server_to_client::Kind::Notice(n)) => Some(n.text.clone()),
        _ => None,
    };
    s.outs.last().unwrap().control.iter().filter_map(|(_, m)| notice(m)).collect()
}

/// A corrupt persistent save: the game starts fresh with a notice naming
/// the file it was kept as, and the journal (RESUME) carries the bytes that
/// did not open and the names already taken beside them, so that the replay,
/// in a directory of its own, gives the same notice.
#[test]
fn corrupt_persistent_replays() {
    let space_centre = || cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 });
    let corrupt = |s: &Session, bytes: &[u8]| {
        let saves = session::saves_dir(s);
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("persistent.nvs"), bytes).unwrap();
    };
    // An earlier server kept a save there under the first name.
    let mut earlier = Session::new_journaled("journal-corrupt-persistent-earlier", builtin(), 1);
    corrupt(&earlier, b"\xff\xffan older one");
    earlier.command(space_centre());
    let kept_before: Vec<_> = std::fs::read_dir(session::saves_dir(&earlier)).unwrap().map(|e| e.unwrap()).collect();
    let journals = record_and_replay("journal-corrupt-persistent", builtin, |s| {
        idle_at_menu(s);
        std::fs::create_dir_all(session::saves_dir(s)).unwrap();
        for f in &kept_before {
            std::fs::copy(f.path(), session::saves_dir(s).join(f.file_name())).unwrap();
        }
        corrupt(s, b"\xff\xffnot a save");
        // The old game's quicksave, which opens, is kept too, and said.
        let quick = nova_server::save::encode(&nova_server::world::World::new_game("Old"));
        std::fs::write(session::saves_dir(s).join("quicksave.nvs"), quick).unwrap();
        s.command(space_centre());
        let (first, second) = (told(&earlier), told(s));
        assert!(!first.is_empty() && !second.is_empty(), "the player is told");
        assert_ne!(first, second, "each is kept under its own name");
        assert_new_games_kerbals(s);
        launch_dart(s);
        tick_for(s, 1.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::Resume]);
    assert!(matches!(&journals[0][0].kind, Some(pj::record::Kind::Header(h)) if h.save == b"\xff\xffnot a save"), "the bytes read");
}

/// A new game over an old one, and a save the player put in the place of the
/// server's while KSP was at its main menu, replay: what is kept aside and
/// said, and the game entered.
#[test]
fn a_game_in_the_place_of_another_replays() {
    let scene = |scene: cp::Scene| cp::command::Op::RequestScene(cp::RequestScene { scene: scene as i32 });
    let mut backup = nova_server::world::World::new_game("Backup");
    backup.ut = 1234.0;
    let backup = nova_server::save::encode(&backup);
    let journals = record_and_replay("journal-in-the-place", builtin, |s| {
        let saves = session::saves_dir(s);
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("persistent.nvs"), &backup).unwrap();
        std::fs::write(saves.join("quicksave.nvs"), b"\xff\xffnot a save").unwrap();
        new_game(s);
        assert!(!told(s).is_empty(), "the player is told");
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        s.command(scene(cp::Scene::MainMenu));
        std::fs::write(saves.join("persistent.nvs"), &backup).unwrap();
        s.command(scene(cp::Scene::SpaceCenter));
        assert_eq!(s.core.ut(), 1234.0);
        launch_dart(s);
        tick_for(s, 1.0);
        // Another in its place in play, as another game is loaded.
        std::fs::write(saves.join("persistent.nvs"), &backup).unwrap();
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        assert!(!told(s).is_empty());
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Resume, pj::LoadKind::Quickload]);
}

/// What a save finds in the way of it is replayed too: a file that does not
/// open is kept and the player told, the other ground's is not replaced,
/// a craft file that does not open is kept.
#[test]
fn files_in_the_way_of_a_save_replay() {
    let mut other = nova_server::world::World::new_game("Other");
    other.nova_terrain = true;
    let other = nova_server::save::encode(&other);
    let journals = record_and_replay("journal-files-in-the-way", builtin, |s| {
        let (saves, crafts) = (s.core.data_dir().join("saves"), s.core.data_dir().join("crafts"));
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::create_dir_all(&crafts).unwrap();
        // One that cannot even be read (reading a directory fails).
        std::fs::create_dir(saves.join("unread.nvs")).unwrap();
        std::fs::write(saves.join("quicksave.nvs"), b"\xff\xffnot a save").unwrap();
        std::fs::write(saves.join("other.nvs"), &other).unwrap();
        std::fs::write(crafts.join("Doc.nvc"), b"\xff\xffnot a craft").unwrap();
        idle_at_menu(s);
        session::build(s, "Doc", &[("probeCore", None)]);
        for _ in 0..2 {
            s.command(cp::command::Op::SaveCraft(cp::SaveCraft { name: "Doc".into() }));
            s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
            s.command(cp::command::Op::SaveAs(cp::SaveAs { name: "unread".into() }));
            assert_eq!(s.status(cp::command::Op::SaveAs(cp::SaveAs { name: "other".into() })), cp::Status::Refused);
        }
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        assert_eq!(s.status(cp::command::Op::SaveAs(cp::SaveAs { name: "other".into() })), cp::Status::Refused);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload]);
}

// ---- The replay's tracer ------------------------------------------------

use nova_server::trace::{to_json_line, Subsystem, TraceRecord, Tracer};
use std::collections::BTreeMap;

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
        assert!(one.iter().any(|l| l.contains("\"kind\":\"advance\"")), "journal {j}: the resources were traced");
        assert_eq!(one, lines(4), "journal {j}");
    }
    // Several groups at once: a fleet of four on rails at high warp, their
    // groups advanced on the workers together.
    let journals = record("trace-workers-fleet", fleet_at_warp);
    assert_eq!(journals.len(), 1);
    let resources = || Some(Tracer::new([Subsystem::Resources].into(), None));
    let (one, one_fan_outs) = replay_fanned("trace-workers-fleet-1", &journals[0], 1, resources());
    let (four, four_fan_outs) = replay_fanned("trace-workers-fleet-4", &journals[0], 4, resources());
    assert_eq!(one_fan_outs, 0, "one worker hands nothing out");
    assert!(four_fan_outs > 0, "four workers were handed groups");
    let groups: std::collections::BTreeSet<Option<u32>> = one.iter().map(|r| r.group).collect();
    assert!(groups.len() >= 4 && !groups.contains(&None), "a record for each group: {groups:?}");
    // Across sunlight, the batteries' alarms and skipped orbits, each
    // stretch at constant rates still moves every store by its flows.
    let (mut stretches, mut skips) = (0, 0);
    for r in &one {
        if r.data.get("skipped").is_some() {
            skips += 1;
            continue;
        }
        stretches += 1;
        // Several stretches of one advance: each at its own end.
        assert_eq!(r.ut, r.data["to_ut"].as_f64().unwrap(), "a record's UT is the end of its stretch: {}", to_json_line(r));
        let dt = r.data["interval_s"].as_f64().unwrap();
        for s in r.data["stores"].as_array().unwrap().iter().filter(|s| !["vent", "heat_vent"].contains(&s["kind"].as_str().unwrap())) {
            let (l0, l1) = (s["level"].as_f64().unwrap(), s["level_end"].as_f64().unwrap());
            let flowed = (s["charge"].as_f64().unwrap() - s["discharge"].as_f64().unwrap()) * dt;
            let scale = l0.abs().max(l1.abs()).max(flowed.abs());
            assert!((l1 - l0 - flowed).abs() <= 1e-9 * scale, "{} moved {} for flows of {flowed}: {}", s["store"], l1 - l0, to_json_line(r));
        }
    }
    assert!(stretches > 0 && skips > 0, "stretches {stretches}, skips {skips}");
    let (one, four): (Vec<String>, Vec<String>) = (one.iter().map(to_json_line).collect(), four.iter().map(to_json_line).collect());
    assert_eq!(one.len(), four.len());
    for (i, (a, b)) in one.iter().zip(&four).enumerate() {
        assert!(a == b, "record {i} differs on four workers:\n{a}\n{b}");
    }
}

/// A new game, four probes and power satellites placed in orbits of their
/// own, and three and a half days on rails at high warp from the
/// tracking station.
fn fleet_at_warp(s: &mut Session) {
    new_game(s);
    for (i, craft) in ["power-sat", "probe", "power-sat", "probe"].iter().enumerate() {
        let orbit = cp::Orbit { body: 1, semi_major_axis: 680_000.0 + 23_000.0 * i as f64, inclination: 0.1 * i as f64, mean_anomaly_at_epoch: 0.7 * i as f64, ..Default::default() };
        s.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.to_string(), name: format!("V{i}"), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: false }));
    }
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 }));
    s.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 100_000.0 }));
    // At this rate the groups nobody watches are advanced once a second
    // of real time (fifty ticks), each over a span with events in it.
    let ut = s.core.ut() + 150.0 * 2_000.0;
    s.tick_to(ut);
    assert!(s.core.ut() >= ut - 1e-6, "the clock ran at the rate: {}", s.core.ut());
}

/// A journal replayed on `workers` with `tracer`: its trace, and how often
/// the resource simulations were handed to the workers.
fn replay_fanned(name: &str, records: &[pj::Record], workers: usize, tracer: Option<Tracer>) -> (Vec<TraceRecord>, u64) {
    let Some(pj::record::Kind::Header(header)) = &records[0].kind else { panic!("no header") };
    let mut replay = Replay::open(records.to_vec(), recorded_config(header.config.as_ref().unwrap(), data_dir(name))).unwrap();
    replay.core_mut().set_sim_workers(workers);
    replay.core_mut().set_tracer(tracer);
    let mut trace = Vec::new();
    while let Some(mut out) = replay.step() {
        trace.extend(std::mem::take(&mut out.trace));
    }
    (trace, replay.core().sim_fan_outs())
}

/// Black box design, resources log (solver-spec §6.1: between events every
/// rate is constant): in each stretch of an advance, each tank's level
/// changes by its flows, what enters it less what leaves it, times the
/// stretch. What leaves a cryogenic tank includes its boil-off, which the
/// solver takes from the tank's own node. A cycle skip is many periods in
/// one: not a stretch at constant rates, and not checked.
#[test]
fn resources_trace_conserves() {
    let trace = traced_ascent("trace-resources", &[Subsystem::Resources]);
    let advances: Vec<&TraceRecord> = trace.iter().filter(|r| r.kind == "advance").collect();
    assert!(!advances.is_empty(), "the resources were traced");
    assert!(trace.iter().all(|r| r.subsystem == Subsystem::Resources));
    let (mut checked, mut burning) = (0, 0);
    for r in &advances {
        let d = &r.data;
        assert_eq!(r.group, r.vessel, "a group is its one vessel: {}", to_json_line(r));
        let (from, to, dt) = (d["from_ut"].as_f64().unwrap(), d["to_ut"].as_f64().unwrap(), d["interval_s"].as_f64().unwrap());
        assert!(to > from && dt == to - from, "{}", to_json_line(r));
        assert_eq!(r.ut, to, "a record's UT is the end of its stretch: {}", to_json_line(r));
        assert!(!d["bounded_by"].as_array().unwrap().is_empty(), "what ended the stretch: {}", to_json_line(r));
        assert!(d["problem"]["variables"].as_u64().unwrap() > 0 && d["problem"]["constraints"].as_u64().unwrap() > 0);
        assert!(d["shortages"].is_array() && d["shortages_by_class"].is_array());
        for p in d["processes"].as_array().unwrap() {
            let (demand, activity) = (p["demand"].as_f64().unwrap(), p["activity"].as_f64().unwrap());
            assert!(activity >= 0.0 && activity <= demand * (1.0 + 1e-9) + 1e-12, "{p}");
            for f in p["flows"].as_array().unwrap() {
                assert!(f["rate"].as_f64().unwrap().is_finite() && f["resource"].is_string(), "{p}");
            }
        }
        if d.get("skipped").is_some() {
            continue;
        }
        for s in d["stores"].as_array().unwrap().iter().filter(|s| s["kind"] == "tank") {
            let (l0, l1) = (s["level"].as_f64().unwrap(), s["level_end"].as_f64().unwrap());
            let (charge, discharge) = (s["charge"].as_f64().unwrap(), s["discharge"].as_f64().unwrap());
            let flowed = (charge - discharge) * dt;
            let scale = l0.abs().max(l1.abs()).max(flowed.abs());
            assert!((l1 - l0 - flowed).abs() <= 1e-9 * scale, "tick {}: {} moved {} for flows of {flowed}: {}", r.tick, s["store"], l1 - l0, to_json_line(r));
            checked += 1;
            if discharge > 0.0 && d["processes"].as_array().unwrap().iter().any(|p| p["name"] == "engine" && p["activity"].as_f64().unwrap() > 0.0) {
                burning += 1;
            }
        }
    }
    assert!(burning > 100, "stretches in which the engine drew on a tank: {burning} of {checked}");
}

/// A field of a trace record as three numbers.
fn vec3(v: &serde_json::Value) -> [f64; 3] {
    let a = v.as_array().unwrap_or_else(|| panic!("not a vector: {v}"));
    assert_eq!(a.len(), 3, "{v}");
    [0, 1, 2].map(|i| a[i].as_f64().unwrap_or_else(|| panic!("not a number: {v}")))
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// The dart's ascent of [`ascent`], 12 s from its staging, replayed with
/// `subsystems` traced: its records.
fn traced_ascent(name: &str, subsystems: &[Subsystem]) -> Vec<TraceRecord> {
    let journals = record(name, |s| {
        ascent(s, 12.0);
        assert_flying(s);
    });
    assert_eq!(journals.len(), 1);
    let tracer = Tracer::new(subsystems.iter().copied().collect(), None);
    let (_, trace, _) = replay_traced(&format!("{name}-replay"), &journals[0], 1, Some(tracer));
    trace
}

/// Black box design, physics log: a step's forces by source, over the
/// vessel's mass, are its centre of mass's change of velocity over the
/// step (0.02 s). Rapier does not keep the friction it applied, so the
/// contact force is what the step's contacts did to the body beyond the
/// other sources: the relation's content is in the steps that touch
/// nothing, where the contact force is none and gravity (with velocity
/// Verlet's half-step), thrust and air alone make the change.
#[test]
fn physics_trace_balances() {
    let trace = traced_ascent("trace-balance", &[Subsystem::Physics]);
    let steps: Vec<&TraceRecord> = trace.iter().filter(|r| r.subsystem == Subsystem::Physics && r.kind == "step").collect();
    assert!(!steps.is_empty(), "the physics traced its steps");
    let (mut checked, mut free, mut touching) = (0, 0, 0);
    for pair in steps.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.vessel != b.vessel || b.data["step"].as_u64() != a.data["step"].as_u64().map(|s| s + 1) || b.data["cut"] == true {
            continue;
        }
        let mass = b.data["mass_kg"].as_f64().expect("the mass");
        assert!(mass > 0.0);
        let forces = &b.data["forces"];
        let mut total = [0.0; 3];
        for source in ["gravity", "thrust", "aero", "contact"] {
            let f = vec3(&forces[source]["force"]);
            vec3(&forces[source]["moment"]);
            for k in 0..3 {
                total[k] += f[k];
            }
        }
        let (va, vb) = (vec3(&a.data["com_velocity"]), vec3(&b.data["com_velocity"]));
        let accel = [0, 1, 2].map(|k| (vb[k] - va[k]) / 0.02);
        let pushed = total.map(|f| f / mass);
        let miss = norm([0, 1, 2].map(|k| pushed[k] - accel[k]));
        let scale = norm(accel).max(norm(pushed));
        assert!(miss <= 1e-6 * scale, "tick {}: forces over mass {pushed:?}, change of velocity over the step {accel:?}", b.tick);
        checked += 1;
        let contact = vec3(&forces["contact"]["force"]);
        if b.data["contacts"].as_array().unwrap().is_empty() {
            assert_eq!(contact, [0.0; 3], "tick {}: no contact, no contact force", b.tick);
            free += 1;
        } else {
            touching += 1;
        }
    }
    assert!(free > 100, "steps in free flight: {free} of {checked}");
    assert!(touching > 0, "steps on the pad: {touching} of {checked}");
    // Thrust and air acted in the ascent.
    assert!(steps.iter().any(|r| norm(vec3(&r.data["forces"]["thrust"]["force"])) > 0.0));
    assert!(steps.iter().any(|r| norm(vec3(&r.data["forces"]["aero"]["force"])) > 0.0));
    // Every joint's load is against its limit.
    for r in &steps {
        for j in r.data["joints"].as_array().unwrap() {
            assert!(j["force_limit_n"].as_f64().unwrap() > 0.0 && j["torque_limit_n_m"].as_f64().unwrap() > 0.0, "{j}");
            assert!(j["axial_n"].is_f64() && j["shear_n"].is_f64() && j["bending_n_m"].is_f64() && j["torsion_n_m"].is_f64(), "{j}");
        }
    }
}

/// Black box design, aero log: each step's per-part air forces sum to the
/// air force the physics applied in it; the model it was built from is
/// logged.
#[test]
fn aero_trace_force_is_the_physics_aero_force() {
    let trace = traced_ascent("trace-aero", &[Subsystem::Physics, Subsystem::Aero]);
    let builds: Vec<&TraceRecord> = trace.iter().filter(|r| r.subsystem == Subsystem::Aero && r.kind == "build").collect();
    assert!(!builds.is_empty(), "the dart's model was built");
    for b in &builds {
        assert!(b.data["parts"].as_u64().unwrap() > 0 && b.data["reason"].is_string() && b.data["key"]["revision"].is_u64(), "{}", to_json_line(b));
    }
    let steps: BTreeMap<(Option<u32>, u64), &TraceRecord> =
        trace.iter().filter(|r| r.kind == "step").map(|r| ((r.vessel, r.data["step"].as_u64().unwrap()), r)).collect();
    let mut checked = 0;
    for e in trace.iter().filter(|r| r.subsystem == Subsystem::Aero && r.kind == "eval") {
        let step = steps[&(e.vessel, e.data["step"].as_u64().unwrap())];
        assert_eq!(step.tick, e.tick);
        let parts = e.data["parts"].as_array().unwrap();
        let mut sum = [0.0; 3];
        for p in parts {
            for (k, f) in vec3(&p["force"]).into_iter().enumerate() {
                sum[k] += f;
            }
            vec3(&p["moment"]);
            for field in ["mach", "alpha_deg", "sideslip_deg", "q_pa"] {
                assert!(p[field].as_f64().is_some_and(f64::is_finite), "{field} in {p}");
            }
        }
        let total = vec3(&step.data["forces"]["aero"]["force"]);
        let miss = norm([0, 1, 2].map(|k| sum[k] - total[k]));
        assert!(miss <= 1e-9 * norm(total), "tick {}: parts {sum:?}, step {total:?}", e.tick);
        if norm(total) > 0.0 {
            checked += 1;
        }
    }
    assert!(checked > 100, "steps with air on the dart: {checked}");
}

/// Black box design, physics log: a joint the physics breaks is logged
/// with its load and limit at the tick of the `Separate` directive.
#[test]
fn break_is_traced() {
    let journals = record("trace-break", |s| {
        ascent(s, 3.0);
        assert_flying(s);
        let v = s.core.world().active_vessel;
        let fin = s.core.world().vessels[&v].parts.iter().find(|p| p.name == "fixtureFin").expect("a fin of the dart").id;
        s.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: fin, factor: 1e-6 }));
        tick_for(s, 0.5);
    });
    assert_eq!(journals.len(), 1);
    let tracer = Tracer::new([Subsystem::Physics].into(), None);
    let (outs, trace, ticks) = replay_traced("trace-break-replay", &journals[0], 1, Some(tracer));
    let breaks: Vec<&TraceRecord> = trace.iter().filter(|r| r.kind == "break").collect();
    assert_eq!(breaks.len(), 1, "one joint broke: {breaks:?}");
    let r = breaks[0];
    let directive = outs.iter().position(|o| o.contains("Separate(Separate {")).expect("a Separate directive");
    assert_eq!(r.tick, ticks[directive], "at the tick of the directive");
    assert!(r.data["part"].is_u64());
    let limit = r.data["force_limit_n"].as_f64().unwrap();
    assert!(limit > 0.0 && r.data["torque_limit_n_m"].as_f64().unwrap() > 0.0, "{}", to_json_line(r));
    assert!(r.data["held_force"].as_f64().unwrap().max(r.data["held_torque"].as_f64().unwrap()) > 1.0, "over its strength: {}", to_json_line(r));
}

/// A field of a trace record as a quaternion, `[x, y, z, w]`.
fn quat(v: &serde_json::Value) -> [f64; 4] {
    let a = v.as_array().unwrap_or_else(|| panic!("not a quaternion: {v}"));
    assert_eq!(a.len(), 4, "{v}");
    [0, 1, 2, 3].map(|i| a[i].as_f64().unwrap())
}

/// `v` turned by the unit quaternion `q`: `q v q*`.
fn rotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let [x, y, z, w] = q;
    let t = [2.0 * (y * v[2] - z * v[1]), 2.0 * (z * v[0] - x * v[2]), 2.0 * (x * v[1] - y * v[0])];
    [v[0] + w * t[0] + (y * t[2] - z * t[1]), v[1] + w * t[1] + (z * t[0] - x * t[2]), v[2] + w * t[2] + (x * t[1] - y * t[0])]
}

/// The sizes of the force and moment each actuator column of an attitude
/// record gives at its setting, summed: what the record's net force and
/// moment are the sum of.
fn gross(d: &serde_json::Value) -> (f64, f64) {
    let parts = d["result"]["parts"].as_array().unwrap();
    let (mut force, mut moment) = (0.0, 0.0);
    for c in d["columns"].as_array().unwrap() {
        let Some(p) = parts.iter().find(|p| p["part"] == c["part"]) else { continue };
        let i = c["index"].as_u64().unwrap() as usize;
        let value = match c["kind"].as_str().unwrap() {
            "nozzle" => p["rcs"][i].as_f64().unwrap_or(0.0),
            "wheel" => p["wheel"][i].as_f64().unwrap(),
            _ => p["gimbal"][i].as_f64().unwrap() - c["base"].as_f64().unwrap(),
        };
        force += norm(vec3(&c["force"])) * value.abs();
        moment += norm(vec3(&c["torque"])) * value.abs();
    }
    (force, moment)
}

/// The `attitude` fixture (a wheel probe core, four RCS blocks, a
/// gimballed engine) in orbit, flown, SAS and RCS on, kicked into a spin
/// that SAS takes out, for `seconds`.
fn sas_after_kick(s: &mut Session, seconds: f64) {
    new_game(s);
    s.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::geometry_report()));
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let v = s
        .command(cp::command::Op::DevPlace(cp::DevPlace { craft: "attitude".into(), name: "Attitude".into(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }))
        .vessel;
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    tick_for(s, 0.2);
    assert!(s.core.physics().holds(v), "the vessel is in the physics");
    s.command(cp::command::Op::SetSas(cp::SetSas { vessel: v, on: true }));
    s.command(cp::command::Op::SetRcs(cp::SetRcs { vessel: v, on: true }));
    tick_for(s, 0.2);
    let k = s.core.world().vessels[&v].kinematics;
    let d = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    s.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
        vessel: v,
        position: d(k.position),
        velocity: d(k.velocity),
        rotation: Some(cp::Quatd { x: k.rotation[0], y: k.rotation[1], z: k.rotation[2], w: k.rotation[3] }),
        angular_velocity: d([1.2, -0.96, 1.28]),
        translation_only: false,
    }));
    tick_for(s, seconds);
}

/// Black box design, attitude log (control.md CTL-14 to CTL-22): each
/// step's allocation, as the record gives its whole force and moment, is
/// what the physics applies from the actuators in that step; the record
/// carries the mass, the columns, the demand, each level of the program
/// and SAS's hold.
#[test]
fn attitude_trace_matches_applied() {
    let journals = record("trace-attitude", |s| sas_after_kick(s, 3.0));
    assert_eq!(journals.len(), 1);
    let tracer = Tracer::new([Subsystem::Physics, Subsystem::Attitude].into(), None);
    let (_, trace, _) = replay_traced("trace-attitude-replay", &journals[0], 1, Some(tracer));
    let steps: BTreeMap<(Option<u32>, u64), &TraceRecord> =
        trace.iter().filter(|r| r.subsystem == Subsystem::Physics && r.kind == "step").map(|r| ((r.vessel, r.tick), r)).collect();
    let allocations: Vec<&TraceRecord> = trace.iter().filter(|r| r.subsystem == Subsystem::Attitude && r.kind == "allocate").collect();
    assert!(!allocations.is_empty(), "the attitude was traced");
    let (mut checked, mut acting, mut holding) = (0, 0, 0);
    let mut booked_in_full = (0, 0);
    for a in &allocations {
        let d = &a.data;
        assert!(d["mass"]["mass_kg"].as_f64().unwrap() > 0.0, "{}", to_json_line(a));
        vec3(&d["mass"]["com"]);
        assert_eq!(d["mass"]["inertia"].as_array().unwrap().len(), 3);
        let columns = d["columns"].as_array().unwrap();
        assert!(!columns.is_empty(), "the craft's actuators");
        for c in columns {
            assert!(["gimbal", "wheel", "nozzle"].contains(&c["kind"].as_str().unwrap()) && c["part"].is_u64(), "{c}");
            vec3(&c["torque"]);
            vec3(&c["force"]);
        }
        vec3(&d["demand"]["torque"]);
        vec3(&d["demand"]["force"]);
        let levels: Vec<&str> = d["levels"].as_array().unwrap().iter().map(|l| l["level"].as_str().unwrap()).collect();
        assert_eq!(levels, ["lean", "torque", "force", "cost"], "{}", to_json_line(a));
        assert!(d["levels"].as_array().unwrap().iter().all(|l| l["objective"].as_f64().is_some_and(f64::is_finite)));
        // SAS is off until it is switched on, then holds (no input).
        match d["sas"]["mode"].as_str() {
            Some("off") => assert!(holding == 0, "SAS stays on: {}", to_json_line(a)),
            Some("hold") => {
                quat(&d["sas"]["target"]);
                vec3(&d["sas"]["error"]);
                vec3(&d["sas"]["foreseen_moment"]);
                holding += 1;
            }
            _ => panic!("SAS off or holding: {}", to_json_line(a)),
        }

        // The physics step of the same tick applies it.
        let step = steps.get(&(a.vessel, a.tick)).unwrap_or_else(|| panic!("no physics step at tick {}", a.tick));
        let q = quat(&d["rotation"]);
        let (force, moment) = (rotate(q, vec3(&d["result"]["asked_force"])), rotate(q, vec3(&d["result"]["asked_moment"])));
        let (pf, pm) = (vec3(&step.data["forces"]["thrust"]["force"]), vec3(&step.data["forces"]["thrust"]["moment"]));
        // Relative to the actuators' loads before they cancel: opposed
        // nozzles leave a net force far smaller than either.
        let (gross_force, gross_moment) = gross(d);
        for (what, ours, theirs, gross) in [("force", force, pf, gross_force), ("moment", moment, pm, gross_moment)] {
            let miss = norm([0, 1, 2].map(|k| ours[k] - theirs[k]));
            assert!(miss <= 1e-9 * norm(ours).max(norm(theirs)).max(gross), "tick {}: {what} allocated {ours:?}, applied {theirs:?}", a.tick);
        }
        checked += 1;
        if norm(pm) > 0.0 {
            acting += 1;
        }

        // What the resource solver booked for each part in the same tick
        // (CTL-22): never more than was asked of it, which is the mean of
        // its nozzles' throttles, or its wheel's torque in its ratings.
        for p in d["result"]["parts"].as_array().unwrap() {
            let columns_of = |kind: &str| columns.iter().filter(|c| c["part"] == p["part"] && c["kind"] == kind).count();
            let nozzles = columns_of("nozzle");
            let asked_rcs = if nozzles == 0 {
                0.0
            } else {
                p["rcs"].as_array().unwrap().iter().take(nozzles).map(|t| t.as_f64().unwrap().clamp(0.0, 1.0)).sum::<f64>() / nozzles as f64
            };
            let booked_rcs = p["booked_rcs"].as_f64().unwrap_or_else(|| panic!("the RCS booked: {p}"));
            let booked_wheel = p["booked_wheel"].as_f64().unwrap_or_else(|| panic!("the wheel booked: {p}"));
            assert!((0.0..=asked_rcs + 1e-9).contains(&booked_rcs), "RCS booked {booked_rcs} of {asked_rcs} asked: {p}");
            assert!(booked_wheel >= 0.0 && booked_wheel.is_finite(), "{p}");
            if booked_rcs > 0.0 && (booked_rcs - asked_rcs).abs() <= 1e-9 * asked_rcs {
                booked_in_full.0 += 1;
            }
            if booked_wheel > 0.0 && columns_of("wheel") > 0 {
                booked_in_full.1 += 1;
            }
        }
    }
    assert!(booked_in_full.0 > 0 && booked_in_full.1 > 0, "the RCS booked as asked {} times, the wheel drawing {} times", booked_in_full.0, booked_in_full.1);
    assert!(acting > 50, "steps in which the actuators turned the vessel: {acting} of {checked}");
    assert!(holding > 100, "steps SAS held: {holding} of {checked}");
    let rcs = allocations.iter().any(|a| a.data["result"]["parts"].as_array().unwrap().iter().any(|p| p["rcs"].as_array().is_some_and(|r| r.iter().any(|t| t.as_f64().unwrap() > 0.0))));
    assert!(rcs, "the RCS fired");
}

/// Landing legs put out under a standing craft, a quickload midway, a UI
/// told of them, and the craft dropped on them (landing-legs.md LEG-18).
#[test]
fn landing_legs_replay() {
    let catalog = || Catalog::from_dirs(None, &[common::shipped_definitions(), common::extracted_definitions()]);
    let journals = record_and_replay("journal-legs", catalog, |s| {
        new_game(s);
        s.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::attitude_stock_report()));
        let vessel = s.command(cp::command::Op::Launch(cp::Launch { craft: nova_server::crafts::POD_LANDER.into(), ..Default::default() })).vessel;
        s.topic(nova_proto::topics::client_message::Kind::Subscribe(nova_proto::topics::Subscribe {
            sub: 903,
            topic: Some(nova_proto::topics::TopicRef { kind: nova_proto::topics::TopicKind::VesselLegs as i32, id: vessel }),
        }));
        tick_for(s, 1.0);
        s.command(cp::command::Op::SetLegs(cp::SetLegs { vessel, extended: true }));
        tick_for(s, 4.0);
        s.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        tick_for(s, 1.0);
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        tick_for(s, 8.0);
        let v = &s.core.world().vessels[&vessel];
        assert!(v.parts.iter().filter_map(|p| p.leg).all(|l| l.down && l.load_n > 0.0), "it stands on its legs");
        s.command(cp::command::Op::SetLegs(cp::SetLegs { vessel, extended: false }));
        tick_for(s, 3.0);
    });
    assert_eq!(kinds(&journals), [pj::LoadKind::NewGame, pj::LoadKind::Quickload]);
}
