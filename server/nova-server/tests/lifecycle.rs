//! Process lifecycle (specs/architecture.md §4): the announcement, the log,
//! and every way the server is meant to stop — or not stop.

mod common;

use std::time::Duration;

use common::TestServer;
use nova_scripted_client::control::Connection;

const SOON: Duration = Duration::from_secs(5);

#[test]
fn announces_itself_and_logs_json_lines() {
    let server = TestServer::start(&[]);
    let a = &server.process.announcement;
    assert!(a.control.starts_with("127.0.0.1:"), "loopback only: {}", a.control);
    assert!(a.topics.starts_with("ws://127.0.0.1:") && a.topics.ends_with("/topics"), "{}", a.topics);
    assert_eq!(a.token.len(), 32, "a random token unless --dev");
    assert!(a.pid != 0 && a.pid != std::process::id(), "its own pid");
    assert!(a.log.is_absolute() && a.log.starts_with(&server.data_dir));

    let mut c = server.client();
    assert_eq!(c.welcome.topics_url, a.topics, "Welcome tells the mod where the UI should connect");
    assert_eq!(c.welcome.topics_token, a.token);
    assert_eq!(c.welcome.log_path, a.log.display().to_string());
    assert_eq!(c.welcome.instance, a.instance);
    c.new_game().unwrap();

    let log = server.process.log_text();
    assert!(log.lines().count() >= 2);
    for line in log.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"));
        for key in ["t", "ms", "level", "target", "msg"] {
            assert!(!v[key].is_null(), "{key} missing in {line}");
        }
    }
    assert!(log.contains("control client"), "{log}");
}

#[test]
fn exits_cleanly_when_the_parent_dies() {
    let mut server = TestServer::start(&[]);
    let _c = server.client();
    assert!(server.process.is_running());
    server.process.close_stdin();
    let status = server.process.wait_exit(SOON).unwrap();
    assert!(status.success(), "{status}");
    assert!(server.process.log_text().contains("stopping: the parent process closed standard input"));
}

#[test]
fn exits_cleanly_on_goodbye() {
    let mut server = TestServer::start(&[]);
    let mut c = server.client();
    c.goodbye().unwrap();
    assert!(server.process.wait_exit(SOON).unwrap().success());
    assert!(server.process.log_text().contains("stopping: the KSP client said goodbye"));
}

#[cfg(unix)]
#[test]
fn exits_cleanly_on_sigterm_closing_its_connections() {
    let mut server = TestServer::start(&[]);
    let mut probe = server.probe();
    server.process.terminate();
    assert!(server.process.wait_exit(SOON).unwrap().success());
    assert!(probe.closed_by_server());
    assert!(server.process.log_text().contains("stopping: signal"));
}

#[test]
fn waits_for_a_first_client_then_exits_when_the_control_connection_is_gone_for_good() {
    let mut server = TestServer::start(&["--linger-secs", "0.6"]);
    // No client yet: it waits, however long that takes.
    std::thread::sleep(Duration::from_millis(900));
    assert!(server.process.is_running());

    // A client that drops and comes back within the linger keeps it alive.
    let c = server.client();
    drop(c);
    std::thread::sleep(Duration::from_millis(200));
    let c = server.client();
    std::thread::sleep(Duration::from_millis(900));
    assert!(server.process.is_running(), "the reconnect cancelled the countdown");

    // Gone for good.
    drop(c);
    assert!(server.process.wait_exit(SOON).unwrap().success());
    assert!(server.process.log_text().contains("stopping: the KSP client did not come back"));
}

#[test]
fn dev_mode_runs_standalone_with_no_token_and_does_not_exit_on_its_own() {
    let mut args = common::DEV_ON_FREE_PORTS.to_vec();
    args.extend(["--linger-secs", "0.1"]);
    let mut server = TestServer::start(&args);
    assert_eq!(server.process.announcement.token, "", "no token in dev mode");
    server.process.close_stdin();
    // Any token is accepted, on both channels.
    let a = server.process.announcement.clone();
    let (mut conn, _) = Connection::connect(&a.control, "whatever", "some-other-build").unwrap();
    nova_scripted_client::TopicProbe::connect(&a.topics, "anything").unwrap();
    conn.send(nova_proto::control::client_to_server::Kind::Goodbye(Default::default())).unwrap();
    drop(conn);
    std::thread::sleep(Duration::from_millis(700));
    assert!(server.process.is_running(), "stdin EOF, Goodbye and a lost client do not stop a dev server");
    // And it still serves.
    let mut c = server.client();
    c.new_game().unwrap();
}

#[test]
fn listens_and_advertises_where_it_is_told() {
    let server = TestServer::start(&[
        "--listen", "127.0.0.1", "--advertise", "localhost", "--control-port", "0", "--topics-port", "0",
    ]);
    let a = &server.process.announcement;
    let port = a.control.strip_prefix("localhost:").unwrap_or_else(|| panic!("advertised host: {}", a.control));
    assert!(a.topics.starts_with("ws://localhost:") && a.topics.ends_with("/topics"), "{}", a.topics);

    let c = nova_scripted_client::ScriptedClient::connect(&format!("127.0.0.1:{port}"), &a.token)
        .expect("the listen address takes the connection");
    assert_eq!(c.welcome.topics_url, a.topics, "Welcome names the advertised address");
}

/// Runs the server with `--listen <address>`, expecting it to refuse to start
/// with exit code 2 and no announcement, and returns its log.
fn refused_listen_log(address: &str, name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("nova-server-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nova-server"))
        .args(["--data-dir", dir.to_str().unwrap(), "--listen", address])
        .stdin(std::process::Stdio::piped())
        .output()
        .expect("run nova-server");
    assert_eq!(out.status.code(), Some(2), "{address}: {:?}", out.status);
    assert!(out.stdout.is_empty(), "{address}: no announcement");
    let text = std::fs::read_to_string(dir.join("nova-server.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    text
}

/// It runs on Nova's terrain unless NOVA_TERRAIN asks for KSP's, read as KSP
/// reads it: empty is not set. A word that is neither is an error, not a guess.
#[test]
fn the_terrain_is_novas_unless_ksps_is_asked_for() {
    for (value, whose) in [(None, Some("Nova's")), (Some(""), Some("Nova's")), (Some("nova"), Some("Nova's")), (Some("ksp"), Some("KSP's")), (Some("Kerbin"), None)] {
        let dir = std::env::temp_dir().join(format!("nova-server-test-terrain-{value:?}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_nova-server"));
        match value {
            Some(value) => command.env("NOVA_TERRAIN", value),
            None => command.env_remove("NOVA_TERRAIN"),
        };
        // Its standard input closed, it starts and stops at once.
        let out = command
            .args(["--data-dir", dir.to_str().unwrap()])
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run nova-server");
        let log = std::fs::read_to_string(dir.join("nova-server.log")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        match whose {
            Some(whose) => {
                assert!(out.status.success(), "NOVA_TERRAIN={value:?}: {:?} {}", out.status, String::from_utf8_lossy(&out.stderr));
                assert!(log.contains(&format!("terrain: {whose}")), "NOVA_TERRAIN={value:?}: {log}");
            }
            None => {
                assert_eq!(out.status.code(), Some(2));
                let said = String::from_utf8_lossy(&out.stderr);
                assert!(said.contains("NOVA_TERRAIN") || said.contains("--terrain"), "{said}");
                assert!(said.contains("ksp") && said.contains("nova"), "it names what may be given: {said}");
            }
        }
    }
}

#[test]
fn a_listen_address_it_cannot_bind_is_an_error_naming_it() {
    // TEST-NET-1 (RFC 5737): never an address of this machine.
    let log = refused_listen_log("192.0.2.1", "bind");
    assert!(log.contains("192.0.2.1"), "the log names the address: {log}");
}

#[test]
fn it_never_listens_on_every_interface() {
    for (address, name) in [("0.0.0.0", "any4"), ("::", "any6")] {
        let log = refused_listen_log(address, name);
        assert!(log.contains(&format!("cannot listen on {address}")), "the log names the address: {log}");
    }
}

/// `--debug` relaxes the game's rules, says so in the log, and is apart
/// from the development commands: neither switches the other on.
#[test]
fn debug_relaxes_the_rules_and_development_commands_do_not() {
    use nova_proto::control as cp;
    use nova_scripted_client::ScriptedClient;
    use nova_server::world::Fate;

    // CREW-5 by the real rules: a save with one of the four dead, of the
    // ground a server runs on by itself.
    let mut world = nova_server::world::World::new("Nova");
    world.nova_terrain = true;
    world.roster = nova_server::world::starting_roster();
    world.roster[0].fate = Fate::Dead;
    let bytes = nova_server::save::encode(&world);
    for (args, relaxed) in [(&[][..], false), (&["--dev-commands"][..], false), (&["--debug"][..], true)] {
        let mut server = TestServer::start_wall(args);
        std::fs::create_dir_all(server.data_dir.join("saves")).unwrap();
        std::fs::write(server.data_dir.join("saves/persistent.nvs"), &bytes).unwrap();
        let mut c = ScriptedClient::connect(&server.process.announcement.control, &server.process.announcement.token).unwrap();
        let entered = c.request_scene(cp::Scene::SpaceCenter).unwrap();
        assert_eq!(entered.status, cp::Status::Ok as i32, "{args:?}: {}", entered.message);
        // Resumed, and saved again on the way out.
        let place = c.place_on_site("two-stage", "Placed", "LaunchPad", false);
        assert_eq!(place.is_ok(), args.contains(&"--dev-commands"), "{args:?}: DevPlace");
        c.goodbye().unwrap();
        assert!(server.process.wait_exit(SOON).unwrap().success());
        let saved = std::fs::read(server.data_dir.join("saves/persistent.nvs")).unwrap();
        let saved = nova_server::save::decode_with(nova_server::catalog::Catalog::builtin(), &saved).unwrap();
        assert_eq!(saved.roster.len(), 4);
        assert_eq!(saved.roster[0].fate, if relaxed { Fate::Alive } else { Fate::Dead }, "{args:?}");
        let log = server.process.log_text();
        assert_eq!(log.contains("rules are relaxed: immortal crew"), relaxed, "{args:?}: {log}");
    }
}

#[test]
fn saves_persistent_on_goodbye_and_resumes_in_next_server() {
    use nova_proto::control as cp;
    use nova_scripted_client::{ScriptedClient, ServerProcess};
    use std::path::Path;

    let dir = std::env::temp_dir().join(format!("nova-server-test-persist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let spawn = |dir: &Path| {
        ServerProcess::spawn(Path::new(env!("CARGO_BIN_EXE_nova-server")), &["--data-dir", dir.to_str().unwrap()])
            .expect("start nova-server")
    };

    // First process: enter game, launch a craft, advance UT, say Goodbye.
    let mut s1 = spawn(&dir);
    let mut c1 = ScriptedClient::connect(&s1.announcement.control, &s1.announcement.token).unwrap();
    let r = c1.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })).unwrap();
    assert_eq!(r.status, cp::Status::Ok as i32);
    let id = c1.launch("two-stage").unwrap();
    for _ in 0..50 {
        c1.step().unwrap();
    }
    let ut_saved = c1.ut;
    assert!(ut_saved > 0.5);
    c1.goodbye().unwrap();
    assert!(s1.wait_exit(SOON).unwrap().success());
    assert!(dir.join("saves/persistent.nvs").exists());

    // Second process on the same data dir: RequestScene(SpaceCenter) resumes it.
    let mut s2 = spawn(&dir);
    let mut c2 = ScriptedClient::connect(&s2.announcement.control, &s2.announcement.token).unwrap();
    let r = c2.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })).unwrap();
    assert_eq!(r.status, cp::Status::Ok as i32);
    assert_eq!(c2.scene, cp::Scene::SpaceCenter);
    assert!((c2.ut - ut_saved).abs() < 0.05, "UT resumed: {} vs {ut_saved}", c2.ut);
    assert!(c2.ghosts.contains_key(&id), "launched vessel resumed as a ghost in SpaceCenter");
    c2.goodbye().unwrap();
    assert!(s2.wait_exit(SOON).unwrap().success());

    let _ = std::fs::remove_dir_all(&dir);
}
