//! The debug channel (proto/nova_debug.proto;
//! docs/superpowers/specs/2026-12-15-debug-channel-design.md), through the
//! protocol against a real server process: development only, a peer that
//! acts as KSP would without being KSP, looks without touching, runs the
//! clock when no KSP does, and reaches into the attached KSP through the
//! control channel.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::TestServer;
use nova_proto::control as cp;
use nova_proto::debug as dp;
use nova_proto::topics as tp;
use nova_scripted_client::editor::Editor;
use nova_scripted_client::{DebugPeer, ScriptedClient};

const DEV: &[&str] = &["--dev-commands"];

fn peer(server: &TestServer) -> DebugPeer {
    let a = &server.process.announcement;
    DebugPeer::connect(a.debug.as_deref().expect("a debug channel"), &a.token).expect("debug connection")
}

fn ok(r: anyhow::Result<Result<cp::CommandResult, String>>) -> cp::CommandResult {
    let r = r.unwrap().unwrap_or_else(|e| panic!("refused: {e}"));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    r
}

/// The scripted client running frames on a thread of its own, as KSP
/// would, until stopped: so that what the server relays to it is
/// answered while a test waits on the debug channel.
struct Running {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<ScriptedClient>,
}

fn run(mut c: ScriptedClient) -> Running {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            c.step().expect("a frame");
            std::thread::sleep(Duration::from_millis(5));
        }
        c
    });
    Running { stop, thread }
}

impl Running {
    fn stop(self) -> ScriptedClient {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().expect("the client's thread")
    }
}

#[test]
fn the_debug_channel_exists_only_with_development_commands_and_is_announced() {
    // A player's server: no debug listener, nothing announced, and the
    // mod is told development commands are off.
    let server = TestServer::start_wall(&[]);
    assert_eq!(server.process.announcement.debug, None);
    let json = std::fs::read_to_string(server.data_dir.join("server.json")).expect("server.json");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(v["nova_server"]["debug"].is_null());
    assert_eq!(v["nova_server"]["control"], server.process.announcement.control.as_str());
    assert!(!server.client().welcome.dev_commands);

    // With development commands: announced on stdout and in server.json
    // alike, and told to the mod.
    let mut server = TestServer::start(DEV);
    let debug = server.process.announcement.debug.clone().expect("the debug channel is announced");
    let json = std::fs::read_to_string(server.data_dir.join("server.json")).expect("server.json");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["nova_server"]["debug"], debug.as_str());
    assert!(server.client().welcome.dev_commands);
    let mut p = peer(&server);
    let status = p.status().unwrap();
    assert_eq!(status.announcement, json, "Status repeats the announcement");
    assert_eq!(status.debug_connections, 1);

    // A debug peer does not keep a server alive, and a clean exit takes
    // server.json away.
    server.process.close_stdin();
    server.process.wait_exit(Duration::from_secs(5)).expect("the server exits with a debug peer connected");
    assert!(!server.data_dir.join("server.json").exists());
}

#[test]
fn a_wrong_token_protocol_or_first_request_is_rejected() {
    let server = TestServer::start(DEV);
    let a = &server.process.announcement;
    let addr = a.debug.as_deref().unwrap();
    let rejected = |protocol: u32, token: &str| match DebugPeer::hello(addr, protocol, token).unwrap() {
        Ok(_) => panic!("welcomed with protocol {protocol} and token {token:?}"),
        Err(r) => r.message,
    };
    assert!(rejected(dp::PROTOCOL, "wrong").contains("token"));
    assert!(rejected(dp::PROTOCOL, "").contains("token"), "an empty token is accepted only under --dev");
    assert!(rejected(dp::PROTOCOL + 1, &a.token).contains("protocol"));

    // Anything before Hello is rejected and the connection closed.
    let stream = DebugPeer::open(addr).unwrap();
    let mut raw = stream.try_clone().unwrap();
    nova_proto::framing::write(&mut raw, &dp::DebugRequest { id: 7, kind: Some(dp::debug_request::Kind::Status(dp::Status {})) }).unwrap();
    let answer: dp::DebugResponse = nova_proto::framing::read(&mut raw).unwrap().expect("an answer");
    assert_eq!(answer.id, 7);
    assert!(matches!(answer.kind, Some(dp::debug_response::Kind::Reject(_))));
    assert!(nova_proto::framing::read::<dp::DebugResponse, _>(&mut raw).map_or(true, |m| m.is_none()), "closed after the Reject");

    // The right token is welcomed.
    DebugPeer::connect(addr, &a.token).unwrap();
}

#[test]
fn a_control_command_from_a_debug_peer_acts_as_from_ksp_and_answers_the_peer() {
    let server = TestServer::start(DEV);
    let mut c = server.client();
    c.new_game().unwrap();
    let mut p = peer(&server);

    // Launch from the debug channel: the result comes to the peer, the
    // directives to KSP.
    let launched = ok(p.control(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), site: "LaunchPad".into(), crew: vec![] })));
    assert_ne!(launched.vessel, 0);
    c.run_for(0.2).unwrap();
    assert_eq!(c.scene, cp::Scene::Flight);
    assert_eq!(c.active_vessel, launched.vessel, "KSP follows the launch the debug peer made");
    assert!(c.vessels.contains_key(&launched.vessel));
    let status = p.status().unwrap();
    assert!(status.ksp_attached);
    assert_eq!(status.ksp_client, "nova-scripted-client");
    assert_eq!(status.active_vessel, launched.vessel);
    assert_eq!(status.scene, "Flight");

    // A quicksave in flight is written at once (architecture §8), and
    // its result reaches the peer.
    let ksp = run(c);
    ok(p.control(cp::command::Op::Quicksave(cp::Quicksave {})));
    let c = ksp.stop();
    assert!(server.quicksave_path().exists());
    drop(c);
}

#[test]
fn reports_only_ksp_makes_are_refused_from_a_debug_peer() {
    let server = TestServer::start(DEV);
    let mut p = peer(&server);
    for op in [
        cp::command::Op::ReportInstall(cp::ReportInstall::default()),
        cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry::default()),
        cp::command::Op::StructureChanged(cp::StructureChanged::default()),
    ] {
        let refused = p.control(op.clone()).unwrap().expect_err("refused");
        assert!(refused.contains("only KSP"), "{op:?}: {refused}");
    }
    // Editor commands are a player's: allowed (here, refused by the game's
    // own rule, not the channel's).
    let r = p.control(cp::command::Op::Undo(cp::Undo {})).unwrap().expect("a command result");
    assert_eq!(r.status, cp::Status::Unavailable as i32);
}

#[test]
fn inspection_answers_text_and_changes_nothing() {
    let server = TestServer::start(DEV);
    let mut p = peer(&server);
    ok(p.control(cp::command::Op::NewGame(cp::NewGame { title: "Inspected".into() })));
    let v = ok(p.control(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), site: "LaunchPad".into(), crew: vec![] }))).vessel;
    p.advance(30.0).unwrap().unwrap();
    let save = |p: &mut DebugPeer, name: &str| {
        ok(p.control(cp::command::Op::SaveAs(cp::SaveAs { name: name.into() })));
        std::fs::read(server.data_dir.join("saves").join(format!("{name}.nvs"))).unwrap()
    };
    let before = save(&mut p, "before");

    let mut texts = Vec::new();
    for (root, id) in [
        ("world", 0),
        ("vessel", v),
        ("group", v),
        ("trajectory", v),
        ("proximity", 0),
        ("craft", 0),
        ("clients", 0),
        ("config", 0),
        ("shapes", 0),
    ] {
        let text = p.inspect(root, id).unwrap().unwrap_or_else(|e| panic!("{root}: {e}"));
        assert!(!text.is_empty(), "{root}");
        texts.push(text);
    }
    assert!(texts[1].contains("Vessel"), "a vessel's Debug text");
    assert!(texts[2].contains("Sim {") && texts[2].contains("now:"), "the group's simulation and its clock: {}", texts[2]);
    assert!(!texts[7].contains(&server.process.announcement.token) || server.process.announcement.token.is_empty(), "the token is not shown");
    // What is not there is an error, not a panic.
    assert!(p.inspect("vessel", 9999).unwrap().is_err());
    assert!(p.inspect("group", 9999).unwrap().is_err());
    assert!(p.inspect("nonsense", 0).unwrap().is_err());

    let after = save(&mut p, "after");
    assert_eq!(before, after, "inspection changed the world");
}

#[test]
fn garbage_on_the_debug_channel_hurts_nobody() {
    let mut server = TestServer::start(DEV);
    let addr = server.process.announcement.debug.clone().unwrap();
    let token = server.process.announcement.token.clone();

    // Bytes that are no message, before and after Hello.
    let mut raw = DebugPeer::open(&addr).unwrap();
    std::io::Write::write_all(&mut raw, &[3, 0, 0, 0, 0xff, 0xff, 0xff]).unwrap();
    let mut huge = DebugPeer::open(&addr).unwrap();
    std::io::Write::write_all(&mut huge, &[0xff, 0xff, 0xff, 0x7f]).unwrap();
    let mut p = DebugPeer::connect(&addr, &token).unwrap();
    p.send_raw(&[2, 0, 0, 0, 0x08]).unwrap();

    // Requests that make no sense, from a welcomed peer.
    let mut p = DebugPeer::connect(&addr, &token).unwrap();
    let empty = p.send(dp::debug_request::Kind::Status(dp::Status {})).unwrap();
    assert!(matches!(p.wait(empty).unwrap(), dp::debug_response::Kind::Status(_)));
    let again = p.request(dp::debug_request::Kind::Hello(dp::Hello { protocol: dp::PROTOCOL, token: token.clone(), client: String::new() })).unwrap();
    assert!(matches!(again, dp::debug_response::Kind::Error(_)));
    assert!(p.control(cp::command::Op::DevPlace(cp::DevPlace::default())).unwrap().is_ok_and(|r| r.status != cp::Status::Ok as i32));
    assert!(p.control(cp::command::Op::LoadGame(cp::LoadGame { name: "../../etc/passwd".into() })).unwrap().is_ok_and(|r| r.status != cp::Status::Ok as i32));
    assert!(p.advance(f64::NAN).unwrap().is_err());
    assert!(p.advance(-1.0).unwrap().is_err());
    assert!(p.run(f64::INFINITY).unwrap().is_err());
    assert!(p.run(0.0).unwrap().is_err());
    assert!(p.eval("1", 0).unwrap().is_err(), "no KSP to ask");
    let nothing = p.send_raw(&nova_proto::framing::encode(&dp::DebugRequest { id: 99, kind: None }));
    nothing.unwrap();
    assert!(matches!(p.wait(99).unwrap(), dp::debug_response::Kind::Error(_)));

    // The server is still there for everyone.
    assert!(server.process.is_running());
    let status = peer(&server).status().unwrap();
    assert!(status.debug_connections >= 1);
    let mut c = server.client();
    c.new_game().unwrap();
    assert!(server.process.is_running());
}

#[test]
fn the_clock_runs_from_the_debug_channel_with_no_ksp_and_not_with_one() {
    let server = TestServer::start(DEV);
    let mut p = peer(&server);
    ok(p.control(cp::command::Op::NewGame(cp::NewGame::default())));
    let v = ok(p.control(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), site: "LaunchPad".into(), crew: vec![] }))).vessel;
    let mut ui = server.probe();
    ui.subscribe(tp::TopicKind::Clock, 0).unwrap();
    ui.sync().unwrap();
    assert!(ui.clock.as_ref().unwrap().paused, "with no KSP the clock stands");

    // Advance: at once, as frames would, the resource simulations with it.
    let start = p.status().unwrap().clock.unwrap().ut;
    let clock = p.advance(60.0).unwrap().unwrap();
    assert!((clock.ut - (start + 60.0)).abs() < 1e-6, "{clock:?}");
    assert!((clock.simulated_through_ut - clock.ut).abs() < 1e-6, "the simulations reached the clock: {clock:?}");
    assert!(!clock.running && clock.paused);
    let group = p.inspect("group", v).unwrap().unwrap();
    assert!(group.contains(&format!("now: {}", clock.ut)) || group.contains("now:"), "{group}");

    // Run: the server's time drives it; the UI's clock shows it running.
    let clock = p.run(100.0).unwrap().unwrap();
    assert!(clock.running && !clock.paused && clock.rate == 100.0);
    ui.sync().unwrap();
    let shown = ui.clock.unwrap();
    assert!(!shown.paused && shown.rate == 100.0, "{shown:?}");
    std::thread::sleep(Duration::from_millis(500));
    let ran = p.status().unwrap().clock.unwrap();
    assert!(ran.ut > clock.ut + 20.0 && ran.ut < clock.ut + 200.0, "about 50 s of UT in half a second: {} -> {}", clock.ut, ran.ut);

    // Stop: it stands where it got to.
    let stopped = p.stop().unwrap().unwrap();
    assert!(!stopped.running && stopped.paused && stopped.ut >= ran.ut);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(p.status().unwrap().clock.unwrap().ut, stopped.ut);
    ui.sync().unwrap();
    assert!(ui.clock.as_ref().unwrap().paused);

    // A KSP that attaches takes the clock: a running one stops, and the
    // debug channel's are refused while it is there.
    p.run(10.0).unwrap().unwrap();
    let c = server.client();
    let status = p.status().unwrap();
    assert!(status.ksp_attached && !status.clock.unwrap().running, "the KSP's frames own the clock");
    for refused in [p.advance(1.0).unwrap().err(), p.run(1.0).unwrap().err()] {
        assert!(refused.expect("refused").contains("KSP"));
    }
    drop(c);
}

#[test]
fn evaluation_and_screenshots_are_relayed_to_ksp_and_back() {
    let server = TestServer::start(DEV);
    let mut p = peer(&server);
    // No KSP: refused at once.
    let began = Instant::now();
    assert!(p.eval("FlightGlobals.ActiveVessel", 0).unwrap().unwrap_err().contains("no KSP"));
    assert!(p.screenshot(0).unwrap().unwrap_err().contains("no KSP"));
    assert!(began.elapsed() < Duration::from_secs(2));

    // With one: to it and back, under the peer's own request id.
    let mut c = server.client();
    c.new_game().unwrap();
    let ksp = run(c);
    let json = p.eval("FlightGlobals.ActiveVessel.vesselName", 0).unwrap().expect("an answer");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["scripted_client"], true);
    assert_eq!(v["code"], "FlightGlobals.ActiveVessel.vesselName");
    // Two peers at once each get their own answer.
    let mut q = peer(&server);
    let a = p.send(dp::debug_request::Kind::Eval(dp::Eval { code: "a".into(), ..Default::default() })).unwrap();
    let b = q.send(dp::debug_request::Kind::Eval(dp::Eval { code: "b".into(), ..Default::default() })).unwrap();
    for (peer, id, code) in [(&mut p, a, "a"), (&mut q, b, "b")] {
        match peer.wait(id).unwrap() {
            dp::debug_response::Kind::Json(j) => assert_eq!(serde_json::from_str::<serde_json::Value>(&j).unwrap()["code"], code),
            other => panic!("{other:?}"),
        }
    }
    assert!(p.screenshot(0).unwrap().unwrap_err().contains("no graphics device"));
    let c = ksp.stop();
    assert_eq!(c.dev_evals.len(), 3);
    assert!(c.dev_evals.iter().all(|e| e.id != 0));
}

#[test]
fn a_relay_ksp_does_not_answer_times_out() {
    let server = TestServer::start(DEV);
    let mut c = server.client();
    c.ignore_dev_requests = true;
    let ksp = run(c);
    let mut p = peer(&server);
    let began = Instant::now();
    let refused = p.eval("1 + 1", 300).unwrap().unwrap_err();
    assert!(refused.contains("did not answer"), "{refused}");
    assert!(began.elapsed() >= Duration::from_millis(300) && began.elapsed() < Duration::from_secs(5));
    // The channel goes on.
    assert!(p.status().unwrap().ksp_attached);
    let c = ksp.stop();
    assert_eq!(c.dev_evals.len(), 1, "it was asked");
}

#[test]
fn an_editor_report_that_crossed_a_debug_peers_undo_changes_nothing() {
    let server = TestServer::start(DEV);
    let mut c = server.client();
    c.new_game().unwrap();
    c.request_scene(cp::Scene::Editor).unwrap();
    let mut e = Editor::new("Crossed");
    let probe = e.pick("probeCore");
    e.sync(&mut c).unwrap();
    e.add("rtg", probe);
    e.sync(&mut c).unwrap();

    // The debug peer undoes the RTG; the editor, not yet having read what
    // it is told to hold, reports a change of its own.
    let mut p = peer(&server);
    let undone = ok(p.control(cp::command::Op::Undo(cp::Undo {})));
    let held = c.last_directive();
    e.add("cryoTank", probe);
    let mut stale = e.report();
    stale.based_on = held;
    let r = c.command(cp::command::Op::StructureChanged(stale)).unwrap();
    assert_eq!(r.status, cp::Status::Superseded as i32, "{}", r.message);
    assert!(c.last_directive() > held, "the undo's directive has arrived");

    // The document is what the undo made it: the editor holds it, and its
    // report of that is accepted.
    let revision = e.follow(&mut c).unwrap();
    assert_eq!(revision, undone.editor.unwrap().revision);
    assert_eq!(e.parts.len(), 1, "the probe alone: the RTG undone, the tank never accepted");
    let craft = p.inspect("craft", 0).unwrap().unwrap();
    assert!(!craft.contains("\"rtg\"") && !craft.contains("\"cryoTank\""), "{craft}");
}
