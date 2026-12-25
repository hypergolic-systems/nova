//! A world is of the ground it was made on, KSP's or Nova's own, and is not
//! opened over the other (specs/architecture.md §8): its craft on the ground
//! would be under it, or in the air above it.

mod common;

use common::session::{saves_dir, Session};
use nova_proto::control as cp;
use nova_proto::control::command::Op;
use nova_server::catalog::Catalog;
use nova_server::core::{Input, Output};
use nova_server::journal::{pj, recorded_config, Replay};
use nova_server::rules::Rules;

fn server(name: &str, nova_terrain: bool) -> Session {
    Session::new_journaled_on(name, Catalog::builtin().clone(), 1, Rules::default(), nova_terrain)
}

fn launch(s: &mut Session) {
    s.command(Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    let ut = s.core.ut() + 0.5;
    s.tick_to(ut);
}

fn space_centre() -> Op {
    Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })
}

fn result(out: &Output) -> cp::CommandResult {
    out.control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
            _ => None,
        })
        .expect("a result")
}

fn ask(s: &mut Session, op: Op) -> cp::CommandResult {
    s.next += 1;
    let id = s.next;
    result(s.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) })))
}

/// It says which ground the world is of, and the setting that opens it.
fn assert_refused(r: &cp::CommandResult, made_on_nova: bool, what: &str) {
    assert_eq!(r.status, cp::Status::Refused as i32, "{what}: {}", r.message);
    // KSP's setting, and that of a server started by hand, which may have
    // been given either as the variable or as the option.
    let says: &[&str] = if made_on_nova { &["made on Nova's terrain", "without NOVA_TERRAIN in", "without NOVA_TERRAIN and --terrain"] } else { &["made on KSP's terrain", "with NOVA_TERRAIN=ksp in", "with --terrain ksp"] };
    for part in says {
        assert!(r.message.contains(part), "{what}: {part}: {}", r.message);
    }
}

/// By every way in, whether or not anything stands on its ground, and
/// nothing is changed by the refusal: not the game being played, nor the
/// save. A server on the ground it was made on opens it.
#[test]
fn a_world_is_refused_over_the_other_ground() {
    for (nova, landed) in [(false, false), (false, true), (true, false), (true, true)] {
        let name = format!("other-ground-{nova}-{landed}");
        let mut made = server(&format!("{name}-made"), nova);
        made.command(Op::NewGame(cp::NewGame::default()));
        if landed {
            launch(&mut made);
        }
        made.command(Op::Quicksave(cp::Quicksave::default()));
        made.command(Op::SaveAs(cp::SaveAs { name: "kept".into() }));
        made.command(Op::SaveAs(cp::SaveAs { name: "persistent".into() }));
        let open = |to: &str, nova: bool| {
            let s = server(&format!("{name}-{to}"), nova);
            std::fs::create_dir_all(saves_dir(&s)).unwrap();
            for f in ["quicksave", "kept", "persistent"] {
                std::fs::copy(saves_dir(&made).join(format!("{f}.nvs")), saves_dir(&s).join(format!("{f}.nvs"))).unwrap();
            }
            s
        };

        let mut other = open("other", !nova);
        let persistent = saves_dir(&other).join("persistent.nvs");
        let before = std::fs::read(&persistent).unwrap();
        assert_refused(&ask(&mut other, space_centre()), nova, "resumed");
        assert!(!other.outs.last().unwrap().control.iter().any(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::EnterScene(_)))), "KSP stays at its main menu");
        other.core.save_persistent();
        assert_eq!(std::fs::read(&persistent).unwrap(), before, "the save is as it was");
        assert!(other.recorder.as_ref().unwrap().sink.journals.is_empty(), "and no journal begins");

        other.command(Op::NewGame(cp::NewGame::default()));
        // The new game kept the old one's quicksave aside.
        std::fs::copy(saves_dir(&made).join("quicksave.nvs"), saves_dir(&other).join("quicksave.nvs")).unwrap();
        launch(&mut other);
        let playing = nova_server::save::encode(other.core.world());
        assert_refused(&ask(&mut other, Op::Quickload(cp::Quickload::default())), nova, "quickloaded");
        assert_refused(&ask(&mut other, Op::LoadGame(cp::LoadGame { name: "kept".into() })), nova, "loaded");
        assert_eq!(nova_server::save::encode(other.core.world()), playing, "the game goes on");

        let mut same = open("same", nova);
        same.command(space_centre());
        assert_eq!(same.core.world().vessels.len(), landed as usize);
        same.command(Op::Quickload(cp::Quickload::default()));
        same.command(Op::LoadGame(cp::LoadGame { name: "kept".into() }));
    }
}

/// The refusal's advice, followed to the letter, starts a new game and costs
/// the player nothing of the old one, whatever is saved in the new.
#[test]
fn the_way_to_a_new_game_keeps_every_save_of_the_other_ground() {
    for nova in [false, true] {
        let mut made = server(&format!("other-ground-advice-{nova}-made"), nova);
        made.command(Op::NewGame(cp::NewGame::default()));
        made.command(Op::Quicksave(cp::Quicksave::default()));
        made.command(Op::SaveAs(cp::SaveAs { name: "kept".into() }));
        made.command(Op::SaveAs(cp::SaveAs { name: "persistent".into() }));
        let mut s = server(&format!("other-ground-advice-{nova}"), !nova);
        let dir = saves_dir(&s);
        std::fs::create_dir_all(&dir).unwrap();
        for f in std::fs::read_dir(saves_dir(&made)).unwrap() {
            let f = f.unwrap();
            std::fs::copy(f.path(), dir.join(f.file_name())).unwrap();
        }
        let refusal = ask(&mut s, space_centre()).message;
        let moved = refusal.split("move the folder ").nth(1).and_then(|r| r.strip_suffix(" away.")).unwrap_or_else(|| panic!("no folder to move: {refusal}"));
        let old = dir.with_file_name("old-saves");
        std::fs::rename(moved, &old).unwrap();

        s.command(space_centre());
        launch(&mut s);
        for op in [Op::Quicksave(cp::Quicksave::default()), Op::SaveAs(cp::SaveAs { name: "kept".into() })] {
            s.command(op);
        }
        s.core.save_persistent();
        for name in ["persistent.nvs", "quicksave.nvs", "kept.nvs"] {
            assert_eq!(std::fs::read(old.join(name)).unwrap(), std::fs::read(saves_dir(&made).join(name)).unwrap(), "{name} is as it was");
            assert!(dir.join(name).is_file(), "the new game has its own {name}");
        }
        s.command(Op::Quickload(cp::Quickload::default()));
        assert_eq!(s.core.world().vessels.len(), 1, "and it is the new game's");
    }
}

/// So are the worlds a journal carries, replayed as if on the other ground:
/// the save its load read, those it could be reverted to, and the world it
/// began with.
#[test]
fn a_journal_is_refused_over_the_other_ground() {
    for nova in [false, true] {
        let flipped = |records: &[pj::Record], name: &str| {
            let mut records = records.to_vec();
            let Some(pj::record::Kind::Header(h)) = &mut records[0].kind else { panic!("no header") };
            let c = h.config.as_mut().unwrap();
            c.nova_terrain = !c.nova_terrain;
            let cfg = recorded_config(c, common::session::data_dir(&format!("other-ground-{nova}-{name}")));
            Replay::open(records, cfg)
        };
        let mut s = server(&format!("other-ground-{nova}-journal"), nova);
        s.command(space_centre());
        launch(&mut s);
        s.command(Op::Quicksave(cp::Quicksave::default()));
        s.command(Op::Quickload(cp::Quickload::default()));
        let journals = std::mem::take(&mut s.recorder.as_mut().unwrap().sink.journals);
        assert_eq!(journals.len(), 2);

        let why = flipped(&journals[0], "carried").err().expect("the world carried is of the other ground");
        assert!(why.to_string().contains("NOVA_TERRAIN"), "{why}");

        let mut replay = flipped(&journals[1], "quickload").unwrap_or_else(|e| panic!("{e}"));
        assert_refused(&result(&replay.step().unwrap()), nova, "the journal's load");
        for (id, (op, what)) in [(Op::RevertToLaunch(cp::RevertToLaunch {}), "to launch"), (Op::RevertToEditor(cp::RevertToEditor {}), "to the editor")].into_iter().enumerate() {
            let command = cp::Command { id: 1000 + id as u32, op: Some(op) };
            let out = replay.core_mut().handle(1e3, Input::Control(common::session::KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(command)) }));
            assert_refused(&result(&out), nova, what);
        }
    }
}
