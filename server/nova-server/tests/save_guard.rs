//! No file of the player's is written over unless this server could open it
//! (specs/architecture.md §8, §9): what it cannot open is kept under another
//! name first, or not replaced at all.

mod common;

use std::path::Path;

use common::session::{build, saves_dir, Session};
use nova_proto::control as cp;
use nova_proto::control::command::Op;
use nova_server::catalog::Catalog;
use nova_server::core::{Input, Output};
use nova_server::rules::Rules;

const DAMAGED: &[u8] = b"\xff\xffnot a save";

/// KSP at its main menu, a server with development commands on.
fn at_menu(name: &str) -> Session {
    let s = Session::new_journaled(&format!("save-guard-{name}"), Catalog::builtin().clone(), 1);
    std::fs::create_dir_all(saves_dir(&s)).unwrap();
    s
}

/// The bytes of a sound save, made on Nova's ground or on KSP's, of a game
/// at this UT.
fn a_save(nova_terrain: bool, ut: f64) -> Vec<u8> {
    let mut world = nova_server::world::World::new_game("Old");
    world.nova_terrain = nova_terrain;
    world.ut = ut;
    nova_server::save::encode(&world)
}

fn space_centre() -> Op {
    Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })
}

fn quicksave() -> Op {
    Op::Quicksave(cp::Quicksave::default())
}

/// A vessel put on the pad: a game, by no way that looks at the save.
fn dev_place() -> Op {
    let place = cp::SurfacePlace { site: "LaunchPad".into(), ..Default::default() };
    Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true })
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

/// What the player was told in answer to the last input.
fn notices(s: &Session) -> Vec<String> {
    let told = |m: &cp::ServerToClient| match &m.kind {
        Some(cp::server_to_client::Kind::Notice(n)) => Some(n.text.clone()),
        _ => None,
    };
    s.outs.last().unwrap().control.iter().filter_map(|(_, m)| told(m)).collect()
}

fn goodbye(s: &mut Session) {
    s.control(cp::client_to_server::Kind::Goodbye(cp::Goodbye::default()));
    s.feed(Input::ControlClosed(common::session::KSP));
    // As the network layer does before it exits.
    s.core.save_persistent();
}

/// The files of `dir` that hold exactly `bytes`, by name.
fn holding(dir: &Path, bytes: &[u8]) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| std::fs::read(p).is_ok_and(|b| b == bytes))
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn opens(s: &Session, name: &str) -> bool {
    nova_server::save::read_with(s.core.catalog(), &saves_dir(s).join(name)).is_ok()
}

/// The player was told the one name `bytes` are now kept under in `dir`.
fn assert_kept_and_told(s: &Session, dir: &Path, bytes: &[u8]) -> String {
    let kept = holding(dir, bytes);
    assert_eq!(kept.len(), 1, "kept once: {kept:?}");
    let told = notices(s);
    assert!(told.iter().any(|t| t.contains(&kept[0])), "told where it is ({}): {told:?}", kept[0]);
    kept[0].clone()
}

/// A failure to read says nothing about the save: the player stays at the
/// main menu, nothing is written, and the next attempt opens the game.
#[test]
fn a_save_that_cannot_be_read_now_is_not_given_up() {
    let mut s = at_menu("read-error");
    let persistent = saves_dir(&s).join("persistent.nvs");
    // Reading a directory fails, whoever runs the test.
    std::fs::create_dir(&persistent).unwrap();
    let r = ask(&mut s, space_centre());
    assert_eq!(r.status, cp::Status::Refused as i32, "{}", r.message);
    assert!(r.message.contains(&persistent.display().to_string()), "it names the file: {}", r.message);
    assert!(r.message.to_lowercase().contains("try again"), "{}", r.message);
    assert_eq!(s.core.world().scene, nova_server::world::Scene::MainMenu);
    assert!(!s.outs.last().unwrap().control.iter().any(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::EnterScene(_)))), "KSP stays at its main menu");
    goodbye(&mut s);
    let there: Vec<_> = std::fs::read_dir(saves_dir(&s)).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(there, [persistent.clone()], "nothing is written");
    assert!(persistent.is_dir());
    assert!(s.recorder.as_ref().unwrap().sink.journals.is_empty(), "no journal begins");

    let mut s = at_menu("read-error-again");
    let persistent = saves_dir(&s).join("persistent.nvs");
    std::fs::create_dir(&persistent).unwrap();
    assert_eq!(ask(&mut s, space_centre()).status, cp::Status::Refused as i32);
    std::fs::remove_dir(&persistent).unwrap();
    std::fs::write(&persistent, a_save(false, 1234.0)).unwrap();
    s.command(space_centre());
    assert_eq!(s.core.ut(), 1234.0, "the game is resumed");
}

/// A save that does not open is kept, whole, beside the new game's; so is
/// every one after it, each under its own name.
#[test]
fn a_damaged_save_is_kept_and_the_player_told_where() {
    // One data directory over three servers, each finding another damaged
    // file. One cut to nothing is as damaged as any, not another ground's.
    let old = std::env::temp_dir().join(format!("nova-save-guard-{}-saves", std::process::id()));
    let _ = std::fs::remove_dir_all(&old);
    let mut names = std::collections::BTreeSet::new();
    let damaged: [&[u8]; 3] = [DAMAGED, b"\xff\xffanother", b""];
    for bytes in damaged {
        let mut s = at_menu("damaged");
        let dir = saves_dir(&s);
        if old.exists() {
            std::fs::remove_dir(&dir).unwrap();
            std::fs::rename(&old, &dir).unwrap();
        }
        std::fs::write(dir.join("persistent.nvs"), bytes).unwrap();
        s.command(space_centre());
        names.insert(assert_kept_and_told(&s, &dir, bytes));
        assert!(opens(&s, "persistent.nvs"), "the new game is saved");
        std::fs::rename(&dir, &old).unwrap();
    }
    assert_eq!(names.len(), damaged.len(), "a name each");
    for bytes in damaged {
        assert_eq!(holding(&old, bytes).len(), 1, "all are still there");
    }
    let _ = std::fs::remove_dir_all(&old);
}

/// Where it cannot be kept, no new game takes its place.
#[cfg(unix)]
#[test]
fn a_damaged_save_that_cannot_be_kept_is_left_where_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let mut s = at_menu("no-room");
    let dir = saves_dir(&s);
    let persistent = dir.join("persistent.nvs");
    std::fs::write(&persistent, DAMAGED).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let may_write_anyway = std::fs::write(dir.join("probe"), b"").is_ok();
    let r = ask(&mut s, space_centre());
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if may_write_anyway {
        return; // root: no directory is closed to it
    }
    assert_eq!(r.status, cp::Status::Refused as i32, "{}", r.message);
    assert!(r.message.contains(&persistent.display().to_string()), "{}", r.message);
    assert_eq!(s.core.world().scene, nova_server::world::Scene::MainMenu);
    goodbye(&mut s);
    assert_eq!(holding(&dir, DAMAGED), ["persistent.nvs"]);
}

/// A game come to by a way that never looked at the save does not cost the
/// player the one there.
#[test]
fn a_game_begun_past_a_refusal_does_not_replace_the_save() {
    // The other ground's: never replaced, and the player told why not.
    let mut s = at_menu("past-other-ground");
    let dir = saves_dir(&s);
    let old = a_save(true, 1234.0);
    std::fs::write(dir.join("persistent.nvs"), &old).unwrap();
    assert_eq!(ask(&mut s, space_centre()).status, cp::Status::Refused as i32);
    s.command(dev_place());
    s.command(space_centre());
    let told = notices(&s);
    assert!(told.iter().any(|t| t.contains("persistent.nvs") && t.contains("not saved")), "{told:?}");
    goodbye(&mut s);
    assert_eq!(holding(&dir, &old), ["persistent.nvs"]);

    // One that could not be read, and one that does not open, with no resume
    // tried: kept beside the new game's.
    for unread in [true, false] {
        let mut s = at_menu(&format!("past-{unread}"));
        let dir = saves_dir(&s);
        let persistent = dir.join("persistent.nvs");
        if unread {
            std::fs::create_dir(&persistent).unwrap();
            std::fs::write(persistent.join("inside"), DAMAGED).unwrap();
            assert_eq!(ask(&mut s, space_centre()).status, cp::Status::Refused as i32);
        } else {
            std::fs::write(&persistent, DAMAGED).unwrap();
        }
        s.command(dev_place());
        goodbye(&mut s);
        assert!(opens(&s, "persistent.nvs"), "the game is saved");
        if unread {
            let kept = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.is_dir()).expect("what was there is kept");
            assert_eq!(std::fs::read(kept.join("inside")).unwrap(), DAMAGED);
        } else {
            assert_eq!(holding(&dir, DAMAGED).len(), 1);
        }
    }
}

/// Quicksaves and named saves are no different.
#[test]
fn a_save_asked_for_does_not_replace_one_that_does_not_open() {
    let mut s = at_menu("asked-for");
    let dir = saves_dir(&s);
    s.command(space_centre());
    for (file, op) in [("quicksave.nvs", quicksave()), ("mine.nvs", Op::SaveAs(cp::SaveAs { name: "mine".into() }))] {
        let damaged = [DAMAGED, file.as_bytes()].concat();
        std::fs::write(dir.join(file), &damaged).unwrap();
        s.command(op.clone());
        assert_kept_and_told(&s, &dir, &damaged);
        assert!(opens(&s, file));
        s.command(op.clone());
        assert!(notices(&s).is_empty(), "its own save is replaced without a word");

        let old = a_save(true, 1234.0);
        std::fs::write(dir.join(file), &old).unwrap();
        let r = ask(&mut s, op);
        assert_eq!(r.status, cp::Status::Refused as i32, "{}", r.message);
        assert!(r.message.contains(file) && r.message.contains("not saved"), "{}", r.message);
        assert_eq!(holding(&dir, &old), [file], "the other ground's save is as it was");
        std::fs::remove_file(dir.join(file)).unwrap();
    }
}

/// Having written a file, or opened it, says nothing of what another
/// program has put there since.
#[test]
fn a_file_changed_under_the_server_is_looked_at_again() {
    let mut s = at_menu("changed");
    let dir = saves_dir(&s);
    s.command(space_centre());
    std::fs::write(dir.join("persistent.nvs"), DAMAGED).unwrap();
    s.command(Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    assert_kept_and_told(&s, &dir, DAMAGED);
    assert!(opens(&s, "persistent.nvs"));
}

/// A craft file that does not open is not in the list the player saves by,
/// so saving over its name keeps it.
#[test]
fn a_craft_saved_over_a_file_that_does_not_open_keeps_it() {
    let mut s = Session::new_journaled_on("save-guard-craft", Catalog::builtin().clone(), 1, Rules::default(), false);
    build(&mut s, "Doc", &[("probeCore", None)]);
    let crafts = s.dir.join("crafts");
    std::fs::create_dir_all(&crafts).unwrap();
    std::fs::write(crafts.join("Doc.nvc"), DAMAGED).unwrap();
    let save = || Op::SaveCraft(cp::SaveCraft { name: "Doc".into() });
    s.command(save());
    assert_kept_and_told(&s, &crafts, DAMAGED);
    s.command(save());
    assert!(notices(&s).is_empty(), "its own file is replaced without a word");
    s.command(Op::OpenCraft(cp::OpenCraft { name: "Doc".into() }));
    let listed = |s: &mut Session| ask(s, Op::ListCrafts(cp::ListCrafts::default())).crafts.expect("the list").crafts.len();
    assert_eq!(listed(&mut s), 1, "the one kept is not offered as a craft");
}
