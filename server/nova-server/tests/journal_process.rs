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

#[test]
fn server_writes_a_journal() {
    let mut server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    c.launch("two-stage").unwrap();
    c.throttle = 1.0;
    c.run_for(3.0).unwrap();
    c.quicksave().unwrap();
    c.run_for(1.0).unwrap();
    c.quickload().unwrap();
    c.run_for(1.0).unwrap();

    let status = server.debug().status().unwrap();

    // The files are made on the writer thread: listed once the server has
    // stopped, which ends it.
    drop(c);
    server.process.close_stdin();
    server
        .process
        .wait_exit(std::time::Duration::from_secs(10))
        .unwrap();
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
