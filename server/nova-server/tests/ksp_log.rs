//! KSP's log streamed to the server (`KspLog` on the control channel): the
//! network layer writes it to `<data dir>/ksp.log`, one file per KSP
//! session, and the core never sees it.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::TestServer;
use nova_proto::control::{self as cp, client_to_server::Kind};
use nova_scripted_client::control::Connection;

fn line(kind: cp::KspLogKind, text: &str, stack: &str) -> cp::KspLogLine {
    // 2026-12-15T10:20:30.456Z
    cp::KspLogLine { unix_ms: 1_797_330_030_456, kind: kind as i32, text: text.into(), stack_trace: stack.into() }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The file is written off the core's thread: wait until it says `what`.
fn wait_for(path: &Path, what: &str) -> String {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let text = read(path);
        if text.contains(what) || Instant::now() > until {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn ksp_log_lands_in_the_data_dir_one_file_per_session() {
    let server = TestServer::start(&["--linger-secs", "30"]);
    let path = server.data_dir.join("ksp.log");

    let mut c = server.client();
    c.new_game().unwrap();
    c.connection()
        .send(Kind::KspLog(cp::KspLog {
            dropped: 3,
            lines: vec![
                line(cp::KspLogKind::Log, "[Nova] connected to nova-server", ""),
                line(cp::KspLogKind::Warning, "a warning", ""),
                line(cp::KspLogKind::Exception, "NullReferenceException: boom", "Foo.Bar ()\nBaz.Qux ()\n"),
            ],
        }))
        .unwrap();
    // The core goes on as if nothing had been sent.
    c.new_game().unwrap();
    c.step().unwrap();

    let text = wait_for(&path, "NullReferenceException");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "3 lines of KSP's log were lost before these (the mod's queue was full)",
            "2026-12-15T10:20:30.456Z [Log] [Nova] connected to nova-server",
            "2026-12-15T10:20:30.456Z [Warning] a warning",
            "2026-12-15T10:20:30.456Z [Exception] NullReferenceException: boom",
            "    Foo.Bar ()",
            "    Baz.Qux ()",
        ],
        "{text}"
    );

    // A batch from a connection the server has not welcomed is not written,
    // and the connection is closed, as for any message before Hello.
    let a = server.process.announcement.clone();
    let mut stranger = Connection::open(&a.control).unwrap();
    stranger.send(Kind::KspLog(cp::KspLog { dropped: 0, lines: vec![line(cp::KspLogKind::Log, "not welcomed", "")] })).unwrap();
    assert!(stranger.recv_or_eof().unwrap().is_none(), "closed by the server");
    // A second client is refused (another is connected) and does not
    // touch the session's file.
    let mut other = Connection::open(&a.control).unwrap();
    let reject = other.hello(cp::PROTOCOL, &a.token, "").unwrap().unwrap_err();
    assert_eq!(reject.reason, cp::RejectReason::Busy as i32);
    c.new_game().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let after = read(&path);
    assert_eq!(after, text, "neither the refused Hello nor its batch changed the file");

    // A new session (KSP restarted) starts the file again.
    drop(c);
    std::thread::sleep(Duration::from_millis(200));
    let mut c = server.client();
    c.connection()
        .send(Kind::KspLog(cp::KspLog { dropped: 0, lines: vec![line(cp::KspLogKind::Error, "second session", "at X ()")] }))
        .unwrap();
    c.new_game().unwrap();
    let text = wait_for(&path, "second session");
    assert_eq!(text, "2026-12-15T10:20:30.456Z [Error] second session\n    at X ()\n", "truncated on Hello");
}

#[test]
fn an_unwritable_ksp_log_is_logged_once_and_the_server_goes_on() {
    let mut server = TestServer::start(&[]);
    // A directory where the file should be: it cannot be opened.
    std::fs::create_dir_all(server.data_dir.join("ksp.log")).unwrap();
    let mut c = server.client();
    for _ in 0..3 {
        c.connection()
            .send(Kind::KspLog(cp::KspLog { dropped: 0, lines: vec![line(cp::KspLogKind::Log, "lost", "")] }))
            .unwrap();
    }
    c.new_game().unwrap();
    c.step().unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while !server.process.log_text().contains("KSP's log") && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let log = server.process.log_text();
    let complaints = log.lines().filter(|l| l.contains("\"target\":\"ksp\"")).count();
    assert_eq!(complaints, 1, "{log}");
    assert!(server.process.is_running());
}

#[test]
fn the_lines_sent_just_before_goodbye_are_kept() {
    let mut server = TestServer::start(&[]);
    let path = server.data_dir.join("ksp.log");
    let mut c = server.client();
    c.connection()
        .send(Kind::KspLog(cp::KspLog { dropped: 0, lines: vec![line(cp::KspLogKind::Log, "[Nova] nova-server stopped", "")] }))
        .unwrap();
    c.goodbye().unwrap();
    assert!(server.process.wait_exit(Duration::from_secs(5)).unwrap().success());
    assert_eq!(read(&path), "2026-12-15T10:20:30.456Z [Log] [Nova] nova-server stopped\n");
}
