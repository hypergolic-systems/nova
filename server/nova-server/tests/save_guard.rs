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

fn main_menu() -> Op {
    Op::RequestScene(cp::RequestScene { scene: cp::Scene::MainMenu as i32 })
}

fn put(s: &Session, file: &str, bytes: &[u8]) {
    std::fs::write(saves_dir(s).join(file), bytes).unwrap();
}

/// The one thing the player must close to go on, in answer to the last
/// input.
fn must_read(s: &Session) -> String {
    let told: Vec<String> = s
        .outs
        .last()
        .unwrap()
        .control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Notice(n)) if n.must_read => Some(n.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    told[0].clone()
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

/// Development commands and a launch are no way into a new game past the one
/// there is to resume, whatever is the matter with it.
#[test]
fn no_game_begins_from_the_menu_beside_a_saved_one() {
    for (what, file, bytes) in [
        ("sound", "persistent.nvs", a_save(false, 1234.0)),
        ("other-ground", "persistent.nvs", a_save(true, 1234.0)),
        ("damaged", "persistent.nvs", DAMAGED.to_vec()),
        ("quicksave", "quicksave.nvs", a_save(false, 1234.0)),
    ] {
        let mut s = at_menu(&format!("beside-{what}"));
        let dir = saves_dir(&s);
        put(&s, file, &bytes);
        for op in [dev_place(), Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() })] {
            let r = ask(&mut s, op);
            assert_eq!(r.status, cp::Status::Refused as i32, "{what}: {}", r.message);
        }
        goodbye(&mut s);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "{what}");
        assert_eq!(holding(&dir, &bytes), [file], "{what}");
    }
}

/// With no game there is nothing to save, and a save there is not replaced
/// by nothing.
#[test]
fn nothing_is_saved_before_a_game_is_entered() {
    let mut s = at_menu("nothing-to-save");
    let old = a_save(false, 1234.0);
    put(&s, "quicksave.nvs", &old);
    for op in [quicksave(), Op::SaveAs(cp::SaveAs { name: "mine".into() }), Op::SaveAs(cp::SaveAs { name: "persistent".into() })] {
        let r = ask(&mut s, op);
        assert_eq!(r.status, cp::Status::Refused as i32, "{}", r.message);
    }
    assert_eq!(std::fs::read_dir(saves_dir(&s)).unwrap().count(), 1);
    assert_eq!(holding(&saves_dir(&s), &old), ["quicksave.nvs"]);
}

/// A new game asked for takes the old one's place, which is kept.
#[test]
fn a_new_game_keeps_the_old_one() {
    for nova_terrain in [false, true] {
        let mut s = at_menu(&format!("new-game-{nova_terrain}"));
        let dir = saves_dir(&s);
        let (persistent, quick) = (a_save(nova_terrain, 1234.0), a_save(nova_terrain, 1000.0));
        put(&s, "persistent.nvs", &persistent);
        put(&s, "quicksave.nvs", &quick);
        s.command(Op::NewGame(cp::NewGame::default()));
        let told = must_read(&s);
        s.command(quicksave());
        for bytes in [&persistent, &quick] {
            let kept = holding(&dir, bytes);
            assert_eq!(kept.len(), 1);
            assert!(told.contains(&kept[0]), "{told}");
        }
        // Only a game this server opens is one to go back to from here.
        assert_eq!(told.contains("place of persistent.nvs"), !nova_terrain, "{told}");
        assert!(opens(&s, "persistent.nvs") && opens(&s, "quicksave.nvs"));
    }
}

/// The game that did not open leaves a quicksave that does: the new game's
/// first quicksave does not cost the player it, and what the player is told
/// to do brings it back, on the same server or another.
#[test]
fn the_old_games_quicksave_is_kept_and_can_be_gone_back_to() {
    for same_server in [true, false] {
        let mut s = at_menu(&format!("old-quicksave-{same_server}"));
        let dir = saves_dir(&s);
        let quick = a_save(false, 1234.0);
        put(&s, "persistent.nvs", DAMAGED);
        put(&s, "quicksave.nvs", &quick);
        s.command(space_centre());
        let told = must_read(&s);
        s.command(quicksave());
        let kept = holding(&dir, &quick);
        assert_eq!(kept.len(), 1, "the old quicksave is kept");
        assert!(told.contains(&kept[0]) && told.contains(&holding(&dir, DAMAGED)[0]), "{told}");
        // "with KSP at its main menu, put it in the place of persistent.nvs
        // and start the game"
        assert!(told.contains("main menu") && told.contains("place of persistent.nvs"), "{told}");
        s.command(main_menu());
        let mut s = if same_server {
            s
        } else {
            goodbye(&mut s);
            next_server(&s, "old-quicksave-next")
        };
        std::fs::rename(saves_dir(&s).join(&kept[0]), saves_dir(&s).join("persistent.nvs")).unwrap();
        s.command(space_centre());
        assert_eq!(s.core.ut(), 1234.0, "the old game goes on from its quicksave");
    }
    // One that does not open either is kept, and nothing promised of it.
    let mut s = at_menu("old-quicksave-damaged");
    put(&s, "persistent.nvs", DAMAGED);
    put(&s, "quicksave.nvs", b"\xff\xffquick");
    s.command(space_centre());
    let told = must_read(&s);
    assert!(told.contains(&holding(&saves_dir(&s), b"\xff\xffquick")[0]), "{told}");
    assert!(!told.contains("place of persistent.nvs"), "{told}");
}

/// The player puts a backup in the place of the save while KSP is at its
/// main menu, the server still running: that is the game entered.
#[test]
fn a_save_put_there_at_the_main_menu_is_the_game_entered() {
    let mut s = at_menu("backup");
    let dir = saves_dir(&s);
    s.command(space_centre());
    s.command(main_menu());
    let epoch = s.core.epoch();
    s.command(space_centre());
    assert_eq!(s.core.epoch(), epoch, "its own save is not read again");
    s.command(main_menu());
    put(&s, "persistent.nvs", &a_save(false, 1234.0));
    s.command(space_centre());
    assert_eq!(s.core.ut(), 1234.0);
    assert_ne!(s.core.epoch(), epoch, "another timeline");

    // The other ground's is refused as at the first entry.
    s.command(main_menu());
    let other = a_save(true, 1000.0);
    put(&s, "persistent.nvs", &other);
    let r = ask(&mut s, space_centre());
    assert_eq!(r.status, cp::Status::Refused as i32);
    assert_eq!(holding(&dir, &other), ["persistent.nvs"]);
    // Moved away, as the answer says, there is no new game: the one there
    // was goes on.
    assert!(!r.message.contains("new game") && r.message.contains("the game you were playing"), "{}", r.message);
    std::fs::remove_file(dir.join("persistent.nvs")).unwrap();
    // So too for one that cannot be read.
    std::fs::create_dir(dir.join("persistent.nvs")).unwrap();
    let r = ask(&mut s, space_centre());
    assert_eq!(r.status, cp::Status::Refused as i32);
    assert!(!r.message.contains("Your game could not") && r.message.contains("the game you were playing"), "{}", r.message);
    std::fs::remove_dir(dir.join("persistent.nvs")).unwrap();
    let epoch = s.core.epoch();
    s.command(space_centre());
    assert_eq!((s.core.epoch(), s.core.ut()), (epoch, 1234.0));
    s.command(main_menu());

    // One that does not open is kept, and the game there is goes on.
    put(&s, "persistent.nvs", DAMAGED);
    let epoch = s.core.epoch();
    s.command(space_centre());
    assert_eq!(s.core.epoch(), epoch);
    assert!(must_read(&s).contains(&holding(&dir, DAMAGED)[0]));
}

/// A server started anew on the saves of another.
fn next_server(s: &Session, name: &str) -> Session {
    let next = at_menu(name);
    for e in std::fs::read_dir(saves_dir(s)).unwrap().map(|e| e.unwrap()) {
        std::fs::copy(e.path(), saves_dir(&next).join(e.file_name())).unwrap();
    }
    next
}

/// The same backup, but KSP is closed (or its connection drops) before the
/// player starts the game: the next session enters it.
#[test]
fn a_save_put_there_at_the_main_menu_is_the_next_sessions_game() {
    let backup = a_save(false, 1234.0);
    for dropped in [false, true] {
        let mut s = at_menu(&format!("backup-closed-{dropped}"));
        s.command(space_centre());
        s.command(main_menu());
        put(&s, "persistent.nvs", &backup);
        if dropped {
            s.feed(Input::ControlClosed(common::session::KSP));
            s.core.save_persistent();
        } else {
            goodbye(&mut s);
        }
        assert_eq!(holding(&saves_dir(&s), &backup), ["persistent.nvs"], "dropped: {dropped}");
        // The game that was left was saved on the way to the menu, over
        // which the player put this one: there is no more of it to keep.
        assert_eq!(std::fs::read_dir(saves_dir(&s)).unwrap().count(), 1);
        let mut next = next_server(&s, &format!("backup-closed-{dropped}-next"));
        next.command(space_centre());
        assert_eq!(next.core.ut(), 1234.0, "dropped: {dropped}");
    }
}

/// The game being played was never saved as it stands (here a vessel was put
/// into it at the menu): it is kept too, once, beside the one put there.
#[test]
fn a_game_not_saved_on_the_way_to_the_menu_is_kept_beside_the_one_put_there() {
    let mut s = at_menu("backup-unsaved");
    s.command(space_centre());
    s.command(main_menu());
    s.command(dev_place());
    let backup = a_save(false, 1234.0);
    put(&s, "persistent.nvs", &backup);
    goodbye(&mut s);
    s.core.save_persistent();
    assert_eq!(holding(&saves_dir(&s), &backup), ["persistent.nvs"]);
    let others: Vec<String> = std::fs::read_dir(saves_dir(&s)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|f| f != "persistent.nvs").collect();
    assert_eq!(others, ["persistent.nvs.old-1"]);
    let kept = nova_server::save::read_with(s.core.catalog(), &saves_dir(&s).join(&others[0])).unwrap();
    assert_eq!(kept.vessels.len(), 1, "the game with the vessel in it");
}

/// The server saves a game by itself over its own file only.
#[test]
fn an_automatic_save_does_not_replace_a_save_put_there_in_play() {
    let mut s = at_menu("in-play");
    let dir = saves_dir(&s);
    s.command(space_centre());
    let backup = a_save(false, 1234.0);
    put(&s, "persistent.nvs", &backup);
    s.command(main_menu());
    let kept = holding(&dir, &backup);
    assert_eq!(kept.len(), 1, "it is kept");
    let told = must_read(&s);
    assert!(told.contains(&kept[0]), "{told}");

    let other = a_save(true, 1000.0);
    put(&s, "persistent.nvs", &other);
    goodbye(&mut s);
    assert_eq!(holding(&dir, &other), ["persistent.nvs"], "the other ground's is not touched");
}

/// A game that is not being saved is not something to find out later: what
/// was not saved, and what to do.
#[cfg(unix)]
#[test]
fn a_failed_automatic_save_says_what_and_what_to_do() {
    use std::os::unix::fs::PermissionsExt;
    let mut s = at_menu("autosave-fails");
    let dir = saves_dir(&s);
    s.command(space_centre());
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let may_write_anyway = std::fs::write(dir.join("probe"), b"").is_ok();
    s.command(Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if may_write_anyway {
        return; // root
    }
    let told = must_read(&s);
    for part in ["game was not saved", "persistent.nvs", "since", "disk", "quicksave"] {
        assert!(told.contains(part), "{part}: {told}");
    }
}

/// The game is gone and a kept one is there: the player who has forgotten
/// the first message is told where.
#[test]
fn entering_with_no_save_names_the_games_kept_aside() {
    let mut s = at_menu("kept-before");
    put(&s, "persistent.nvs", DAMAGED);
    s.command(space_centre());
    let mut next = at_menu("kept-before-next");
    let kept = holding(&saves_dir(&s), DAMAGED)[0].clone();
    std::fs::copy(saves_dir(&s).join(&kept), saves_dir(&next).join(&kept)).unwrap();
    next.command(space_centre());
    assert!(must_read(&next).contains(&kept));
    // With nothing kept there is nothing to say.
    let mut first = at_menu("kept-none");
    first.command(space_centre());
    assert!(notices(&first).is_empty());
}

/// Quicksaves and named saves are no different.
#[test]
fn a_save_asked_for_does_not_replace_one_that_does_not_open() {
    let mut s = at_menu("asked-for");
    let dir = saves_dir(&s);
    s.command(space_centre());
    // A save asked for replaces a sound one, as it says.
    std::fs::write(dir.join("quicksave.nvs"), a_save(false, 1234.0)).unwrap();
    s.command(quicksave());
    assert!(notices(&s).is_empty());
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
