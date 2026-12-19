//! A running server writes its journals to disk (black box: Task 4;
//! docs/superpowers/specs/2026-12-19-black-box-design.md).

mod common;

use common::TestServer;
use nova_server::journal::{pj, read_journal};

/// The journal files in the server's data directory, by name.
fn journals(server: &TestServer) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(server.data_dir.join("journal"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A flight recorded by a real server: a new game, a launch at full
/// throttle, a quicksave and, a second later, a quickload, then three
/// seconds more. The server has stopped (its journals are whole) and
/// `Status` was asked just before.
fn record_a_flight() -> (TestServer, nova_proto::debug::StatusReply) {
    let mut server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.launch("two-stage").unwrap();
    c.throttle = 1.0;
    c.run_for(3.0).unwrap();
    c.quicksave().unwrap();
    c.run_for(1.0).unwrap();
    c.quickload().unwrap();
    c.run_for(3.0).unwrap();

    let status = server.debug().status().unwrap();

    // The files are made on the writer thread: listed once the server has
    // stopped, which ends it.
    drop(c);
    server.process.close_stdin();
    server
        .process
        .wait_exit(std::time::Duration::from_secs(10))
        .unwrap();
    (server, status)
}

/// The quickload's journal of [`record_a_flight`].
fn quickload_journal(server: &TestServer) -> std::path::PathBuf {
    let name = journals(server)
        .into_iter()
        .find(|n| n.ends_with("-quickload.nvj"))
        .expect("a quickload journal");
    server.data_dir.join("journal").join(name)
}

#[test]
fn server_writes_a_journal() {
    let (server, status) = record_a_flight();
    let dir = server.data_dir.join("journal");
    let names = journals(&server);
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[0].ends_with("-001-new-game.nvj"), "{names:?}");
    assert!(names[1].ends_with("-002-quickload.nvj"), "{names:?}");
    assert_eq!(
        names[0].strip_suffix("-001-new-game.nvj"),
        names[1].strip_suffix("-002-quickload.nvj"),
        "one run"
    );
    assert_eq!(
        status.journal,
        dir.join(&names[1]).display().to_string(),
        "Status names the file being written"
    );
    for name in &names {
        let (records, note) = read_journal(&std::fs::read(dir.join(name)).unwrap());
        assert_eq!(note, None, "{name} is whole");
        assert!(
            matches!(
                records.first().and_then(|r| r.kind.as_ref()),
                Some(pj::record::Kind::Header(_))
            ),
            "{name} starts with a header"
        );
        assert!(
            records[1..]
                .iter()
                .all(|r| matches!(r.kind, Some(pj::record::Kind::Input(_)))),
            "{name}: inputs after it"
        );
        assert!(records.len() > 2, "{name} holds the load and what followed");
    }
}

/// With development commands off (no flag, and none from the environment,
/// which the test server never inherits) nothing is recorded.
#[test]
fn no_journal_without_dev_commands() {
    let server = TestServer::start_wall(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.launch("two-stage").unwrap();
    c.run_for(0.5).unwrap();
    assert!(
        !server.data_dir.join("journal").exists(),
        "no journal directory"
    );
}

// ---- nova-server replay -------------------------------------------------

/// A scratch directory for a replay's output, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(what: &str) -> Scratch {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nova-replay-{what}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `nova-server replay <journal> --out <out> <args>`, run to its exit.
fn replay(journal: &std::path::Path, out: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_nova-server"))
        .arg("replay")
        .arg(journal)
        .arg("--out")
        .arg(out)
        .args(args)
        .output()
        .expect("run nova-server replay")
}

fn stderr(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A journal's records written back as a journal file.
fn write_records(path: &std::path::Path, records: &[pj::Record]) {
    use prost::Message as _;
    let mut bytes = Vec::new();
    for r in records {
        r.encode_length_delimited(&mut bytes).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

/// The UT a replay of `journal` reaches with its first input, the load.
fn load_ut(journal: &std::path::Path, data_dir: &std::path::Path) -> f64 {
    let (records, _) = read_journal(&std::fs::read(journal).unwrap());
    let mut replay = in_memory(records, data_dir);
    replay.step().expect("the load");
    replay.core().ut()
}

fn in_memory(records: Vec<pj::Record>, data_dir: &std::path::Path) -> nova_server::journal::Replay {
    let Some(pj::record::Kind::Header(h)) = &records[0].kind else {
        panic!("a header first")
    };
    let cfg = nova_server::journal::recorded_config(h.config.as_ref().unwrap(), data_dir.to_path_buf());
    nova_server::journal::Replay::open(records, cfg).unwrap()
}

#[test]
fn replay_runs_to_end() {
    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let recorded: Vec<String> = journals(&server);
    let out = Scratch::new("end");
    let o = replay(&journal, &out.0, &[]);
    assert!(o.status.success(), "exit {:?}: {}", o.status.code(), stderr(&o));
    assert_eq!(journals(&server), recorded, "nothing written to the recorded data directory");
}

#[test]
fn replay_refuses_other_binary() {
    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let (mut records, _) = read_journal(&std::fs::read(&journal).unwrap());
    let Some(pj::record::Kind::Header(h)) = &mut records[0].kind else {
        panic!("a header first")
    };
    let recorded_path = h.executable_path.clone();
    h.executable_sha256 = vec![0; 32];
    let out = Scratch::new("other");
    std::fs::create_dir_all(&out.0).unwrap();
    let other = out.0.join("other.nvj");
    write_records(&other, &records);
    let o = replay(&other, &out.0.join("out"), &[]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(err.contains(&recorded_path), "names the recorded executable: {err}");
    assert!(err.contains(&"0".repeat(64)), "names the journal's hash: {err}");
}

#[test]
fn replay_of_truncated_journal() {
    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let bytes = std::fs::read(&journal).unwrap();
    let (records, _) = read_journal(&bytes);
    // Cut halfway into the last record.
    let last = {
        use prost::Message as _;
        records.last().unwrap().encoded_len()
    };
    let out = Scratch::new("cut");
    std::fs::create_dir_all(&out.0).unwrap();
    let cut = out.0.join("cut.nvj");
    std::fs::write(&cut, &bytes[..bytes.len() - last / 2]).unwrap();
    let o = replay(&cut, &out.0.join("out"), &[]);
    assert!(o.status.success(), "exit {:?}: {}", o.status.code(), stderr(&o));
    assert!(stderr(&o).contains("cut off"), "the note: {}", stderr(&o));
}

/// What a replay leaves in `out` that depends on the run: its saves at a
/// point and its traces, by name.
fn replay_artifacts(out: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "nvs" || x == "jsonl"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
        .collect();
    files.sort();
    files
}

/// A second replay into the same `--out` gives what the first gave: the
/// first one's saves do not reach it. The journal has a quickload refused
/// for want of a quicksave, then the quicksave; a replay that found the
/// first replay's quicksave would load it.
#[test]
fn replay_twice_into_one_out() {
    use nova_proto::control as cp;
    let mut server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.launch("two-stage").unwrap();
    c.throttle = 1.0;
    c.run_for(1.0).unwrap();
    let refused = c.command(cp::command::Op::Quickload(cp::Quickload {})).unwrap();
    assert_ne!(refused.status, cp::Status::Ok as i32, "no quicksave yet");
    c.run_for(1.0).unwrap();
    c.quicksave().unwrap();
    c.run_for(1.0).unwrap();
    drop(c);
    server.process.close_stdin();
    server.process.wait_exit(std::time::Duration::from_secs(10)).unwrap();
    let names = journals(&server);
    assert_eq!(names.len(), 1, "one journal, the new game's: {names:?}");
    let journal = server.data_dir.join("journal").join(&names[0]);

    let out = Scratch::new("twice");
    let at = format!("ut={}", load_ut(&journal, &out.0.join("memory")) + 2.5);
    let args = ["--trace", "structure,trajectory", "--save-at", at.as_str()];
    let first = replay(&journal, &out.0.join("out"), &args);
    assert!(first.status.success(), "exit {:?}: {}", first.status.code(), stderr(&first));
    let once = replay_artifacts(&out.0.join("out"));
    assert!(once.iter().any(|(n, _)| n.ends_with(".nvs")), "a save at the point: {:?}", once.iter().map(|f| &f.0).collect::<Vec<_>>());
    assert!(out.0.join("out/saves/quicksave.nvs").exists(), "the replay's own quicksave");
    let second = replay(&journal, &out.0.join("out"), &args);
    assert!(second.status.success(), "exit {:?}: {}", second.status.code(), stderr(&second));
    let twice = replay_artifacts(&out.0.join("out"));
    assert_eq!(once.iter().map(|f| &f.0).collect::<Vec<_>>(), twice.iter().map(|f| &f.0).collect::<Vec<_>>());
    assert!(once == twice, "the second replay gives what the first gave");
}

#[test]
fn save_at_matches_the_run() {
    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let scratch = Scratch::new("save-at");
    let at = load_ut(&journal, &scratch.0.join("probe")) + 2.0;
    let out = scratch.0.join("out");
    let o = replay(&journal, &out, &["--save-at", &format!("ut={at}")]);
    assert!(o.status.success(), "exit {:?}: {}", o.status.code(), stderr(&o));
    let saves: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("at-") && p.extension().is_some_and(|x| x == "nvs"))
        .collect();
    assert_eq!(saves.len(), 1, "one save at the point: {saves:?}");
    let saved = nova_server::save::decode(&std::fs::read(&saves[0]).unwrap()).unwrap();

    // The same journal in memory, to the first input at or past the point.
    let (records, _) = read_journal(&std::fs::read(&journal).unwrap());
    let mut replay = in_memory(records, &scratch.0.join("memory"));
    while replay.core().ut() < at {
        replay.step().expect("the point is inside the journal");
    }
    let tick = replay.core().tick();
    assert_eq!(saves[0].file_name().unwrap().to_string_lossy(), format!("at-{tick}.nvs"));
    let world = replay.core().world();
    assert!(!world.vessels.is_empty(), "a vessel in flight");
    assert_eq!(saved.ut, world.ut);
    assert_eq!(
        saved.vessels.keys().collect::<Vec<_>>(),
        world.vessels.keys().collect::<Vec<_>>()
    );
    for (id, v) in &world.vessels {
        assert_eq!(saved.vessels[id].kinematics, v.kinematics, "vessel {id}");
    }
}

/// A replay process, killed if a test fails before it ends (its output
/// pipes would keep the test binary from finishing).
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// `nova-server replay <journal> --out <out> --until ut=<at>`, started, and
/// its announcement once it has stopped there (found as nova-dbg finds a
/// server: by <out>/server.json).
fn stopped_replay(journal: &std::path::Path, out: &std::path::Path, at: f64) -> (KillOnDrop, serde_json::Value) {
    use std::time::{Duration, Instant};
    let mut child = KillOnDrop(std::process::Command::new(env!("CARGO_BIN_EXE_nova-server"))
        .arg("replay")
        .arg(journal)
        .arg("--out")
        .arg(out)
        .arg("--until")
        .arg(format!("ut={at}"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap());
    let announced = out.join("server.json");
    let began = Instant::now();
    let text = loop {
        if let Ok(text) = std::fs::read_to_string(&announced) {
            break text;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "no server.json");
        assert!(child.0.try_wait().unwrap().is_none(), "the replay exited");
        std::thread::sleep(Duration::from_millis(50));
    };
    (child, serde_json::from_str(&text).unwrap())
}

/// Stop a stopped replay through its debug channel; it exits 0.
fn stop_replay(mut child: KillOnDrop, s: &serde_json::Value) {
    use nova_proto::debug as dp;
    use std::time::{Duration, Instant};
    let mut peer = nova_scripted_client::debug::DebugPeer::connect(s["debug"].as_str().unwrap(), s["token"].as_str().unwrap()).unwrap();
    let stopped = peer.request(dp::debug_request::Kind::Stop(dp::Stop {}));
    assert!(stopped.is_ok(), "{stopped:?}");
    let began = Instant::now();
    let code = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "stop ends the replay");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(code.success(), "exit {code:?}");
}

#[test]
fn until_serves_topic_ops() {
    use nova_proto::topics::{self as tp, TopicKind};

    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let scratch = Scratch::new("until-topics");
    let at = load_ut(&journal, &scratch.0.join("probe")) + 0.5;
    let out = scratch.0.join("out");
    let (child, v) = stopped_replay(&journal, &out, at);
    let s = v["nova_server"].clone();

    // The topic channel as a live server announces it.
    let url = s["topics"].as_str().expect("a topic channel announced");
    let mut ui = nova_scripted_client::TopicProbe::connect(url, s["token"].as_str().unwrap()).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    assert!(!ui.vessels.is_empty(), "VESSELS answered from the stopped replay");
    let vessel = *ui.vessels.keys().next().unwrap();

    // A watch stays open across an advance and sees it.
    let mut peer = nova_scripted_client::debug::DebugPeer::connect(s["debug"].as_str().unwrap(), s["token"].as_str().unwrap()).unwrap();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    let ut0 = ui.clock.as_ref().expect("CLOCK answered").ut;
    peer.advance(1.0).unwrap().unwrap();
    ui.sync().unwrap();
    let ut1 = ui.clock.as_ref().unwrap().ut;
    assert!(ut1 >= ut0 + 1.0, "the watch follows the journal fed: UT {ut0} -> {ut1}");

    // An operation goes through the core, off the record.
    let (result, _) = ui.command(tp::command::Op::SetSas(tp::SetSas { vessel, on: true })).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32, "{result:?}");
    assert!(peer.status().unwrap().off_record);
    let log = std::fs::read_to_string(out.join("off-record.jsonl")).unwrap();
    let lines: Vec<serde_json::Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(
        lines.iter().any(|l| l["kind"] == "topic" && l["request"].as_str().unwrap().contains("SetSas")),
        "{log}"
    );
    assert!(lines.iter().all(|l| l["tick"].is_u64()), "{log}");
    drop(ui);
    stop_replay(child, &s);
}

#[test]
fn until_serves_inspect_and_advance() {
    use nova_proto::debug as dp;
    use std::time::{Duration, Instant};

    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let scratch = Scratch::new("until");
    let at = load_ut(&journal, &scratch.0.join("probe")) + 0.5;
    let out = scratch.0.join("out");
    let (mut child, v) = stopped_replay(&journal, &out, at);
    let announced = out.join("server.json");
    let s = &v["nova_server"];
    let mut peer = nova_scripted_client::debug::DebugPeer::connect(
        s["debug"].as_str().expect("a debug address"),
        s["token"].as_str().expect("a token"),
    )
    .unwrap();

    let world = peer.inspect("world", 0).unwrap().unwrap();
    assert!(world.contains("vessels"), "{world}");
    let status = peer.status().unwrap();
    assert_eq!(status.journal, journal.display().to_string());
    assert!(!status.off_record);
    let ut0 = status.clock.unwrap().ut;
    assert!(ut0 >= at, "stopped at the point: {ut0} < {at}");

    let clock = peer.advance(1.0).unwrap().unwrap();
    assert!(clock.ut >= ut0 + 1.0, "advance 1 moved UT {} -> {}", ut0, clock.ut);

    let staged = peer.control(nova_proto::control::command::Op::Stage(Default::default())).unwrap();
    assert!(staged.is_ok(), "{staged:?}");
    assert!(peer.status().unwrap().off_record, "off the record once a command is sent");
    let log = std::fs::read_to_string(out.join("off-record.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    let line: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert!(line["tick"].is_u64(), "{line}");

    let after = peer.advance(1.0).unwrap().unwrap();
    assert!(after.ut >= clock.ut, "advance still answers");

    let stopped = peer.request(dp::debug_request::Kind::Stop(dp::Stop {}));
    assert!(stopped.is_ok(), "{stopped:?}");
    let began = Instant::now();
    let code = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "stop ends the replay");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(code.success(), "exit {code:?}");
    assert!(!announced.exists(), "server.json removed at the end");
}

/// The lines of a trace file, each parsed.
fn trace_lines(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .collect()
}

/// `--trace` writes a file per subsystem asked for, every line with the
/// keys of the trace format; `--vessel` narrows it, and a `--from` the
/// replay never reaches traces nothing.
#[test]
fn replay_traces_to_files() {
    let (server, _) = record_a_flight();
    let journal = quickload_journal(&server);
    let out = Scratch::new("trace");
    let o = replay(&journal, &out.0, &["--trace", "structure,trajectory"]);
    assert!(o.status.success(), "exit {:?}: {}", o.status.code(), stderr(&o));
    assert!(!out.0.join("physics.jsonl").exists(), "only the subsystems asked for");
    let structure = trace_lines(&out.0.join("structure.jsonl"));
    let trajectory = trace_lines(&out.0.join("trajectory.jsonl"));
    assert!(structure.iter().any(|r| r["kind"] == "directive" && r["directive"] == "reconcile"), "the quickload's desired world");
    for r in structure.iter().chain(&trajectory) {
        for key in ["tick", "ut", "vessel", "group", "kind"] {
            assert!(r.get(key).is_some(), "{key} in {r}");
        }
        assert!(r["tick"].is_u64() && r["ut"].is_f64() && r["kind"].is_string(), "{r}");
    }

    let narrowed = Scratch::new("trace-vessel");
    let o = replay(&journal, &narrowed.0, &["--trace", "structure", "--vessel", "999999"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let lines = trace_lines(&narrowed.0.join("structure.jsonl"));
    assert!(lines.iter().all(|r| r["vessel"].is_null()), "only records about no vessel: {lines:?}");

    let late = Scratch::new("trace-late");
    let o = replay(&journal, &late.0, &["--trace", "structure", "--from", "ut=1e12"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(trace_lines(&late.0.join("structure.jsonl")).is_empty(), "nothing before --from");
    assert!(stderr(&o).contains("nothing traced"), "{}", stderr(&o));
}
