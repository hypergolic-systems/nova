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
    let mut server = TestServer::start(&["--dev", "--control-port", "0", "--topics-port", "0", "--linger-secs", "0.1"]);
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
